use super::*;

use super::super::revision::{Decision, compare};
use document::Changes;

#[derive(Serialize)]
struct Conflict {
    previous: Value,
    working: Value,
    requested: Value,
}

struct Projection {
    changes: Option<Changes>,
    preserved: Changes,
    conflicts: BTreeMap<String, Conflict>,
    next: Option<Doc>,
    pending: BTreeMap<String, Adjustment>,
}

impl Projection {
    fn operations(&self) -> usize {
        self.changes.as_ref().map_or(1, Changes::len)
    }

    fn report(&self, t: &Track) -> Value {
        let Some(changes) = &self.changes else {
            return json!({"can_apply":true,"initial_placement":true,
                "settings":t.draft.fields,"simulated_operations":1,"conflicts":{},"preserved":{}});
        };
        let seen = t.working.as_ref().map(|d| &d.sound.revision);
        json!({"initial_placement":false,"can_apply":self.next.is_some(),"simulated_operations":self.operations(),
            "changes":changes,"preserved":self.preserved,"conflicts":self.conflicts,
            "working_revision":seen,"projected_revision":self.next.as_ref().map(|d|&d.sound.revision).or(seen)})
    }
}

impl Track {
    /// Manual changes can originate only from a checked simulator turn.
    /// Replay the preserved controls through the normal device adapter and
    /// prove the resulting projection includes exactly the intended changes.
    fn plan(&self) -> Result<Projection> {
        let Some(base) = &self.applied else {
            return Ok(Projection {
                changes: None,
                preserved: Changes::new(),
                conflicts: BTreeMap::new(),
                next: Some(self.draft.clone()),
                pending: BTreeMap::new(),
            });
        };
        let seen = self
            .working
            .as_ref()
            .context("missing simulated receiver")?;
        let desired = &self.draft;
        let mut expected = desired.fields.clone();
        let mut conflicts = BTreeMap::new();
        let mut pending = BTreeMap::new();
        let mut preserved = BTreeMap::new();
        for (path, row) in diff(&base.fields, &seen.fields) {
            let requested = desired
                .fields
                .pointer(&path)
                .context("manual control disappeared")?;
            match compare(Some(&row.from), &row.to, requested) {
                Decision::Matched => continue,
                Decision::Conflict => {
                    conflicts.insert(
                        path,
                        Conflict {
                            previous: row.from,
                            working: row.to,
                            requested: requested.clone(),
                        },
                    );
                    continue;
                }
                Decision::Preserve => {}
                Decision::Apply => anyhow::bail!("unexpected unchanged manual control"),
            }
            *expected
                .pointer_mut(&path)
                .context("missing manual setting")? = row.to.clone();
            let edit = self
                .manual
                .get(&path)
                .context("unexplained simulated setting")?;
            pending.insert(path.clone(), edit.clone());
            preserved.insert(path, row);
        }
        let ready = conflicts.is_empty();
        let next = if !ready {
            seen.clone()
        } else if pending.is_empty() {
            desired.clone()
        } else {
            let edits = pending.values().cloned().collect::<Vec<_>>();
            let next = desired.adjust(&self.key, &edits)?;
            ensure!(
                expected == next.fields,
                "cannot preserve every manual setting"
            );
            next
        };
        let changes = diff(&seen.fields, &next.fields);
        Ok(Projection {
            changes: Some(changes),
            preserved,
            conflicts,
            next: ready.then_some(next),
            pending,
        })
    }
}

impl<L: Library> Session<L> {
    pub fn adjust(&mut self, edits: &[Adjustment]) -> Result<Value> {
        let (auth, t) = self.active()?;
        t.stage(Phase::Validated);
        ensure!(
            auth.allow_routing || !edits.iter().any(|e| e.at == "layout"),
            "routing changes disabled at startup"
        );
        let next = t.draft.adjust(&t.key, edits)?;
        let changes = diff(&t.draft.fields, &next.fields);
        t.draft = next;
        Ok(json!({"changes":changes,"status":self.status()}))
    }

    pub fn preview(&mut self) -> Result<Value> {
        self.offline()?;
        let (auth, t) = self.active()?;
        t.stage(Phase::Validated);
        let plan = t.plan()?;
        let mut report = plan.report(t);
        if plan.next.is_some() {
            let id = auth.issue(t, Grant::Audition, &report)?;
            report["preview_id"] = id.into();
        } else {
            t.stage(Phase::Conflict);
        }
        report["status"] = self.status();
        Ok(report)
    }

    pub fn audition(&mut self, id: &str) -> Result<Value> {
        self.offline()?;
        let (auth, t) = self.active()?;
        t.require(Phase::Previewed, id)?;
        t.stage(Phase::Interrupted);
        let plan = t.plan()?;
        let next = plan
            .next
            .as_ref()
            .context("reconcile working conflicts first")?;
        // A fresh round trip checks all settings, including protected fields.
        // No working bytes, captures or approvals enter the library.
        let bytes = next.encode(Format::Yaml)?;
        let actual = Document::canonical(&t.key, &bytes)?;
        ensure!(next.same(&actual), "incomplete simulated readback");
        let accepted = auth.issue(t, Grant::Accept, &plan.report(t))?;
        let operations = plan.operations();
        t.working = Some(actual);
        t.applied = Some(t.draft.clone());
        t.manual = plan.pending;
        Ok(
            json!({"audition_id":accepted,"simulated_operations":operations,
            "simulated_readback_matches":true,"preserved":plan.preserved,"status":self.status()}),
        )
    }

    pub fn simulate_turn(&mut self, edit: Adjustment) -> Result<Value> {
        self.offline()?;
        let (_, t) = self.active()?;
        t.stage(Phase::Validated);
        ensure!(
            edit.at != "layout" && (edit.value.is_number() || edit.value.is_boolean()),
            "turn one scalar control"
        );
        let base = t.applied.as_ref().context("audition first")?;
        let actual = t.working.as_ref().context("missing working sound")?;
        let seen = actual.adjust(&t.key, std::slice::from_ref(&edit))?;
        let changes = diff(&actual.fields, &seen.fields);
        ensure!(
            changes.len() <= 1,
            "a manual turn cannot alter linked fields"
        );
        if let Some((path, row)) = changes.first_key_value() {
            ensure!(
                !row.to.is_object() && !row.to.is_array(),
                "a turn cannot create a scene assignment"
            );
            if seen.fields.pointer(path) == base.fields.pointer(path) {
                t.manual.remove(path);
            } else {
                t.manual.insert(path.clone(), edit);
            }
        }
        t.working = Some(seen);
        Ok(json!({"manual":changes,"status":self.status()}))
    }

    pub fn refresh(&mut self, adopt_manual: bool) -> Result<Value> {
        self.authority.check()?;
        let t = self.track.as_mut().context("open a sound first")?;
        if t.uncertain.is_some() {
            t.verify_publication(&self.library)?;
            return Ok(json!({"publication_rechecked":true,"status":self.status()}));
        }
        ensure!(
            t.phase != Phase::LibraryConflict,
            "reopen the changed library entry"
        );
        if let Some(live) = &self.live {
            ensure!(
                !live.stopped() && !adopt_manual,
                "a stopped live session or a manual turn cannot be recovered by a file refresh"
            );
        }
        t.check_file(&self.library)?;
        t.stage(Phase::Validated);
        if self.live.is_some() {
            return Ok(
                json!({"library_rechecked":true, "requires_new_preview":true, "status":self.status()}),
            );
        }
        let plan = t.plan()?;
        let observed = plan.report(t);
        match plan.next {
            None => t.stage(Phase::Conflict),
            Some(next) if adopt_manual => {
                ensure!(!plan.pending.is_empty(), "no pending manual settings");
                t.draft = next;
            }
            Some(_) => {}
        }
        Ok(
            json!({"observed":observed,"adopted":adopt_manual && t.phase!=Phase::Conflict,
            "requires_new_preview":true,"status":self.status()}),
        )
    }

    pub fn accept(&mut self, id: &str) -> Result<Value> {
        self.offline()?;
        let (_, t) = self.active()?;
        t.require(Phase::Auditioning, id)?;
        t.stage(Phase::Validated);
        ensure!(
            t.manual.is_empty() && t.working.as_ref().is_some_and(|d| d.same(&t.draft)),
            "review and adopt pending manual settings before acceptance"
        );
        let yaml = String::from_utf8(t.draft.encode(Format::Yaml)?)?;
        t.stage(Phase::Accepted);
        Ok(json!({"yaml":yaml,"library_writes":0,"status":self.status()}))
    }
}
