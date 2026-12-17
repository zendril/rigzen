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
    pub midi_activity: Option<crate::monitor::Activity>,
    pub qc_identity_order_checked: bool,
    pub saved_files_unchanged: Option<usize>,
    pub midi_source_verified: bool,
    pub recall_cause_verified: bool,
}

#[derive(Serialize)]
pub struct PresetCheck {
    #[serde(flatten)]
    observation: SceneCheck,
    from_position: u32,
    from_preset: String,
    to_position: u32,
    to_preset: String,
    to_default_scene: char,
    default_scene_observed: bool,
    predicted_pc: Option<u32>,
    predicted_slot: Option<u32>,
    working_slot_matches: Option<bool>,
    working_program_matches: Option<bool>,
    midi_comparison: serde_json::Value,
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
        anyhow::bail!("transition checks require QC working captures");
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

impl SceneCheck {
    fn observe(
        before_qc: &Qc,
        before_h90: &H90,
        qc: &Qc,
        h90: &H90,
        midi: Option<&[u8]>,
        preset: bool,
    ) -> Result<(u32, u32, Self)> {
        let (from, before) = endpoint(before_qc, before_h90)?;
        let (to, after) = endpoint(qc, h90)?;
        if preset {
            ensure!(
                from != to && before_qc.state.directory == qc.state.directory,
                "preset check requires different QC positions in an unchanged directory"
            );
        } else {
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
        }
        super::guard::ordered(&before_qc.state, &qc.state, !preset)?;
        let bound = before_qc.state.binding.is_some() && qc.state.binding.is_some();
        let saved_files_unchanged =
            if before_h90.saved_hashes.is_empty() || h90.saved_hashes.is_empty() {
                None
            } else {
                ensure!(
                    before_h90.saved_hashes == h90.saved_hashes,
                    "saved H90 files changed between captures"
                );
                Some(h90.saved_hashes.len())
            };
        ensure!(
            [before_h90, h90].iter().all(|h| h
                .state
                .selected_saved_slot
                .is_none_or(|s| s == h.state.working_slot)),
            "use both working selections without slot overrides"
        );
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
        let log = midi.map(Log::parse).transpose()?;
        let observation = SceneCheck {
            h90_slot_changed: before.working_slot != after.working_slot,
            h90_program_changed: program_changed,
            h90_snapshot_bytes_changed: before_h90.snapshot_sha256 != h90.snapshot_sha256,
            before,
            after,
            midi_activity: log.as_ref().map(Log::activity),
            midi_log: log,
            qc_identity_order_checked: bound,
            saved_files_unchanged,
            midi_source_verified: false,
            recall_cause_verified: false,
        };
        Ok((from, to, observation))
    }
}

impl PresetCheck {
    fn new(
        observation: SceneCheck,
        from: (u32, String),
        to: (u32, String, char),
        links: &crate::links::Report,
    ) -> Self {
        let prediction = match links.programs.as_slice() {
            [program] if links.unresolved.is_empty() => match program.references.as_slice() {
                [reference] => Some((program, reference)),
                _ => None,
            },
            _ => None,
        };
        let predicted_pc = prediction.map(|(_, r)| r.program_change);
        let predicted_slot = prediction.map(|(_, r)| r.playlist_slot);
        let active = observation.after.working_slot;
        let comparison = match (&observation.midi_activity, predicted_pc) {
            (_, None) => serde_json::json!({"status":"on_load_unresolved"}),
            (None, Some(_)) => serde_json::json!({"status":"no_log"}),
            (Some(log), Some(pc)) => log.compare(links.channel, pc),
        };
        let (from_position, from_preset) = from;
        let (to_position, to_preset, default) = to;
        Self {
            from_position,
            from_preset,
            to_position,
            to_preset,
            to_default_scene: default,
            default_scene_observed: observation.after.scene == default,
            predicted_pc,
            predicted_slot,
            working_slot_matches: predicted_slot.map(|s| s == active),
            working_program_matches: prediction.map(|(p, _)| p.playlist_slots.contains(&active)),
            observation,
            midi_comparison: comparison,
        }
    }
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
        Self::check_transition(before_qc, before_h90, qc, h90, midi, None)
    }

    /// Use an explicit map for a change of preset. Never reinterpret a
    /// failed same-preset scene check as a preset transition automatically.
    pub fn preset_check(
        before_qc: Qc,
        before_h90: H90,
        qc: Qc,
        h90: H90,
        midi: Option<&[u8]>,
        channel: u8,
        first_pc: u8,
    ) -> Result<Self> {
        Self::check_transition(
            before_qc,
            before_h90,
            qc,
            h90,
            midi,
            Some((channel, first_pc)),
        )
    }

    fn check_transition(
        before_qc: Qc,
        before_h90: H90,
        qc: Qc,
        h90: H90,
        midi: Option<&[u8]>,
        mapping: Option<(u8, u8)>,
    ) -> Result<Self> {
        let (from, to, observation) =
            SceneCheck::observe(&before_qc, &before_h90, &qc, &h90, midi, mapping.is_some())?;
        let to_name = qc.state.name.clone();
        let default = qc.snapshot.default_scene;
        let links = mapping
            .map(|(channel, first_pc)| {
                crate::links::analyze(
                    std::slice::from_ref(&qc.snapshot),
                    h90.report
                        .playlist
                        .as_ref()
                        .context("missing H90 playlist")?,
                    channel,
                    first_pc,
                )
            })
            .transpose()?;
        let mut rig = Self::from_captures(vec![qc], Some(h90), None)?;
        let evidence = rig.captures.as_mut().context("missing paired evidence")?;
        let id = if let Some((channel, first_pc)) = mapping {
            digest(&serde_json::to_vec(&(
                "preset_check_v1",
                before_qc.fingerprint,
                before_h90.manifest,
                &evidence.capture_id,
                midi.map(digest),
                channel,
                first_pc,
            ))?)
        } else {
            digest(&serde_json::to_vec(&(
                "scene_check_v1",
                before_qc.fingerprint,
                before_h90.manifest,
                &evidence.capture_id,
                midi.map(digest),
            ))?)
        };
        evidence.capture_id = id.clone();
        rig.input_sha256.insert("capture", id);
        evidence.warnings.push(if mapping.is_some() {
            "preset_observations_do_not_establish_midi_cause"
        } else {
            "scene_observations_do_not_establish_midi_cause"
        });
        if observation.before.dirty || observation.before.edit_marker == Some(1) {
            evidence.warnings.push(if mapping.is_some() {
                "possible_unsaved_edits_before_preset_change"
            } else {
                "possible_unsaved_edits_before_scene_change"
            });
        }
        match &observation.midi_log {
            None => evidence.warnings.push("no_midi_log"),
            Some(log) if log.is_empty() => evidence.warnings.push("no_pc_or_cc_observed_on_input"),
            Some(_) => evidence
                .warnings
                .push("midi_log_source_and_timing_unverified"),
        }
        if let Some(links) = links {
            let check = PresetCheck::new(
                observation,
                (from, before_qc.state.name),
                (to, to_name, default),
                &links,
            );
            match check.working_slot_matches {
                None => evidence.warnings.push("unresolved_midi"),
                Some(false) => evidence
                    .warnings
                    .push("working_slot_differs_from_on_load_prediction"),
                _ => {}
            }
            evidence.preset_check = Some(check);
            evidence.links = Some(links);
        } else {
            evidence.scene_check = Some(observation);
        }
        Ok(rig)
    }
}
