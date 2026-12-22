//! Reopen a catalog session by reconstructing its plans and checking every
//! intent and readback. Never deserialize an executable permit from disk.
use super::*;
use crate::{live, qc_build};
use rigzen_core::tone::catalog_session::{Extension, Placement};

pub(super) struct Journal<'a> {
    dir: &'a Path,
    catalog: &'a Catalog,
    pub(super) position: u8,
    pub(super) id: String,
    _lock: fs::File,
}

fn prepare(dir: &Path, catalog: &Catalog, draft: &Draft, position: u8) -> Result<Start> {
    Start::new(
        draft,
        catalog,
        vacant(&dir.join("before"))?,
        vacant(&dir.join("check"))?,
        position,
    )
}

pub(super) fn save_draft(dir: &Path, draft: &Draft, catalog: &Catalog) -> Result<()> {
    let yaml = draft.yaml()?;
    write_checked(dir, "tone.yaml", yaml.as_bytes())?;
    ensure!(
        stored(dir, catalog)?.id()? == draft.id()?,
        "catalog definition did not round trip"
    );
    Ok(())
}

pub(super) fn stored(dir: &Path, catalog: &Catalog) -> Result<Draft> {
    Draft::parse(&archive::member(dir, "tone.yaml")?, catalog)
}

pub(super) fn lock(dir: &Path) -> Result<fs::File> {
    ensure!(
        dir.symlink_metadata()?.is_dir(),
        "expected a private QC catalog session directory"
    );
    let path = dir.join("session.lock");
    ensure!(
        path.symlink_metadata()?.is_file(),
        "invalid QC catalog session lock"
    );
    let file = fs::File::open(path)?;
    file.try_lock()
        .context("another process is using this QC catalog session")?;
    Ok(file)
}

pub(super) fn begin_preview(
    dir: &Path,
    catalog: &Catalog,
    draft: &Draft,
    position: u8,
    isolation: Isolation,
) -> Result<Value> {
    Start::validate_request(draft, catalog)?;
    stage::create(dir)?;
    write_new(&dir.join("session.lock"), &[])?;
    let _lock = lock(dir)?;
    save_draft(dir, draft, catalog)?;
    for key in ["before", "check"] {
        let sample = transport::observe(None, isolation, catalog)?;
        live::save_vacant(&sample, &dir.join(key))?;
    }
    let start = prepare(dir, catalog, draft, position)?;
    write_checked(dir, START, &serde_json::to_vec_pretty(start.review())?)?;
    Ok(start.review().clone())
}

impl<'a> Journal<'a> {
    pub(super) fn open(dir: &'a Path, catalog: &'a Catalog) -> Result<Self> {
        let guard = lock(dir)?;
        let review: Value = serde_json::from_slice(&archive::member(dir, START)?)?;
        let position = serde_json::from_value(review["position"].clone())?;
        let id = text_key(&review, "start_id")?.to_owned();
        Ok(Self {
            dir,
            catalog,
            position,
            id,
            _lock: guard,
        })
    }

    fn start(&self) -> Result<Start> {
        let draft = stored(self.dir, self.catalog)?;
        let start = prepare(self.dir, self.catalog, &draft, self.position)?;
        equal(self.dir, START, &serde_json::to_vec_pretty(start.review())?)?;
        ensure!(
            start.review()["start_id"] == self.id,
            "catalog session start changed"
        );
        Ok(start)
    }

    pub(super) fn editing(&self) -> Result<()> {
        self.discardable()?;
        ensure!(
            !self.dir.join(qualify::DIR).try_exists()?,
            "a QC sidechain trial was attempted. Only a fully verified trial can be discarded"
        );
        Ok(())
    }

    pub(super) fn discardable(&self) -> Result<()> {
        ensure!(
            !self.dir.join("finish").try_exists()? && !self.dir.join("discard").try_exists()?,
            "a save or discard was attempted. Read tone status offline. Do not repeat"
        );
        Ok(())
    }

    fn revision(&self, n: usize) -> PathBuf {
        self.dir.join(format!("revision-{n:06}"))
    }

    pub(super) fn current(&self, n: usize) -> Result<Draft> {
        stored(&self.revision(n), self.catalog)
    }

    pub(super) fn count(&self) -> Result<usize> {
        let mut count = 0;
        for item in fs::read_dir(self.dir)? {
            let item = item?;
            let name = item.file_name();
            let key = name
                .to_str()
                .context("unexpected QC catalog session member")?;
            let kind = item.file_type()?;
            match key {
                START | "tone.yaml" | "session.lock" if kind.is_file() => continue,
                qualify::DIR
                | "before"
                | "check"
                | "switch"
                | "placement"
                | "defaults"
                | "finish"
                | "discard"
                    if kind.is_dir() =>
                {
                    continue;
                }
                s if super::reopen::is_child(s)
                    && kind.is_dir()
                    && self.dir.join("finish").is_dir() =>
                {
                    continue;
                }
                s if s.starts_with("revision-") && kind.is_dir() => count += 1,
                _ => anyhow::bail!("unexpected QC catalog session member"),
            }
        }
        ensure!(count <= 999999, "excessive session length");
        ensure!(
            !self.dir.join(qualify::DIR).try_exists()?
                || (count == 1 && !self.dir.join("finish").try_exists()?),
            "unexpected competing QC sidechain trial and edits or save"
        );
        for n in 1..=count {
            ensure!(
                self.revision(n).symlink_metadata()?.is_dir(),
                "incomplete catalog revision chain"
            );
        }
        ensure!(
            !(self.dir.join("finish").try_exists()? && self.dir.join("discard").try_exists()?),
            "unexpected competing terminal operations"
        );
        Ok(count)
    }

    fn placement(&self) -> Result<Placement> {
        let switch = self.dir.join("switch");
        let permit = self.start()?.selection(&self.id)?;
        ensure!(
            qc_build::inspect_steps(&switch, false, true)? == 1,
            "expected a single selection"
        );
        equal(&switch, "build.json", &permit.record()?)?;
        let before = qc_build::observation(&switch, 0)?;
        let blank = qc_build::observation(&switch, 1)?;
        let result = permit.verify_vacant(&before, &blank)?;
        equal(&switch, "result.json", &serde_json::to_vec_pretty(&result)?)?;
        self.start()?.placement(&self.id, before, blank)
    }

    fn placed(&self) -> Result<Session> {
        let placement = self.placement()?;
        let dir = self.dir.join("placement");
        check_steps(&dir, placement.review())?;
        placement.verify(
            &archive::member(&dir, "build.json")?,
            &archive::member(&dir, "result.json")?,
            |n| qc_build::observation(&dir, n),
            vacant(&self.dir.join("defaults"))?,
        )
    }

    fn extended(&self, previous: Session, draft: &Draft, dir: &Path) -> Result<Update> {
        let plan = previous.extend(draft, self.catalog, vacant(&dir.join("observed"))?)?;
        let phase = dir.join("extension");
        check_steps(&phase, plan.review())?;
        plan.verify(
            self.catalog,
            &archive::member(&phase, "build.json")?,
            &archive::member(&phase, "result.json")?,
            |n| qc_build::observation(&phase, n),
            vacant(&dir.join("defaults"))?,
        )
    }

    pub(super) fn reload(&self, count: usize) -> Result<Session> {
        self.replay(count, None)
    }

    /// Only the last independent read can be recovered. All requested
    /// writes must already have their own readbacks and phase receipt.
    pub(super) fn confirm_revision(
        &self,
        count: usize,
        draft: &Draft,
        isolation: Isolation,
    ) -> Result<Value> {
        self.editing()?;
        ensure!(
            count > 0 && self.current(count)?.id()? == draft.id()?,
            "confirm needs the exact last QC catalog definition"
        );
        let verified = self.replay(count, Some(isolation))?;
        let path = self.revision(count).join("verified");
        live::save_vacant(verified.current(), &path)?;
        let mut report = self.reload(count)?.status()?;
        report["device_access"] = true.into();
        report["device_writes"] = 0.into();
        report["confirmed_revision"] = count.into();
        Ok(report)
    }

    fn replay(&self, count: usize, recovery: Option<Isolation>) -> Result<Session> {
        let mut session = self.placed()?;
        for n in 1..=count {
            let dir = self.revision(n);
            let draft = self.current(n)?;
            let mut expected = std::collections::BTreeSet::from([
                "tone.yaml".to_owned(),
                "update.json".to_owned(),
                "verified".to_owned(),
            ]);
            let extends = n > 1 && session.needs_extension(&draft);
            let update = if n == 1 {
                ensure!(
                    draft.id()? == stored(self.dir, self.catalog)?.id()?,
                    "changed initial QC definition"
                );
                session.initial()?
            } else if extends {
                expected.extend(["observed".into(), "extension".into(), "defaults".into()]);
                self.extended(session, &draft, &dir)?
            } else {
                expected.insert("observed".into());
                let cached = session.preview_cached(&draft, self.catalog)?;
                let update =
                    session.preview(&draft, self.catalog, vacant(&dir.join("observed"))?)?;
                update.require_safe_adoption(&cached)?;
                update
            };
            equal(
                &dir,
                "update.json",
                &serde_json::to_vec_pretty(update.review())?,
            )?;
            let changes = dir.join("changes");
            let record = if update.review()["request_count"] == 0 {
                None
            } else {
                expected.insert("changes".into());
                check_steps(&changes, update.review())?;
                Some((
                    archive::member(&changes, "build.json")?,
                    archive::member(&changes, "result.json")?,
                ))
            };
            let recover = recovery.filter(|_| n == count);
            if recover.is_some() {
                // Initial or added models may use every insertion default.
                // Their placement receipts have already been replayed.
                ensure!(
                    (n == 1 || extends || record.is_some())
                        && !dir.join("verified").try_exists()?,
                    "confirm requires a completed placement or settings phase and a missing final read"
                );
                expected.remove("verified");
            }
            ensure!(
                qc_build::members(&dir)? == expected,
                "unexpected or missing QC revision evidence"
            );
            let independent = match recover {
                None => vacant(&dir.join("verified"))?,
                Some(isolation) => {
                    transport::observe(Some(self.position), isolation, self.catalog)?
                }
            };
            session = update.verify(
                record.as_ref().map(|(a, b)| (a.as_slice(), b.as_slice())),
                |i| qc_build::observation(&changes, i),
                independent,
            )?;
        }
        Ok(session)
    }

    pub(super) fn begin(&self, draft: &Draft, isolation: Isolation) -> Result<Value> {
        self.editing()?;
        let start = self.start()?;
        ensure!(
            self.count()? == 0 && stored(self.dir, self.catalog)?.id()? == draft.id()?,
            "the reviewed initial definition or catalog session changed"
        );
        for key in ["switch", "placement", "defaults"] {
            ensure!(
                !self.dir.join(key).try_exists()?,
                "incomplete catalog start. Do not repeat selection or placement"
            );
        }
        transport::select(
            &self.dir.join("switch"),
            start.selection(&self.id)?,
            isolation,
        )?;
        let plan = self.placement()?;
        let id = text_key(plan.review(), "build_id")?.to_owned();
        let structural = requests(plan.review())?;
        transport::build(&self.dir.join("placement"), plan.authorize(&id)?, isolation)?;
        self.confirm(&self.dir.join("defaults"), isolation)?;
        let update = self.placed()?.initial()?;
        self.create_revision(1, draft, None)?;
        count_writes(self.finish(1, draft, update, isolation)?, structural, 1)
    }

    fn confirm(&self, destination: &Path, isolation: Isolation) -> Result<()> {
        let sample = transport::observe(Some(self.position), isolation, self.catalog)?;
        live::save_vacant(&sample, destination)
    }

    fn create_revision(
        &self,
        n: usize,
        draft: &Draft,
        observed: Option<&VacantGrid>,
    ) -> Result<PathBuf> {
        self.editing()?;
        ensure!(
            n <= 999999 && self.count()? + 1 == n,
            "concurrent catalog update or revision limit"
        );
        let dir = self.revision(n);
        stage::create(&dir)?;
        save_draft(&dir, draft, self.catalog)?;
        if let Some(observed) = observed {
            live::save_vacant(observed, &dir.join("observed"))?;
        }
        Ok(dir)
    }

    fn finish(
        &self,
        n: usize,
        draft: &Draft,
        update: Update,
        isolation: Isolation,
    ) -> Result<Value> {
        let mut result = update.review().clone();
        ensure!(
            result["can_apply"] == true,
            "unresolved QC catalog conflict. No settings sent"
        );
        let writes = requests(&result)?;
        let dir = self.revision(n);
        write_checked(&dir, "update.json", &serde_json::to_vec_pretty(&result)?)?;
        if writes != 0 {
            let permit = update.authorize(text_key(&result, "build_id")?)?;
            transport::build(&dir.join("changes"), permit, isolation)?;
        }
        self.confirm(&dir.join("verified"), isolation).context(
            "final QC catalog read failed. Preserve the journal and do not repeat the changes. If all writes have readbacks, use tone confirm",
        )?;
        let status = self.reload(n)?.status()?;
        ensure!(
            status["definition_id"] == draft.id()?,
            "catalog definition changed during verification"
        );
        result["working_sha256"] = status["working_sha256"].clone();
        result["unchanged_outside_plan"] = true.into();
        result["saved"] = false.into();
        Ok(result)
    }

    pub(super) fn observe(
        &self,
        session: Session,
        draft: &Draft,
        isolation: Isolation,
        permissions: Permissions,
    ) -> Result<Change> {
        // Validate the whole revision before even opening the explicit live preview.
        let cached = session.preview_cached(draft, self.catalog)?;
        let extends = session.needs_extension(draft);
        if session.changes_routing(draft)
            || cached["requires_routing_approval"] == true
            || cached["sidechain"]["changes_source"] == true
        {
            permissions.require_routing()?;
        }
        if session.changes_existing_block(draft) {
            ensure!(
                permissions.allow_structure,
                "restart the catalog editor with --allow-structure to change an existing block"
            );
        } else {
            ensure!(
                !extends || permissions.allow_inserts,
                "restart the catalog editor with --allow-inserts to add models"
            );
        }
        let actual = transport::observe(Some(self.position), isolation, self.catalog)?;
        if extends {
            return Ok(Change::Extend(Box::new(session.extend(
                draft,
                self.catalog,
                actual,
            )?)));
        }
        let same = session.current().working_grid() == actual.working_grid()
            && session.status()?["definition_id"] == draft.id()?;
        let update = session.preview(draft, self.catalog, actual)?;
        if update.review()["requires_routing_approval"] == true {
            permissions.require_routing()?;
        }
        update.require_safe_adoption(&cached)?;
        Ok(Change::Settings(Box::new(update), same))
    }

    pub(super) fn commit(
        &self,
        count: usize,
        draft: &Draft,
        change: Change,
        id: &str,
        isolation: Isolation,
    ) -> Result<Value> {
        ensure!(
            change.review()["can_apply"] == true,
            "manual QC catalog conflict: {}. No changes sent",
            change.review()["conflicts"]
        );
        let (update, same) = match change {
            Change::Settings(update, same) => (*update, same),
            Change::Extend(plan) => return self.insert(count + 1, draft, *plan, id, isolation),
        };
        update.require_preview(id)?;
        let mut result = update.review().clone();
        if same && requests(&result)? == 0 {
            result["revision"] = count.into();
            result["working_sha256"] = rigzen_core::digest(update.observed().working_grid()).into();
            result["unchanged_outside_plan"] = true.into();
            result["working_grid_already_matches"] =
                (result["pending_manual_changes"] == serde_json::json!([])).into();
            result["saved"] = false.into();
            return count_writes(result, 0, 0);
        }
        self.create_revision(count + 1, draft, Some(update.observed()))?;
        count_writes(self.finish(count + 1, draft, update, isolation)?, 0, 0)
    }

    fn insert(
        &self,
        n: usize,
        draft: &Draft,
        plan: Extension,
        id: &str,
        isolation: Isolation,
    ) -> Result<Value> {
        ensure!(
            plan.review()["preview_id"] == id,
            "stale QC placement preview"
        );
        let placement = plan.review()["placement"].clone();
        let structural = plan.review().get("structural_change").cloned();
        let routes = plan.review().get("routing_changes").cloned();
        let insertions = plan.review()["insertions"].clone();
        let requests = requests(plan.review())?;
        let dir = self.create_revision(n, draft, Some(plan.observed()))?;
        transport::build(&dir.join("extension"), plan.authorize(id)?, isolation)?;
        self.confirm(&dir.join("defaults"), isolation).context(
            "QC placement could not be confirmed. Preserve the journal and do not repeat",
        )?;
        let update = self.extended(self.reload(n - 1)?, draft, &dir)?;
        let mut result = self.finish(n, draft, update, isolation)?;
        result["settings_preview_id"] = result["preview_id"].clone();
        result["preview_id"] = id.into();
        result["placement"] = placement;
        if let Some(operation) = structural {
            result["structural_change"] = operation;
            result["insertions"] = 0.into();
        } else {
            result["insertions"] = insertions;
        }
        if let Some(routes) = routes {
            result["routing_changes"] = routes;
        }
        count_writes(result, requests, 0)
    }

    fn plan_discard(
        &self,
        session: Session,
        draft: &Draft,
        isolation: Isolation,
    ) -> Result<CatalogDiscard> {
        let trial = self.dir.join(qualify::DIR);
        if trial.try_exists()? {
            qualify::checked(&trial, self.catalog, session)?.discard(draft, isolation)
        } else {
            CatalogDiscard::new(session, draft, isolation)
        }
    }

    pub(super) fn discard(
        &self,
        session: Session,
        draft: &Draft,
        isolation: Isolation,
        approval: Option<&str>,
    ) -> Result<Value> {
        self.discardable()?;
        let plan = self.plan_discard(session, draft, isolation)?;
        let Some(id) = approval else {
            return Ok(plan.review().clone());
        };
        let review = serde_json::to_vec_pretty(plan.review())?;
        transport::discard(&self.dir.join("discard"), plan.authorize(id)?, &review)?;
        self.replay_discard(self.reload(self.count()?)?, draft)
            .context("QC discard evidence did not replay. Do not repeat")
    }

    fn replay_discard(&self, session: Session, draft: &Draft) -> Result<Value> {
        let dir = self.dir.join("discard");
        ensure!(
            qc_build::inspect_steps(&dir, false, true)? == 1,
            "expected exactly one discard"
        );
        let review: Value = serde_json::from_slice(&archive::member(&dir, "build.json")?)?;
        let isolation = serde_json::from_value(review["isolation"].clone())?;
        let plan = self.plan_discard(session, draft, isolation)?;
        equal(
            &dir,
            "build.json",
            &serde_json::to_vec_pretty(plan.review())?,
        )?;
        let result = plan.authorize(text_key(&review, "discard_id")?)?.verify(
            &qc_build::observation(&dir, 0)?,
            &qc_build::observation(&dir, 1)?,
        )?;
        equal(&dir, "result.json", &serde_json::to_vec_pretty(&result)?)?;
        Ok(result)
    }

    pub(super) fn status(&self) -> Result<Value> {
        let n = self.count()?;
        if n == 0 {
            for phase in ["finish", "discard", "defaults", "placement", "switch"] {
                if self.dir.join(phase).try_exists()? {
                    return Ok(interrupted(phase, None, "catalog start did not finish"));
                }
            }
            return Ok(self.start()?.review().clone());
        }
        let session = match self.reload(n) {
            Ok(s) => s,
            Err(e) => {
                let previous = if n > 1 {
                    Some(self.reload(n - 1)?.status()?)
                } else {
                    None
                };
                return Ok(interrupted(
                    &format!("revision-{n:06}"),
                    previous,
                    &format!("{e:#}"),
                ));
            }
        };
        let trial = self.dir.join(qualify::DIR);
        let mut report = if trial.try_exists()? {
            match qualify::checked(&trial, self.catalog, self.reload(n)?) {
                Ok(proof) => proof.status()?,
                Err(e) => {
                    return Ok(interrupted(
                        "sidechain_qualification",
                        Some(session.status()?),
                        &format!("{e:#}"),
                    ));
                }
            }
        } else {
            session.status()?
        };
        report["last_verified_only"] = true.into();
        report["device_access"] = false.into();
        let finish = self.dir.join("finish");
        if finish.try_exists()? {
            match catalog_save::replay(&finish, session, &self.current(n)?) {
                Ok(receipt) => {
                    report["saved"] = true.into();
                    report["persistence"] = receipt;
                }
                Err(e) => {
                    return Ok(interrupted(
                        "save_or_recall",
                        Some(report),
                        &format!("{e:#}"),
                    ));
                }
            }
        } else if self.dir.join("discard").try_exists()? {
            match self.replay_discard(session, &self.current(n)?) {
                Ok(receipt) => {
                    report["discarded"] = true.into();
                    report["discard"] = receipt;
                }
                Err(e) => return Ok(interrupted("discard", Some(report), &format!("{e:#}"))),
            }
        }
        Ok(report)
    }
}

fn requests(review: &Value) -> Result<u64> {
    review["request_count"]
        .as_u64()
        .context("missing QC request count")
}

fn count_writes(mut result: Value, placement: u64, selection: u64) -> Result<Value> {
    let settings = requests(&result)?;
    let grid = placement + settings;
    result["settings_requests"] = settings.into();
    result["placement_requests"] = placement.into();
    result["selection_requests"] = selection.into();
    result["request_count"] = grid.into();
    result["grid_requests"] = grid.into();
    result["total_requests"] = (grid + selection).into();
    Ok(result)
}

pub(super) enum Change {
    Settings(Box<Update>, bool),
    Extend(Box<Extension>),
}

impl Change {
    pub(super) fn review(&self) -> &Value {
        match self {
            Self::Settings(update, _) => update.review(),
            Self::Extend(plan) => plan.review(),
        }
    }
}
