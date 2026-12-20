//! One unsaved Hall A trial after a checked library selection. Accept
//! exactly one movement and its inverse. Never mint a save or recall.
use super::*;
#[cfg(test)]
#[path = "library_edit_tests.rs"]
mod tests;
use crate::h90::{
    builder::Effect,
    install::{RecallObservation, RestoredLibrary},
    tone::NativeDraft,
};

pub(super) struct Trial {
    selection_id: String,
    saved: u8,
    position: f32,
    forward: Option<String>,
}

const NAMES: [&str; 2] = ["Hall", "Thru"];

// The generic performance reader does not resolve Hall controller records.
// Independently match both full saved records at their exact working rows.
// No other mapping or unresolved performance field is accepted.
fn baseline(start: &WorkingObservation, p: &crate::h90::Program) -> Result<()> {
    let w = &start.working;
    let report = comparison::performance::library(p, w, NAMES)?;
    ensure!(
        report["routing"] == "series"
            && report["knobs"]["complete"] == true
            && report["knobs"]["matched"] == 10,
        "incomplete Hall + Thru working readback"
    );
    let performance = &report["performance"];
    ensure!(
        performance["properties_matched"] == 39
            && performance["controller_targets_matched"] == 12
            && performance["differences"] == json!([])
            && performance["unresolved"]
                .as_array()
                .is_some_and(|rows| rows.iter().all(|reason| matches!(
                    reason.as_str(),
                    Some(
                        "saved.A.assignment_table"
                            | "saved.A.knob5"
                            | "saved.A.knob8"
                            | "unexpected_mapping.0.6.2"
                            | "unexpected_mapping.0.6.8"
                    )
                ))),
        "unexpected Hall program settings or assignments"
    );
    ensure!(
        Effect::read(p, 0)?.code == 6160654
            && report["controller_records"]["all_match"] == true
            && report["controller_records"]["matched"] == 2
            && w.tables.object_modes.is_empty()
            && w.tables.multiple_mappings.is_empty()
            && w.tables.mappings.keys().copied().eq([[0, 6, 2], [0, 6, 8]]),
        "unexpected Hall assignment layout"
    );
    Ok(())
}

impl NativeDraft {
    /// The exact outward selection and the entire clean archive are required,
    /// even if the requested value would make this a read-only operation.
    pub fn library_edit<'a>(
        &self,
        first: &RecallObservation,
        start: &'a WorkingObservation,
        level: u8,
    ) -> Result<ParameterTrial<'a>> {
        ensure!(
            self.names == NAMES && self.program.routing == "series",
            "expected a Hall A + Thru series library draft"
        );
        let recalled = self
            .library_selection(&first.before, start.slot)?
            .verify(first)?;
        ensure!(
            first.after.fingerprint()? == start.inventory.fingerprint()?
                && start.inventory.entries.len() == 99
                && start.working.edit_marker.is_none(),
            "changed Hall selection or marked working state"
        );
        let program = parse_native(&start.inventory.entries[&start.slot].raw)?;
        baseline(start, &program)?;
        let input = WorkingInput::library_hall();
        let requested = self.report["definition"]["a"]["controls"][input.field.name]
            .as_f64()
            .context("set Mod Level explicitly in the saved Hall draft")?;
        ensure!(
            input.accepts(requested)
                && program.algorithm_data[&'A'][input.field.key].as_f64() == Some(requested),
            "Hall Mod Level must start at an exact whole number from 1 to 100"
        );
        let saved = requested as u8;
        let initial = mix::observe(&start.working_data, &[(input, saved)])?;
        let trial = Trial {
            selection_id: recalled["selection_id"]
                .as_str()
                .context("missing selection ID")?
                .to_owned(),
            saved,
            position: initial.positions[0],
            forward: None,
        };
        trial.plan(start, level)
    }
}

impl Trial {
    // Only a delivery that passed readback reaches receipt construction.
    pub(super) fn verification(&self, evidence: &mut Value) {
        evidence["library_controls_checked"] = 10.into();
        evidence["library_assignments_checked"] = 2.into();
        evidence["library_controls_match_saved"] = self.forward.is_some().into();
        evidence["original_position_restored"] = self.forward.is_some().into();
    }

    fn plan(self, before: &WorkingObservation, desired: u8) -> Result<ParameterTrial<'_>> {
        let input = WorkingInput::library_hall();
        let program = parse_native(&before.inventory.entries[&before.slot].raw)?;
        let row = before
            .working
            .controls
            .iter()
            .find(|row| row.address == input.address())
            .context("missing Hall Mod Level knob")?;
        ensure!(
            !row.has_mapping && input.accepts(desired.into()),
            "Hall Mod Level must be unassigned and between 1 and 100"
        );
        let current = before
            .input_status(input, row, &program)
            .map_err(|reason| anyhow::anyhow!("ineligible Hall Mod Level: {reason}"))?;
        let initial = mix::observe(&before.working_data, &[(input, current)])?;
        ensure!(
            initial.positions[0] > 0.
                && if self.forward.is_some() {
                    current != self.saved && (desired == current || desired == self.saved)
                } else {
                    current == self.saved
                },
            "a Hall library trial permits only a repeat or verified reversal"
        );
        let mut review = json!({
            "format":"rigzen.h90.library-knob-trial","version":1,
            "slot":before.slot,"selection_id":self.selection_id,
            "forward_proof":self.forward,"algorithm":"Hall","side":"A",
            "control":input.field.name,"unit":input.field.unit,"whole_numbers":input.bounds(),
            "from":current,"to":desired,"saved_value":self.saved,
            "edit_marker":before.working.edit_marker,"working_only":true,
            "edit_count":usize::from(current != desired),"retry":false,
            "saves":0,"imports":0,"selections":0,
        });
        let write = if current == desired {
            None
        } else {
            let (bytes, hash) = mix::encode(input, desired)?;
            review["property_sha256"] = hash.into();
            review["reverse_property_sha256"] = mix::encode(input, current)?.1.into();
            Some(ParameterWrite(bytes))
        };
        review["edit_id"] = digest(&serde_json::to_vec(&(
            &review,
            before.inventory.fingerprint()?,
            &before.list_body,
            &before.working_body,
        ))?)
        .into();
        Ok(ParameterTrial {
            before,
            review,
            steps: vec![Step {
                input,
                current,
                desired,
                write,
            }],
            initial,
            completed: vec![],
            stopped: false,
            library: Some(self),
        })
    }

    // Called only after checking all unmasked working bytes, controls, and
    // position direction. The selection remains outside ordinary sessions.
    pub(super) fn readback(
        &self,
        trial: &ParameterTrial<'_>,
        working: &Working,
        observed: &mix::Observed,
    ) -> Result<()> {
        let step = &trial.steps[0];
        ensure!(
            step.current != step.desired,
            "a zero-write review has no delivery evidence"
        );
        let saved = parse_native(&trial.before.inventory.entries[&trial.before.slot].raw)?;
        let knobs = comparison::native_controls(&saved, working, NAMES)?;
        ensure!(
            knobs["knobs"] == 10
                && knobs["counts"]["unmapped"] == 0
                && if self.forward.is_some() {
                    step.desired == self.saved
                        && knobs["complete"] == true
                        && matches!(working.edit_marker, None | Some(1))
                        && observed.positions[0].to_bits() == self.position.to_bits()
                } else {
                    knobs["counts"]["mismatches"] == 1
                        && knobs["matched"] == 9
                        && working.edit_marker == Some(1)
                        && observed.positions[0] > 0.
                },
            "unexpected Hall knob, position or edit marker"
        );
        Ok(())
    }
}

impl ParameterTrial<'_> {
    /// Replaying the first delivery binds both the repeat and the reversal.
    pub fn library_followup<'a>(
        &self,
        after: &'a WorkingObservation,
        events: &[u8],
        level: u8,
    ) -> Result<ParameterTrial<'a>> {
        let trial = self
            .library
            .as_ref()
            .filter(|trial| trial.forward.is_none())
            .context("expected the first Hall working edit")?;
        let proof = self.verify(after, events)?;
        Trial {
            selection_id: trial.selection_id.clone(),
            saved: trial.saved,
            position: trial.position,
            forward: Some(digest(&serde_json::to_vec(&(
                &proof,
                digest(events),
                after.inventory.fingerprint()?,
            ))?)),
        }
        .plan(after, level)
    }

    /// Only a complete, observed reversal can establish this return proof.
    pub fn library_restored(
        &self,
        after: &WorkingObservation,
        events: &[u8],
    ) -> Result<RestoredLibrary> {
        let trial = self
            .library
            .as_ref()
            .filter(|trial| trial.forward.is_some())
            .context("expected a Hall reversal")?;
        let proof = self.verify(after, events)?;
        Ok(RestoredLibrary {
            playlist: after.inventory.clone(),
            evidence: crate::h90::install::ReturnEvidence::Reversal(digest(&serde_json::to_vec(
                &(&proof, digest(events), after.inventory.fingerprint()?),
            )?)),
            selection_id: trial.selection_id.clone(),
        })
    }
}
