//! A pair of user-ordered observations, not a claim about cause, elapsed
//! time, intervening activity, physical wiring or the identity of a device.
use super::{H90, Qc, QcOrigin};
use crate::{Rig, digest, monitor::Log};
use anyhow::{Context, Result, ensure};
use serde::Serialize;

#[derive(Serialize)]
pub struct SceneCheck {
    pub before: Endpoint,
    pub after: Endpoint,
    pub h90_slot_changed: bool,
    pub h90_program_changed: bool,
    pub h90_snapshot_bytes_changed: bool,
    pub midi_log: Option<Log>,
    pub midi_source_verified: bool,
    pub recall_cause_verified: bool,
}

#[derive(Serialize)]
pub struct Endpoint {
    pub scene: char,
    pub dirty: bool,
    pub working_slot: u32,
    pub edit_marker: Option<u8>,
}

fn endpoint(qc: &Qc, h90: &H90) -> Result<(u32, Endpoint)> {
    let QcOrigin::WorkingCapture {
        position,
        active_scene,
        dirty,
        ..
    } = qc.state.origin
    else {
        anyhow::bail!("scene checks require QC working captures");
    };
    Ok((
        position,
        Endpoint {
            scene: active_scene,
            dirty,
            working_slot: h90.state.working_slot,
            edit_marker: h90.state.edit_marker,
        },
    ))
}

impl Rig {
    /// Recipes and ordinary inspection use the second pair. The first pair
    /// and optional MIDI window are additional, immutable review evidence.
    pub fn scene_check(
        before_qc: Qc,
        before_h90: H90,
        qc: Qc,
        h90: H90,
        midi: Option<&[u8]>,
    ) -> Result<Self> {
        let (from, before) = endpoint(&before_qc, &before_h90)?;
        let (to, after) = endpoint(&qc, &h90)?;
        ensure!(
            from == to && before_qc.state.directory == qc.state.directory,
            "QC position or directory changed between captures"
        );
        ensure!(
            before_qc.grid_sha256 == qc.grid_sha256,
            "QC working bytes changed. Cannot isolate a scene change"
        );
        ensure!(
            before.scene != after.scene,
            "same QC scene at both endpoints"
        );
        super::guard::ordered(&before_qc.state, &qc.state, true)?;
        let playlist = before_h90
            .report
            .playlist
            .as_ref()
            .context("missing H90 playlist")?;
        ensure!(
            h90.report.playlist.as_ref() == Some(playlist),
            "H90 playlist changed between captures"
        );
        // Both working slots have already been matched to this playlist by
        // native ID and name. Two positions can refer to the same program.
        let lookup = |slot| {
            playlist
                .slots
                .iter()
                .find(|entry| entry.slot == slot)
                .context("missing H90 slot")
        };
        let program_changed = lookup(before.working_slot)?.id != lookup(after.working_slot)?.id;
        let observation = SceneCheck {
            h90_slot_changed: before.working_slot != after.working_slot,
            h90_program_changed: program_changed,
            h90_snapshot_bytes_changed: before_h90.snapshot_sha256 != h90.snapshot_sha256,
            before,
            after,
            midi_log: midi.map(Log::parse).transpose()?,
            midi_source_verified: false,
            recall_cause_verified: false,
        };
        let mut rig = Self::from_captures(vec![qc], Some(h90), None)?;
        let evidence = rig.captures.as_mut().context("missing paired evidence")?;
        let id = digest(&serde_json::to_vec(&(
            "scene_check_v1",
            before_qc.fingerprint,
            before_h90.manifest,
            &evidence.capture_id,
            midi.map(digest),
        ))?);
        evidence.capture_id = id.clone();
        rig.input_sha256.insert("capture", id);
        evidence
            .warnings
            .push("scene_observations_do_not_establish_midi_cause");
        if observation.before.dirty || observation.before.edit_marker == Some(1) {
            evidence
                .warnings
                .push("possible_unsaved_edits_before_scene_change");
        }
        match &observation.midi_log {
            None => evidence.warnings.push("no_midi_log"),
            Some(log) if log.is_empty() => evidence.warnings.push("no_pc_or_cc_observed_on_input"),
            Some(_) => evidence
                .warnings
                .push("midi_log_source_and_timing_unverified"),
        }
        evidence.scene_check = Some(observation);
        Ok(rig)
    }
}
