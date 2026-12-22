//! A single reversible trial. Only a complete, discarded journal grants
//! a later working edit on exactly the same two-block grid.
use super::*;
use crate::qc::{preset::Block, sweep::Isolation};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Contract {
    Doubler,
    Multivoicer,
    Synth,
}

impl Contract {
    pub(super) fn of(model: u32) -> Option<Self> {
        match model {
            16011 | 16012 => Some(Self::Doubler),
            18012 => Some(Self::Multivoicer),
            30001 => Some(Self::Synth),
            _ => None,
        }
    }

    fn shape(self) -> (&'static str, usize, usize, Option<&'static str>) {
        match self {
            Self::Doubler => ("TRIGGER", 4, 7, None),
            Self::Multivoicer => ("SOURCE", 51, 57, Some("51")),
            Self::Synth => ("S/C SOURCE", 37, 56, Some("4")),
        }
    }

    // Require an explicit shared mode, a complete selector menu and no
    // duplicate or omitted native fields. The second Doubler selector is
    // fixed at its independently observed Mono value for this trial.
    pub(super) fn check_native(
        self,
        raw: &[u8],
        parameters: &[Range<usize>],
        sink: &Block,
    ) -> Result<()> {
        let (_, index, count, _) = self.shape();
        ensure!(
            parameters.len() == count && sink.params.len() == count,
            "wrong QC trial field count"
        );
        for i in [Some(index), (self == Self::Doubler).then_some(5)]
            .into_iter()
            .flatten()
        {
            let fields = fields(raw, parameters[i].clone())?;
            let entries = if i == index { 15 } else { 0 };
            for (tag, n) in [
                (1, 1),
                (2, 1),
                (3, 1),
                (4, 1),
                (5, 8),
                (8, entries),
                (9, entries),
                (10, entries),
            ] {
                ensure!(
                    fields.iter().filter(|f| f.tag == tag).count() == n,
                    "missing or duplicate QC qualification fields"
                );
            }
            let leaves = shared_selector(raw, parameters[i].clone())?;
            if i != index {
                let input = &sink.params[i];
                ensure!(
                    input.expression_min == Some(0.0)
                        && input.expression_max == Some(1.0)
                        && leaves
                            .iter()
                            .all(|span| raw[span.clone()] == 0.5f32.to_le_bytes()),
                    "keep Doubler INPUT at Mono throughout qualification"
                );
            }
        }
        Ok(())
    }

    pub(super) fn link(self, model: u32, catalog: &Catalog) -> Result<Link> {
        let (name, index, fields, display) = self.shape();
        catalog.check_trial_sidechain(model, index, name, display, self == Self::Doubler)?;
        let sink = catalog.trial(model)?;
        ensure!(
            catalog.native_parameter_count(model)? == fields
                && !sink.plugin
                && sink.assets.is_empty()
                && source_allowed(catalog, 10),
            "unsupported sidechain qualification models"
        );
        Ok(Link {
            source: 0,
            source_model: 10,
            sink: 2,
            selector: Selector {
                model,
                index,
                fields,
                qualified_grid: None,
            },
            enabled: true,
        })
    }
}

pub(super) fn signature(bytes: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).into()
}

pub(super) fn check_placement(draft: &Draft, model: u32) -> Result<()> {
    let doc = &draft.doc;
    ensure!(
        !doc.routed()
            && doc.scenes.is_empty()
            && doc.lanes.is_empty()
            && doc.blocks.len() == 2
            && doc
                .blocks
                .get("R1C1")
                .is_some_and(|b| b.id == 10 && b.sidechain.is_none())
            && doc.blocks.get("R1C3").is_some_and(|b| b.id == model)
            && doc
                .blocks
                .values()
                .all(|b| b.controls.is_empty() && b.assets.is_empty() && b.bypass.is_none()),
        "keep the exact two-block trial and all original defaults"
    );
    Ok(())
}

pub(in crate::qc) fn trial_scope(catalog: &Catalog, model: u32) -> Option<Value> {
    let contract = Contract::of(model)?;
    let link = contract.link(model, catalog).ok()?;
    Some(json!({
        "command":"tone qualify-sidechain","at":"R1C3","model":model,
        "source":"R1C1","source_model":10,"selector":contract.shape().0,
        "selector_index":link.selector.index,"native_fields":link.selector.fields,
        "input":if contract==Contract::Doubler{Some("Mono")}else{None},
        "requires_new_vacant_session":true,"requires_unmodified_placement":true,
        "requires_matched_dynamic_menu":true,"request_count":2,"requires_discard":true,
        "completed_trial_loaded":catalog.sidechain_grid(model).is_some(),"permits_save":false
    }))
}

pub(super) fn connected_scope(catalog: &Catalog, model: u32) -> Option<Value> {
    let selector = Contract::of(model)?.link(model, catalog).ok()?.selector;
    catalog.sidechain_grid(model)?;
    Some(json!({
        "at":"R1C3","source":"R1C1","source_model":10,"source_models":[10],"source_cells":["R1C1"],
        "block_count":2,"existing_session_only":true,"requires_new_vacant_session":true,
        "sink":format!("model {model} at R1C3"),"selector_index":selector.index,"native_fields":selector.fields,
        "requires_unit_model_trial":true,"same_unit_sidechain_trial_loaded":true,
        "verified_reversal":true,"verified_discard":true,"requires_exact_grid":true,
        "choices":["R1C1","Off"],"requires_matched_dynamic_menu":true,
        "separate_revision":true,"standalone_trial":false,"permits_save":false,"permits_reopen":false
    }))
}

pub struct SidechainTrial {
    history: History,
    phase: Phase,
    on: Link,
}

/// The only available follow-up operation on this checked trial is a
/// separate, explicitly approved discard of the same vacant working grid.
pub struct QualifiedSidechain {
    session: Session,
    receipt: Value,
    discard_checks: Option<[String; 3]>,
}

impl Session {
    pub fn sidechain_trial(
        self,
        catalog: &Catalog,
        isolation: Isolation,
    ) -> Result<SidechainTrial> {
        let doc = &self.bound.draft.doc;
        let model = doc
            .blocks
            .get("R1C3")
            .context("place the sidechain target at R1C3")?
            .id;
        let contract =
            Contract::of(model).context("this model is outside sidechain qualification")?;
        check_placement(&self.bound.draft, model)?;
        ensure!(
            self.history.revision == 1
                && self.current.dirty()
                && self.current.scene() == 'A'
                && self.current.working_title()?.is_empty()
                && self.history.baseline.position() != self.position()
                && isolation.h90_slot.is_none()
                && !self.bound.reopened
                && !explicit(&self.bound.draft)
                && self.bound.library.is_none()
                && self.pending == json!([])
                && self.manual_revision.is_none()
                && self.actual == self.history.defaults
                && self.actual == self.bound.inspect(self.current.working_grid(), false)?,
            "qualification requires only an untouched model 10 at R1C1 and the test model at R1C3 in a new vacant session"
        );
        let bound = self.next(&self.bound.draft, catalog)?;
        ensure!(
            Catalog::from_target(self.current.target_data().1)?.draft_sha()
                == catalog.target_sha()?,
            "different QC sidechain qualification catalog"
        );
        let on = contract.link(model, catalog)?;
        let off = Link {
            enabled: false,
            ..on
        };
        let original = self.current.working_grid();
        let active = on.project(original)?;
        ensure!(
            off.project(&active)? == original,
            "sidechain trial is not exactly reversible"
        );
        let mut steps = vec![];
        for (link, grid) in [(on, original), (off, &active)] {
            let change = link
                .change(&link.inspect(grid)?)
                .context("missing qualification transition")?;
            change.request(&bound, u64::MAX, steps.len())?;
            steps.push(change);
        }
        ensure!(
            !catalog.trial_reviews().is_empty(),
            "the original QC model journal is required"
        );
        let review = json!({"format":"rigzen.qc.sidechain-trial","version":1,"phase":"sidechain_trial",
            "model_trials_sha256":catalog.trial_reviews(),
            "start_id":self.history.start_id,"revision":self.history.revision,
            "definition_id":bound.draft.id()?,"control_scope_sha256":bound.control_scope()?,
            "position":self.position(),"catalog_sha256":catalog.target_sha()?,"isolation":isolation,
            "at":"R1C3","model":model,"selector":contract.shape().0,
            "selector_index":on.selector.index,"native_fields":on.selector.fields,
            "input":if contract==Contract::Doubler {Some("Mono")}else{None},
            "source_model":10,"source":"R1C1","dynamic_menu_verified":true,"menu_entries":15,
            "changes":["R1C1","Off"],"matched_scenes":8,"request_count":2,"can_apply":true,
            "working_sha256":digest(original),"expected_active_sha256":digest(&active),
            "expected_working_sha256":digest(original),"qualification_only":true,
            "automatic_retry":false,"permits_save":false,"preset_switched":false,"saved":false,
            "h90_access":false,"qualified":false,"audio_verified":false});
        Ok(SidechainTrial {
            history: self.history,
            phase: Phase::new(review, bound, self.current, steps)?,
            on,
        })
    }
}

impl SidechainTrial {
    /// Match only journals already supplied and checked by the caller. The
    /// recorded scope may be narrower than the current inventory. It can
    /// neither introduce a path nor confer permission by itself.
    pub fn evidence_indices(catalog: &Catalog, review: &Value) -> Result<Vec<usize>> {
        let recorded = &review["model_trials_sha256"];
        let trials = catalog.trial_reviews();
        ensure!(
            review["format"] == "rigzen.qc.sidechain-trial"
                && review["version"] == 1
                && recorded
                    .as_array()
                    .is_some_and(|rows| !rows.is_empty() && rows.len() <= trials.len()),
            "the sidechain qualification needs its original model journals"
        );
        let original: Vec<[String; 2]> = serde_json::from_value(recorded.clone())?;
        let mut used = std::collections::BTreeSet::new();
        original
            .iter()
            .map(|row| {
                trials
                    .iter()
                    .enumerate()
                    .find_map(|(i, pair)| (pair == row && used.insert(i)).then_some(i))
                    .context("missing original QC sidechain placement evidence")
            })
            .collect()
    }

    pub fn review(&self) -> &Value {
        &self.phase.review
    }

    pub fn preflight(&self, fresh: &VacantGrid) -> Result<()> {
        confirm(&self.phase.current, fresh)?;
        ensure!(
            !self.on.inspect(fresh.working_grid())?.enabled,
            "start the trial with sidechain Off"
        );
        Ok(())
    }

    pub fn authorize(self, id: &str, fresh: &VacantGrid) -> Result<Permit> {
        self.preflight(fresh)?;
        self.phase.authorize(id)
    }

    pub fn verify(
        self,
        intent: &[u8],
        result: &[u8],
        mut read: impl FnMut(usize) -> Result<VacantGrid>,
        independent: VacantGrid,
    ) -> Result<QualifiedSidechain> {
        let on = self.on;
        let mut fingerprints = vec![];
        let phase = self.phase.verified(
            Some((intent, result)),
            |i| {
                let sample = read(i)?;
                if i != 0 {
                    // Re-plan each selection from its checked hardware readback.
                    // A repeated request would invalidate the trial.
                    let repeat = Link {
                        enabled: i == 1,
                        ..on
                    };
                    let observed = repeat.inspect(sample.working_grid())?;
                    ensure!(
                        repeat.change(&observed).is_none(),
                        "sidechain repeat would require a write"
                    );
                }
                fingerprints.push(fingerprint(&sample)?);
                Ok(sample)
            },
            independent,
        )?;
        let review = &phase.review;
        ensure!(
            fingerprints.len() == 3
                && review["working_sha256"] == digest(phase.current.working_grid())
                && phase.bound.inspect(phase.current.working_grid(), false)?
                    == self.history.defaults,
            "QC qualification did not restore the original grid"
        );
        let mut receipt = review.clone();
        receipt["qualified"] = true.into();
        receipt["can_apply"] = false.into();
        receipt["observations_sha256"] = json!(fingerprints);
        receipt["final_observation_sha256"] = json!(fingerprint(&phase.current)?);
        receipt["repeat_request_counts"] = json!([0, 0]);
        receipt["verified_requests"] = 2.into();
        receipt["source_and_sink_checked"] = true.into();
        receipt["original_working_bytes_restored"] = true.into();
        receipt["directory_unchanged"] = true.into();
        receipt["requires_discard"] = true.into();
        let session = Session {
            bound: phase.bound,
            current: phase.current,
            actual: self.history.defaults.clone(),
            history: self.history,
            pending: json!([]),
            manual_revision: None,
        };
        Ok(QualifiedSidechain {
            session,
            receipt,
            discard_checks: None,
        })
    }
}

impl QualifiedSidechain {
    pub fn receipt(&self) -> &Value {
        &self.receipt
    }
    /// A complete two-step trial has already proved the reversal. Two fresh
    /// reads may establish a newer discard baseline, never an edit or save.
    /// Require both catalogs to match the original blank and the restored
    /// trial independently, as well as matching each other in order.
    pub fn recheck_for_discard(mut self, first: VacantGrid, last: VacantGrid) -> Result<Self> {
        ensure!(
            self.discard_checks.is_none(),
            "QC discard already rechecked"
        );
        let trial = &self.session.current;
        for read in [&first, &last] {
            confirm(trial, read)?;
            successor(&self.session.history.baseline, read, trial.position(), true)?;
        }
        confirm(&first, &last)?;
        self.discard_checks = Some([
            fingerprint(trial)?,
            fingerprint(&first)?,
            fingerprint(&last)?,
        ]);
        self.session.current = last;
        Ok(self)
    }

    pub fn status(&self) -> Result<Value> {
        let mut status = self.session.status()?;
        if let Some(checks) = &self.discard_checks {
            status["discard_observations_sha256"] = json!(checks);
        }
        status["sidechain_qualification"] = self.receipt.clone();
        Ok(status)
    }
    /// Issue the unit-specific grant only after independently replaying the
    /// whole approved discard, including the original clean blank readback.
    pub fn import(
        self,
        catalog: &mut Catalog,
        draft: &Draft,
        intent: &[u8],
        receipt: &[u8],
        before: &VacantGrid,
        after: &VacantGrid,
    ) -> Result<()> {
        let model = self.session.bound.draft.doc.blocks["R1C3"].id;
        let grid = signature(self.session.current.working_grid());
        catalog.check_trial_device(self.session.current.device())?;
        ensure!(
            self.receipt["catalog_sha256"] == catalog.target_sha()?,
            "the current catalog differs from the sidechain trial"
        );
        SidechainTrial::evidence_indices(catalog, &self.receipt)?;
        Contract::of(model)
            .context("missing QC sidechain contract")?
            .link(model, catalog)?;
        let plan: Value = serde_json::from_slice(intent)?;
        let discard = self.discard(draft, serde_json::from_value(plan["isolation"].clone())?)?;
        ensure!(
            intent == serde_json::to_vec_pretty(discard.review())?,
            "different QC sidechain trial discard"
        );
        let id = plan["discard_id"]
            .as_str()
            .context("missing discard approval")?;
        let result = discard.authorize(id)?.verify(before, after)?;
        ensure!(
            receipt == serde_json::to_vec_pretty(&result)?,
            "invalid QC sidechain trial return receipt"
        );
        catalog.record_sidechain_grid(model, grid)
    }

    pub fn discard(self, draft: &Draft, isolation: Isolation) -> Result<wire::CatalogDiscard> {
        wire::CatalogDiscard::plan(self.session, draft, isolation, self.discard_checks)
    }
}
