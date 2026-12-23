//! Explicit start and resume only. A durable intent is a point of no
//! return. An interrupted publication can only be reconciled by rereading.
use super::*;

type Issues = BTreeMap<String, &'static str>;

impl Graph {
    fn member<'a>(&self, job: &'a Job, id: &str) -> Option<&'a Member> {
        self.placements.get(id).map(|&i| &job.members[i])
    }

    fn expected(&self, job: &Job, log: &Journal) -> Slots {
        let mut slots = log.original.baseline.clone();
        for (id, hash) in &log.progress().created {
            slots.insert(job.members[self.placements[id]].address(), hash.clone());
        }
        slots
    }

    fn check(&self, job: &Job, log: &Journal, view: &Observation) -> Issues {
        let progress = log.progress();
        let mut issues = BTreeMap::new();
        if view.dirty {
            issues.insert("working_edit".into(), "recovery_required");
        }
        let devices = &self.review["dependencies"]["manifest"]["devices"];
        for name in ["qc", "h90"] {
            let profile = &devices[name];
            if !profile.is_null()
                && (profile["target"] != profile["source"]
                    || profile["target"]["runtime_compatible"] != true)
            {
                issues.insert(format!("profile/{name}"), "blocked");
            }
        }
        for c in &view.conflicts {
            issues.insert(c.clone(), "conflict");
        }
        if self.review["placement_projection"].is_null() {
            issues.insert("placement".into(), "blocked");
        }
        let mut expected = self.expected(job, log);
        let mut actual = view.slots.clone();
        for (i, step) in self.steps.iter().enumerate() {
            let Some(m) = self.member(job, &step.id) else {
                continue;
            };
            let name = m.address();
            let found = actual.remove(&name);
            let prior = expected.remove(&name);
            let active = i == progress.completed.len() && progress.expected.is_some();
            let issue = if log.original.unreadable.contains(m.key()) {
                Some("conflict")
            } else if step.action == Action::Blocked {
                Some("blocked")
            } else if active && (found != progress.expected || view.invalid.contains(m.key())) {
                Some(match progress.phase {
                    Phase::IntentRecorded => "delivery_uncertain",
                    Phase::DeliveryAttempted if found.is_none() => "recovery_required",
                    _ => "verification_failed",
                })
            } else if !active && (prior != found || view.invalid.contains(m.key())) {
                Some("conflict")
            } else {
                None
            };
            if let Some(issue) = issue {
                issues.insert(step.id.clone(), issue);
            }
        }
        if actual != expected {
            issues.insert("preservation".into(), "conflict");
        }
        issues
    }
}

impl Job {
    pub fn run(
        &self,
        store: &mut impl Storage,
        mode: Mode,
        stop: Option<Stop<'_>>,
    ) -> Result<Value> {
        let write = matches!(mode, Mode::Start | Mode::Resume);
        let units = self.bindings(store)?;
        let view = self.observe(store, &units)?;
        let (baseline, unreadable) = if mode == Mode::Start {
            (view.slots.clone(), view.invalid.clone())
        } else {
            let original = Header::load(store)?;
            (original.baseline, original.unreadable)
        };
        let graph = self.graph(&baseline, &unreadable)?;
        let original = Header::new(self, units, baseline, unreadable, &graph)?;
        let mut log = Journal::open(store, mode, original, &graph)?;
        if let Some(stop) = &stop {
            ensure!(
                write
                    && graph
                        .steps
                        .iter()
                        .skip(log.progress().completed.len())
                        .any(|s| s.id == plan::step(stop.key) && s.action == Action::Create),
                "interrupt only an unfinished simulated creation"
            );
        }
        let before = log.progress().created.len();
        let mut published = 0;
        let issues = graph.check(self, &log, &view);
        if write && issues.is_empty() && log.progress().completed.len() < graph.steps.len() {
            let mut runner = Runner {
                job: self,
                graph: &graph,
                store,
                log: &mut log,
                stop,
                published: 0,
            };
            runner.advance()?;
            published = runner.published;
            log.save(store)?;
        }
        ensure!(
            self.bindings(store)? == log.original.units,
            "receiver changed during recovery"
        );
        let fresh = self.observe(store, &log.original.units)?;
        let issues = graph.check(self, &log, &fresh);
        let progress = log.progress();
        let cursor = progress.completed.len();
        let mut remaining = Vec::new();
        let mut actions = Vec::new();
        let mut outcomes = BTreeMap::new();
        for (index, step) in graph.steps.iter().enumerate() {
            let state = if index < cursor {
                Phase::Complete
            } else if index == cursor {
                progress.phase
            } else {
                Phase::Pending
            };
            let problem = issues.get(&step.id);
            let uncertain = state == Phase::IntentRecorded;
            let next = if problem.is_some() {
                "preserve_and_inspect"
            } else if state == Phase::Complete {
                "skip"
            } else if !issues.is_empty() {
                "held"
            } else if uncertain {
                "reconcile_and_verify"
            } else if matches!(
                state,
                Phase::DeliveryAttempted | Phase::ReadbackVerified | Phase::PersistenceVerified
            ) {
                "verify_without_saving"
            } else if step.action == Action::Create {
                "create"
            } else if step.action == Action::Skip {
                "skip"
            } else {
                "verify"
            };
            if index >= cursor && issues.is_empty() {
                remaining.push(json!({"id":step.id,"action":next,"depends_on":step.depends_on}));
            }
            let member = graph.member(self, &step.id);
            if let Some(m) = member {
                use coverage::Evidence;
                let status = if uncertain {
                    Evidence::Uncertain
                } else if problem.is_some() {
                    Evidence::Held
                } else if state == Phase::Complete {
                    Evidence::SimulatedComplete
                } else if matches!(state, Phase::ReadbackVerified | Phase::PersistenceVerified) {
                    Evidence::SimulatedReadback
                } else {
                    Evidence::Pending
                };
                outcomes.insert(m.key().to_owned(), status);
            }
            let disposition = if let Some(issue) = problem {
                json!(issue)
            } else if uncertain {
                json!("delivery_uncertain")
            } else {
                json!(state)
            };
            actions.push(
                json!({"id":step.id,"state":disposition,"recorded":state,"next":next,
                "planned":step.action,"depends_on":step.depends_on,"destination":member.map(|m|&m.place),
                "key":member.map(Member::key),"links":member.map(|m|&m.links),
                "reconciled":progress.reconciled.contains(&step.id)}),
            );
        }
        let complete = issues.is_empty() && cursor == graph.steps.len();
        let observations = fingerprint("simulated-receiver-view", &fresh.slots)?;
        let configuration =
            coverage::Report::new(&self.layout, &self.members, &self.scope, &graph.review)?
                .rehearsal(outcomes, &issues, complete, log.head(), &observations)?;
        Ok(json!({
            "format":"rigzen.restore-rehearsal","version":1,"scope":self.scope,
            "mode":"simulation","simulation_complete":complete,"steps":actions,
            "remaining":remaining,"issues":issues,"recovery_required":!issues.is_empty(),
            "simulated_saves_this_run":published,"verified_creations":progress.created.len(),
            "newly_verified_creations":progress.created.len()-before,
            "reconciled":progress.reconciled,"journal_head":log.head(),
            "review_sha256":graph.review["review_sha256"],"full_replay":mode==Mode::Audit,
            "receiver_bindings":log.original.units,
            "observations_sha256":observations,"configuration_coverage":configuration,
            "recall_strategy":"reopen_independent_simulated_storage_by_position",
            "additional_persistent_writes":0,
            "physical_blockers":graph.review["blockers"],
            "device_access":false,"device_writes":0,"device_write_allowed":false,"saved_on_device":false,
            "hardware_ready":false,"recall_verified":false,"audio_verified":false,
            "automatic_retry":false,"execution_allowed":false
        }))
    }
}

struct Runner<'a, S> {
    job: &'a Job,
    graph: &'a Graph,
    store: &'a mut S,
    log: &'a mut Journal,
    stop: Option<Stop<'a>>,
    published: usize,
}

impl<S: Storage> Runner<'_, S> {
    fn record(&mut self, phase: Phase, intent: Option<String>, reconciled: bool) -> Result<()> {
        self.log
            .record(self.store, self.graph, phase, intent, reconciled)
    }
    fn pause(&self, id: &str, after: Boundary) -> bool {
        self.stop
            .as_ref()
            .is_some_and(|s| plan::step(s.key) == id && s.after == after)
    }
    fn guard(&self) -> Result<()> {
        let units = &self.log.original.units;
        ensure!(
            self.job.bindings(self.store)? == *units,
            "receiver binding changed"
        );
        let fresh = self.job.observe(self.store, units)?;
        ensure!(
            self.graph.check(self.job, self.log, &fresh).is_empty(),
            "simulated inventory changed during restore. Inspect before continuing"
        );
        Ok(())
    }

    fn advance(&mut self) -> Result<()> {
        use Phase::*;
        let mut ready = BTreeMap::new();
        let cursor = self.log.progress().completed.len();
        // Check that every pending creation can actually be reconstructed
        // before publishing even the first one. Never stage an uncertain save.
        for (i, s) in self.graph.steps.iter().enumerate().skip(cursor) {
            if s.action == Action::Create && (i != cursor || self.log.progress().expected.is_none())
            {
                let member = self
                    .graph
                    .member(self.job, &s.id)
                    .context("missing member")?;
                let bytes = member.construct(&self.log.original.units)?;
                crate::check_size(&bytes)?;
                member.verify(&self.log.original.units, &bytes)?;
                ready.insert(s.id.clone(), bytes);
            }
        }
        let graph = self.graph;
        while let Some(s) = graph.steps.get(self.log.progress().completed.len()) {
            let id = &s.id;
            if self.log.progress().phase == Pending {
                self.record(PreflightVerified, None, false)?;
                if self.pause(id, Boundary::Preflight) {
                    return Ok(());
                }
            }
            if s.action == Action::Create {
                let m = graph.member(self.job, id).context("missing creation")?;
                match self.log.progress().phase {
                    PreflightVerified => {
                        self.guard()?;
                        let data = ready.remove(id).context("missing verified staging")?;
                        self.record(IntentRecorded, Some(digest(&data)), false)?;
                        if self.pause(id, Boundary::Intent) {
                            return Ok(());
                        }
                        // Failure, including loss of the acknowledgement, must
                        // leave the durable intent. There is no retry edge.
                        self.store.create(m.area(), &m.address(), &data)?;
                        self.published += 1;
                        if self.pause(id, Boundary::AfterSave) {
                            return Ok(());
                        }
                        self.record(DeliveryAttempted, None, false)?;
                        if self.pause(id, Boundary::Delivery) {
                            return Ok(());
                        }
                    }
                    IntentRecorded => {
                        self.reopen(m)?;
                        self.record(DeliveryAttempted, None, true)?;
                    }
                    _ => {}
                }
                if self.log.progress().phase == DeliveryAttempted {
                    self.reopen(m)?;
                    self.record(ReadbackVerified, None, false)?;
                    if self.pause(id, Boundary::Readback) {
                        return Ok(());
                    }
                }
                if self.log.progress().phase == ReadbackVerified {
                    self.reopen(m)?;
                    self.record(PersistenceVerified, None, false)?;
                    if self.pause(id, Boundary::Persistence) {
                        return Ok(());
                    }
                }
            } else if id == "recall" || id.starts_with("relationships/") {
                self.job.recall(
                    self.store,
                    &self.log.original.units,
                    &graph.expected(self.job, self.log),
                    id.strip_prefix("relationships/"),
                )?;
            } else if id == "preservation" {
                self.guard()?;
            }
            self.record(Complete, None, false)?;
            if self.pause(id, Boundary::Complete) {
                return Ok(());
            }
        }
        Ok(())
    }

    fn reopen(&self, m: &Member) -> Result<()> {
        let expected = self
            .log
            .progress()
            .expected
            .as_deref()
            .context("missing intent")?;
        m.reopen(self.store, &self.log.original.units, expected)?;
        Ok(())
    }
}
