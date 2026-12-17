//! One approved expansion of the current unnamed QC grid. Existing
//! controls can be revised in the same document. Check them for drift
//! before the first insert, then re-plan on exact insertion readbacks.
use super::*;
use crate::qc::source::install::tone::Additions;

struct Prepared {
    review: Value,
    steps: Vec<Action>,
    added: Additions,
}

pub struct Insertion {
    plan: WorkingPlan,
    added: Additions,
    defaults: Definition,
    requested: Tone,
    revision: u32,
    changed: bool,
}

impl Session {
    pub fn needs_insertion(&self, tone: &Tone) -> bool {
        tone.grows(&self.tone)
    }

    fn prepare_insertion(&self, tone: &Tone) -> Result<Prepared> {
        ensure!(
            self.revision > 0,
            "verify initial placement and settings first"
        );
        let e = &self.evidence;
        let added = tone.additions(&self.tone)?;
        self.tone.require_device_controls()?;
        tone.require_device_controls()?;
        tone.check_catalog(e.current.target_data().1)?;
        let plugins = e
            .baseline
            .tone_dependencies(&added.cells.values().copied().collect())?;
        let actual = start::decode_working(e.current.working_grid())?;
        let existing = added
            .existing
            .diff(Some(&self.tone), &self.defaults, &actual)?;
        WorkingPlan::check_models(&existing.goal, &e.install)?;
        let steps = insert_cells(&actual, &added.cells)?;
        ensure!(!steps.is_empty(), "empty QC insertion request");
        for step in &steps {
            step.request(u64::MAX, 'A')?;
        }
        let mut review = json!({
            "format":"rigzen.tone.insertion","version":1,"phase":"placement","mode":"qc",
            "definition_id":tone.id()?,"previous_definition_id":self.tone.id()?,
            "start_id":e.install["plan_id"],"destination":e.position,"revision":self.revision.checked_add(1).context("too many QC revisions")?,
            "before_sha256":digest(e.current.working_grid()), "requested":tone,
            "routing":tone.routing(),"grid":added.cells,"changes":steps,"plugin_dependencies":plugins,
            "can_apply":existing.report["can_apply"],"conflicts":existing.report["conflicts"],
            "manual_changes":existing.report["manual_changes"],"pending_manual_changes":existing.report["pending_manual_changes"],
            "existing_changes":existing.report["changes"],"known_setting_requests":existing.steps.len(),
            "request_count":steps.len(),"insertions":steps.len(),"request_count_scope":"insertions_only",
            "new_settings_require_readback":true,"working_only":true,"includes_save":false,
            "requires_muted_monitoring":true,"requires_insertion_approval":true,"rebuild":false,
            "preset_switches":0,"saves":0,"h90_required":false
        });
        if let Some(points) = tone.split() {
            review["split_and_merge_zero_based"] = json!([points.split, points.mix]);
        }
        review["preview_id"] = digest(&serde_json::to_vec(&review)?).into();
        Ok(Prepared {
            review,
            steps,
            added,
        })
    }

    pub(super) fn cached_insertion(&self, tone: &Tone) -> Result<Value> {
        Ok(self.prepare_insertion(tone)?.review)
    }

    pub fn insertion(mut self, tone: &Tone, observed: VacantGrid) -> Result<Insertion> {
        let changed = self.observe(observed)?;
        let Prepared {
            mut review,
            steps,
            added,
        } = self.prepare_insertion(tone)?;
        review["initial_observation_sha256"] = fingerprint(&self.evidence.current)?.into();
        review["build_id"] = digest(&serde_json::to_vec(&review)?).into();
        Ok(Insertion {
            plan: WorkingPlan {
                purpose: Purpose::TonePlacement,
                evidence: self.evidence,
                review,
                steps,
            },
            added,
            defaults: self.defaults,
            requested: tone.clone(),
            revision: self.revision,
            changed,
        })
    }
}

impl Insertion {
    pub fn review(&self) -> &Value {
        self.plan.review()
    }
    pub fn observed(&self) -> &VacantGrid {
        &self.plan.evidence.current
    }

    pub fn require_preview(&self, id: &str) -> Result<()> {
        ensure!(
            self.review()["can_apply"] == true && self.review()["preview_id"] == id,
            "review the exact insertion preview again. The settings ID cannot approve inserts or resolve a conflict"
        );
        Ok(())
    }

    pub fn authorize(self, id: &str) -> Result<WorkingPermit> {
        self.require_preview(id)?;
        let key = self.review()["build_id"]
            .as_str()
            .context("missing insertion plan")?
            .to_owned();
        self.plan.authorize(&key)
    }

    pub fn verify(
        self,
        record: &[u8],
        receipt: &[u8],
        read: impl FnMut(usize) -> Result<VacantGrid>,
        independent: VacantGrid,
    ) -> Result<Update> {
        ensure!(
            self.review()["can_apply"] == true,
            "insertion had unresolved conflicts"
        );
        let review = self.review().clone();
        let mut e = checked_phase(self.plan, record, receipt, read)?;
        e.confirm_same(&independent)?;
        let actual = start::decode_working(independent.working_grid())?;
        let mut defaults = self.defaults;
        // Keep every prior insertion default. In particular a knob turned
        // since the first revision must never become its own reset value.
        self.added.fill_empty(&mut defaults, &actual)?;
        check_inserted(&mut e, &self.requested, &defaults)?;
        e.current = independent;
        let session = Session {
            defaults,
            tone: self.added.baseline,
            revision: self.revision,
            evidence: e,
        };
        session.plan(&self.requested, self.changed, false, Some(&review))
    }
}
