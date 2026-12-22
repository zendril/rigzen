//! A permit executes one ordered phase. The same receiver checks recorded
//! observations offline, without accepting operations from a journal.
use super::*;

pub(super) struct Phase {
    pub bound: Binding,
    pub review: Value,
    pub current: VacantGrid,
    steps: Vec<Step>,
}

pub struct Permit {
    phase: Phase,
    begun: bool,
    completed: usize,
}

impl Phase {
    pub fn new(
        mut review: Value,
        bound: Binding,
        current: VacantGrid,
        steps: Vec<Step>,
    ) -> Result<Self> {
        let mut scene = current.scene();
        for step in &steps {
            ensure!(
                step.active_scene() == scene,
                "QC settings require the reviewed scene"
            );
            scene = step.next_scene();
        }
        ensure!(
            scene == 'A' && current.scene() == 'A',
            "QC catalog phases must start and end on Scene A"
        );
        review["initial_observation_sha256"] = json!(fingerprint(&current)?);
        review["build_id"] = digest(&serde_json::to_vec(&review)?).into();
        Ok(Self {
            bound,
            review,
            current,
            steps,
        })
    }

    pub fn authorize(self, id: &str) -> Result<Permit> {
        ensure!(
            self.review["build_id"] == id
                && self.review["can_apply"] == true
                && !self.steps.is_empty(),
            "stale, conflicted or empty QC catalog phase"
        );
        Ok(Permit {
            phase: self,
            begun: false,
            completed: 0,
        })
    }

    pub fn verified(
        self,
        record: Option<(&[u8], &[u8])>,
        mut read: impl FnMut(usize) -> Result<VacantGrid>,
        independent: VacantGrid,
    ) -> Result<Self> {
        ensure!(
            self.review["can_apply"] == true,
            "unresolved catalog tone conflict"
        );
        let mut result = if self.steps.is_empty() {
            ensure!(
                record.is_none(),
                "unexpected write journal for unchanged QC grid"
            );
            self
        } else {
            let (intent, receipt) = record.context("missing QC catalog phase journal")?;
            let id = self.review["build_id"]
                .as_str()
                .context("missing QC build ID")?
                .to_owned();
            let mut permit = self.authorize(&id)?;
            ensure!(
                permit.record()? == intent,
                "QC phase differs from the reviewed catalog plan"
            );
            permit.begin(read(0)?)?;
            for i in 1..=permit.count() {
                permit
                    .accept(read(i)?)
                    .with_context(|| format!("QC catalog observation {i}"))?;
            }
            ensure!(
                serde_json::to_vec_pretty(&permit.completed_report()?)? == receipt,
                "QC catalog receipt differs from the recorded observations"
            );
            permit.phase
        };
        confirm(&result.current, &independent)?;
        ensure!(independent.dirty(), "expected a dirty QC working grid");
        result.current = independent;
        Ok(result)
    }
}

impl Permit {
    pub fn record(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec_pretty(&self.phase.review)?)
    }
    pub(crate) fn position(&self) -> u8 {
        self.current().position()
    }
    pub(crate) fn current(&self) -> &VacantGrid {
        &self.phase.current
    }
    pub(crate) fn library(&self) -> Option<&AssetLibrary> {
        self.phase.bound.library.as_ref()
    }
    pub(crate) fn count(&self) -> usize {
        self.phase.steps.len()
    }

    pub(crate) fn begin(&mut self, fresh: VacantGrid) -> Result<()> {
        ensure!(!self.begun, "QC catalog phase already started");
        confirm(self.current(), &fresh)?;
        self.phase.current = fresh;
        self.begun = true;
        Ok(())
    }

    fn next(&self) -> Result<&Step> {
        ensure!(self.begun, "missing fresh QC catalog preflight");
        let step = self
            .phase
            .steps
            .get(self.completed)
            .context("no remaining QC catalog step")?;
        ensure!(
            step.active_scene() == self.current().scene(),
            "unexpected active QC scene"
        );
        Ok(step)
    }

    pub(crate) fn next_scene(&self) -> Result<char> {
        Ok(self.next()?.next_scene())
    }

    pub(crate) fn request(&self, id: u64) -> Result<(u16, Vec<u8>)> {
        let step = self.next()?;
        if matches!(step, Step::Edit((Slot::STEREO, Key::Stereo), _)) {
            step.project(&self.phase.bound, self.current().working_grid())?;
        }
        step.request(&self.phase.bound, id, self.completed)
    }

    pub(crate) fn accept(&mut self, observation: VacantGrid) -> Result<()> {
        let old = self.current();
        old.require_successor(&observation)?;
        ensure!(
            observation.dirty()
                && observation.scene() == self.next_scene()?
                && observation.working_title()?.is_empty(),
            "unexpected QC scene, dirty state or title after update"
        );
        self.next()?.compare(
            &self.phase.bound,
            old.working_grid(),
            observation.working_grid(),
        )?;
        self.phase.current = observation;
        self.completed += 1;
        Ok(())
    }

    pub(crate) fn completed_report(&self) -> Result<Value> {
        ensure!(
            self.begun && self.completed == self.count() && self.current().scene() == 'A',
            "incomplete QC catalog phase"
        );
        let review = &self.phase.review;
        Ok(
            json!({"format":"rigzen.qc.catalog-working-result","version":1,"build_id":review["build_id"],
            "phase":review["phase"],"destination":self.position(),"verified_requests":self.completed,
            "last_observation_sha256":fingerprint(self.current())?,"active_scene":"A",
            "working_sha256":digest(self.current().working_grid()),"dirty":true,
            "directory_unchanged":true,"saved":false,"preset_switched":false,"midi_written":false,
            "audio_verified":false}),
        )
    }
}
