//! Compare observed working state across verified QC archives. These checks
//! never turn a working grid into saved-file evidence or authorize a write.
use super::{Qc, QcOrigin, QcState};
use crate::{Rig, digest, recipe::Recipe, stage::Device};
use anyhow::{Context, Result, ensure};
use serde::Serialize;

#[derive(Serialize)]
pub(super) struct Endpoint {
    pub(super) position: u32,
    pub(super) active_scene: char,
    pub(super) dirty: bool,
}

pub(super) fn endpoint(state: &QcState) -> Result<Endpoint> {
    let QcOrigin::WorkingCapture {
        position,
        active_scene,
        dirty,
        ..
    } = state.origin
    else {
        anyhow::bail!("expected a QC working capture")
    };
    Ok(Endpoint {
        position,
        active_scene,
        dirty,
    })
}

// A legacy capture can support a comparison of visible fields. It cannot
// establish device identity or whether the endpoint was sampled again.
fn changes(a: &QcState, b: &QcState, same_preset: bool) -> Vec<&'static str> {
    let mut issues = Vec::new();
    let (Some(a), Some(b)) = (&a.binding, &b.binding) else {
        return issues;
    };
    if b.observed_us <= a.observed_us {
        issues.push("capture_not_later");
    }
    if a.device != b.device {
        issues.push("device_changed");
    }
    if a.setlist != b.setlist {
        issues.push("setlist_changed");
    }
    if (a.preset == b.preset) != same_preset {
        issues.push("unexpected_preset_identity");
    }
    // Earlier readers may classify the same bytes more conservatively.
    // Preflight separately checks the proposed position in both lists.
    if a.directory != b.directory {
        issues.push("directory_bytes_changed");
    }
    issues
}

pub(super) fn ordered(a: &QcState, b: &QcState, same_preset: bool) -> Result<()> {
    let issues = changes(a, b, same_preset);
    ensure!(
        issues.is_empty(),
        "QC capture mismatch: {}",
        issues.join(", ")
    );
    Ok(())
}

#[derive(Serialize)]
pub struct ReloadCheck {
    pub offline_only: bool,
    before: Endpoint,
    away: Endpoint,
    after: Endpoint,
    pub ordered_identity_matches: bool,
    pub working_bytes_match: bool,
    pub endpoint_scenes_match: bool,
    pub all_clean: bool,
    pub saved_state: &'static str,
}

impl Qc {
    /// Assess a user-supplied before, away and return sequence without
    /// inferring what triggered the change or that the saved bytes match.
    pub fn reload_check(&self, away: &Qc, after: &Qc) -> Result<ReloadCheck> {
        let from = endpoint(&self.state)?;
        let other = endpoint(&away.state)?;
        let to = endpoint(&after.state)?;
        ensure!(
            from.position == to.position && from.position != other.position,
            "expected a different intermediate QC position and return to the source"
        );
        ensure!(
            self.state.directory == away.state.directory
                && self.state.directory == after.state.directory,
            "QC directory changed across reload observations"
        );
        ordered(&self.state, &away.state, false)?;
        ordered(&away.state, &after.state, false)?;
        ordered(&self.state, &after.state, true)?;
        Ok(ReloadCheck {
            offline_only: true,
            ordered_identity_matches: [self, away, after]
                .iter()
                .all(|q| q.state.binding.is_some()),
            working_bytes_match: self.grid_sha256 == after.grid_sha256,
            endpoint_scenes_match: from.active_scene == to.active_scene,
            all_clean: !from.dirty && !other.dirty && !to.dirty,
            before: from,
            away: other,
            after: to,
            saved_state: "unknown",
        })
    }
}

#[derive(Serialize)]
pub struct Preflight {
    pub offline_only: bool,
    pub device_write_allowed: bool,
    pub saved_state: &'static str,
    pub plan_id: String,
    pub check_id: String,
    pub(super) source: Endpoint,
    observed: Endpoint,
    pub destination: u32,
    pub name: String,
    pub working_bytes_match: bool,
    pub blockers: Vec<&'static str>,
}

impl Rig {
    /// Bind a proposed local copy to the reviewed QC edit and a second
    /// observation. This is never a reusable live authorization token.
    pub fn qc_preflight(
        &self,
        recipe: &Recipe,
        plan_id: &str,
        check: &Qc,
        destination: u32,
        name: &str,
    ) -> Result<Preflight> {
        let bundle = recipe.stage(self, plan_id)?;
        ensure!(
            bundle.files.contains_key(&Device::Qc),
            "preflight requires a pending QC change"
        );
        let mut result = self.destination_check(check, destination, name, plan_id)?;
        if bundle.files.contains_key(&Device::H90) {
            result.blockers.push("h90_changes_require_separate_review");
        }
        Ok(result)
    }

    pub(super) fn destination_check(
        &self,
        check: &Qc,
        destination: u32,
        name: &str,
        plan_id: &str,
    ) -> Result<Preflight> {
        ensure!(
            destination < 256,
            "QC destination must be a zero-based position from 0 through 255"
        );
        ensure!(
            !name.is_empty() && name == name.trim() && !name.chars().any(char::is_control),
            "use a nonempty name without surrounding whitespace or control characters"
        );
        let evidence = self
            .captures
            .as_ref()
            .context("preflight requires a QC capture or profile")?;
        let primary = evidence.qc.first().context("missing primary QC capture")?;
        let source = endpoint(primary)?;
        let observed = endpoint(&check.state)?;
        let raw = self
            .qc
            .as_ref()
            .and_then(|q| q.native.as_deref())
            .context("missing primary QC grid")?;
        let working_bytes_match = digest(raw) == check.grid_sha256;
        let mut blockers = changes(primary, &check.state, true);
        if primary.binding.is_none() || check.state.binding.is_none() {
            blockers.push("missing_capture_binding");
        }
        if primary.directory != check.state.directory {
            blockers.push("directory_summary_changed");
        }
        if source.position != observed.position {
            blockers.push("source_position_changed");
        }
        if source.active_scene != observed.active_scene {
            blockers.push("source_scene_changed");
        }
        if source.dirty || observed.dirty {
            blockers.push("unsaved_edits_possible");
        }
        if !working_bytes_match {
            blockers.push("working_bytes_changed");
        }
        if source.position == destination || observed.position == destination {
            blockers.push("destination_is_source");
        }
        if evidence.protected_qc_positions.contains(&destination) {
            blockers.push("destination_protected");
        }

        let directories = [
            primary
                .directory
                .as_ref()
                .context("missing source directory")?,
            check
                .state
                .directory
                .as_ref()
                .context("missing check directory")?,
        ];
        let rows = directories.map(|d| &d.slots[destination as usize]);
        if rows.iter().any(|r| !r.unmarked()) {
            blockers.push("destination_has_metadata");
        }
        if [primary, &check.state]
            .iter()
            .filter_map(|s| s.binding.as_ref())
            .any(|b| !b.blank_records.contains(&destination))
        {
            blockers.push("destination_record_not_blank");
        }
        let folded = name.to_lowercase();
        if directories.iter().any(|d| {
            d.slots
                .iter()
                .any(|s| s.name.trim().to_lowercase() == folded)
        }) {
            blockers.push("name_collision");
        }
        let check_id = digest(&serde_json::to_vec(&(
            "qc-preflight-v1",
            plan_id,
            &check.fingerprint,
            destination,
            name,
        ))?);
        Ok(Preflight {
            offline_only: true,
            device_write_allowed: false,
            saved_state: "unknown",
            plan_id: plan_id.into(),
            check_id,
            source,
            observed,
            destination,
            name: name.into(),
            working_bytes_match,
            blockers,
        })
    }
}
