//! Check source settings against archived observations without conflating a
//! saved H90 program, working control data and a QC working grid.
use super::{H90, Qc, guard::endpoint};
use crate::{
    h90::comparison::{self, Comparison},
    source::Source,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

impl Source {
    pub fn compare_captures(
        &self,
        qc: Option<&Qc>,
        primary: Option<&H90>,
        other: Option<&H90>,
        manual: bool,
    ) -> Result<Value> {
        let (first, second) = self.program_slots();
        let (scene, slot) = self.expected_selection(manual)?;
        if let Some(slot) = first {
            ensure!(
                primary.and_then(|h| h.state.selected_saved_slot) == Some(slot),
                "expected the declared primary saved H90 slot"
            );
        }
        ensure!(
            other.and_then(|h| h.state.selected_saved_slot) == second,
            "expected the declared manual saved H90 slot"
        );
        if let Some(b) = other {
            let a = primary.context("missing primary H90 program")?;
            ensure!(
                a.manifest == b.manifest
                    && a.snapshot_sha256 == b.snapshot_sha256
                    && a.report.playlist == b.report.playlist,
                "both H90 programs must come from the same playlist capture"
            );
        }
        let grid = qc
            .map(|q| {
                q.snapshot
                    .native
                    .as_deref()
                    .context("expected a working QC grid")
            })
            .transpose()?;
        let mut report = self.compare_files(
            grid,
            primary.map(saved).transpose()?,
            other.map(saved).transpose()?,
        )?;
        let qc = qc.map(|q| endpoint(&q.state)).transpose()?;
        let selected = if manual { other } else { primary };
        let active_scene = qc.as_ref().map(|q| q.active_scene);
        let active_slot = selected.map(|h| h.state.working_slot);
        let expected_slot = slot.or_else(|| selected.and_then(|h| h.state.selected_saved_slot));
        let mut issues = vec![];
        if scene != active_scene {
            issues.push("qc_scene_mismatch");
        }
        if active_slot != expected_slot {
            issues.push("h90_slot_mismatch");
        }
        let selection_match = issues.is_empty();
        if qc.as_ref().is_some_and(|q| q.dirty) {
            issues.push("qc_dirty");
        }
        if let (Some(a), Some(b)) = (primary, other)
            && a.state.selected_program_slots == b.state.selected_program_slots
        {
            issues.push("h90_roles_alias_same_saved_program");
        }
        if let Some(h) = selected {
            if h.state.edit_marker == Some(1) {
                issues.push("h90_possible_unsaved_edits");
            }
            if !h.state.differing_side_labels.is_empty() {
                issues.push("h90_side_labels_differ");
            }
            if h.state.working_is_selected_program != Some(true) {
                issues.push("h90_working_program_differs");
            }
            let controls = comparison::from_inputs(h.program.as_ref(), Some(&h.report));
            match &controls {
                Some(Comparison::Controls {
                    differences,
                    unresolved,
                    performance,
                    ..
                }) => {
                    if !performance.differences.is_empty() {
                        issues.push("h90_working_performance_differs");
                    }
                    if !performance.unresolved.is_empty() {
                        issues.push("h90_working_performance_incomplete");
                    }
                    if !differences.is_empty() {
                        issues.push("h90_working_controls_differ");
                    }
                    if !unresolved.is_empty() {
                        issues.push("h90_working_controls_incomplete");
                    }
                }
                _ => issues.push("h90_working_controls_unavailable"),
            }
            report["working_controls"] = json!(controls);
        }
        report["evidence"] = json!("capture_folders");
        report["observation"] = json!({
            "expected_scene":scene,"expected_h90_slot":expected_slot,"manual":manual,
            "selection_match":selection_match,"qc_working":qc,
            "h90_working_slot":active_slot,"h90_edit_marker":selected.and_then(|h|h.state.edit_marker),
            "primary_saved_slots":primary.map(|h|&h.state.selected_program_slots),
            "manual_saved_slots":other.map(|h|&h.state.selected_program_slots),
            "issues":issues,"physical_identity_verified":false,"freshness_verified":false,
            "unrelated_material_verified":false});
        Ok(report)
    }
}

fn saved(h: &H90) -> Result<&[u8]> {
    Ok(&h
        .program
        .as_ref()
        .context("expected an H90 playlist capture with saved programs")?
        .native)
}
