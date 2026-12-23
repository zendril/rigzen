//! Explicit start and resume only. A durable intent is a point of no
//! return. An interrupted publication can only be reconciled by rereading.
use super::*;

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Issue {
    Blocked,
    Conflict,
    DeliveryUncertain,
    RecoveryRequired,
    VerificationFailed,
}
// Only the in-memory acceptance run can inject an interruption after
// a read-only check and before its completion reaches the journal.
pub(super) enum Pause<'a> {
    Save(Stop<'a>),
    Recall,
    Verification,
}

pub(super) type Issues = BTreeMap<String, Issue>;

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Next {
    PreserveAndInspect,
    Skip,
    Held,
    ReconcileAndVerify,
    VerifyWithoutSaving,
    Create,
    Verify,
}

struct Decision {
    next: Next,
    evidence: coverage::Evidence,
}

impl Phase {
    fn decision(self, action: Action, problem: Option<&Issue>, held: bool) -> Decision {
        use coverage::Evidence;
        let next = match self {
            _ if problem.is_some() => Next::PreserveAndInspect,
            Phase::Complete => Next::Skip,
            _ if held => Next::Held,
            Phase::IntentRecorded => Next::ReconcileAndVerify,
            Phase::DeliveryAttempted | Phase::ReadbackVerified | Phase::PersistenceVerified => {
                Next::VerifyWithoutSaving
            }
            _ if action == Action::Create => Next::Create,
            _ if action == Action::Skip => Next::Skip,
            _ => Next::Verify,
        };
        let evidence = match self {
            Phase::IntentRecorded => Evidence::Uncertain,
            _ if problem.is_some() => Evidence::Held,
            Phase::Complete => Evidence::SimulatedComplete,
            Phase::ReadbackVerified | Phase::PersistenceVerified => Evidence::SimulatedReadback,
            _ => Evidence::Pending,
        };
        Decision { next, evidence }
    }
}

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
            issues.insert("working_edit".into(), Issue::RecoveryRequired);
        }
        for name in &job.dependencies.incompatible {
            issues.insert(format!("profile/{name}"), Issue::Blocked);
        }
        for c in &view.conflicts {
            issues.insert(c.clone(), Issue::Conflict);
        }
        if !self.placement_ok {
            issues.insert("placement".into(), Issue::Blocked);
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
                Some(Issue::Conflict)
            } else if step.action == Action::Blocked {
                Some(Issue::Blocked)
            } else if active && (found != progress.expected || view.invalid.contains(m.key())) {
                Some(match progress.phase {
                    Phase::IntentRecorded => Issue::DeliveryUncertain,
                    Phase::DeliveryAttempted if found.is_none() => Issue::RecoveryRequired,
                    _ => Issue::VerificationFailed,
                })
            } else if !active && (prior != found || view.invalid.contains(m.key())) {
                Some(Issue::Conflict)
            } else {
                None
            };
            if let Some(issue) = issue {
                issues.insert(step.id.clone(), issue);
            }
        }
        if actual != expected {
            issues.insert("preservation".into(), Issue::Conflict);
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
        self.evaluate(store, mode, stop.map(Pause::Save))?
            .report(self)
    }

    pub(super) fn evaluate(
        &self,
        store: &mut impl Storage,
        mode: Mode,
        stop: Option<Pause<'_>>,
    ) -> Result<Outcome> {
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
        if let Some(Pause::Save(stop)) = &stop {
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
        Ok(Outcome {
            graph,
            log,
            mode,
            published,
            before,
            issues,
            observations: fingerprint("simulated-receiver-view", &fresh.slots)?,
        })
    }
}

pub(super) struct Outcome {
    pub graph: Graph,
    pub log: Journal,
    pub issues: Issues,
    pub observations: String,
    pub published: usize,
    mode: Mode,
    before: usize,
}

impl Outcome {
    pub fn complete(&self) -> bool {
        self.issues.is_empty() && self.log.progress().completed.len() == self.graph.steps.len()
    }
    fn report(self, job: &Job) -> Result<Value> {
        let complete = self.complete();
        let Self {
            graph,
            log,
            mode,
            published,
            before,
            issues,
            observations,
        } = self;
        let progress = log.progress();
        let cursor = progress.completed.len();
        let mut remaining = Vec::new();
        let mut actions = Vec::new();
        let mut outcomes = BTreeMap::new();
        for (index, step) in graph.steps.iter().enumerate() {
            let state = progress.at(index);
            let problem = issues.get(&step.id);
            let Decision { next, evidence } =
                state.decision(step.action, problem, !issues.is_empty());
            if index >= cursor && issues.is_empty() {
                remaining.push(json!({"id":step.id,"action":next,"depends_on":step.depends_on}));
            }
            let member = graph.member(job, &step.id);
            if let Some(m) = member {
                outcomes.insert(m.key().to_owned(), evidence);
            }
            let disposition = if let Some(issue) = problem {
                json!(issue)
            } else if state == Phase::IntentRecorded {
                json!(Issue::DeliveryUncertain)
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
        let configuration =
            coverage::Report::new(&job.layout, &job.members, &job.scope, &graph.review)?
                .rehearsal(outcomes, &issues, complete, log.head(), &observations)?;
        Ok(json!({
            "format":"rigzen.restore-rehearsal","version":1,"scope":job.scope,
            "mode":"simulation","simulation_complete":complete,"steps":actions,
            "remaining":remaining,"issues":issues,"recovery_required":!issues.is_empty(),
            "simulated_saves_this_run":published,"verified_creations":progress.created.len(),
            "newly_verified_creations":progress.created.len()-before,
            "reconciled":progress.reconciled,"journal_head":log.head(),
            "review_sha256":graph.review_sha256,"full_replay":mode==Mode::Audit,
            "receiver_bindings":log.original.units,
            "observations_sha256":observations,"configuration_coverage":configuration,
            "recall_strategy":"reopen_independent_simulated_storage_by_position",
            "additional_persistent_writes":0,
            "physical_blockers":graph.blockers,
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
    stop: Option<Pause<'a>>,
    published: usize,
}

impl<S: Storage> Runner<'_, S> {
    fn record(&mut self, phase: Phase, intent: Option<String>, reconciled: bool) -> Result<()> {
        self.log
            .record(self.store, self.graph, phase, intent, reconciled)
    }
    fn pause(&self, id: &str, after: Boundary) -> bool {
        matches!(&self.stop, Some(Pause::Save(s)) if plan::step(s.key) == id && s.after == after)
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
                let bytes = member.staged(&self.log.original.units)?;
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
            } else {
                match &s.task {
                    Task::Recall => self.job.recall(
                        self.store,
                        &self.log.original.units,
                        &graph.expected(self.job, self.log),
                        None,
                    )?,
                    Task::Relationships(key) => self.job.recall(
                        self.store,
                        &self.log.original.units,
                        &graph.expected(self.job, self.log),
                        Some(key),
                    )?,
                    Task::Preservation => self.guard()?,
                    Task::Check | Task::Placement => {}
                }
                if matches!(
                    (&self.stop, &s.task),
                    (Some(Pause::Recall), Task::Recall)
                        | (Some(Pause::Verification), Task::Preservation)
                ) {
                    return Ok(());
                }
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
