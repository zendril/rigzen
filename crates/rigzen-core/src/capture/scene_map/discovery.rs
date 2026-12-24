//! Read-only discovery. A configured MIDI table entry does not identify
//! a trigger, a scene or the physical route taken by a message.
use super::*;
use crate::qc::{MidiMessage, wire};

enum Configuration {
    Control,
    Single { index: usize, pc: u8 },
}

fn configuration(qc: &Qc) -> Result<Configuration, &'static str> {
    if qc.target.is_none()
        || qc
            .state
            .binding
            .as_ref()
            .is_none_or(|b| b.records.len() != 256)
        || qc
            .state
            .directory
            .as_ref()
            .is_none_or(|d| d.slots.len() != 256)
    {
        return Err("full_qc_target_required");
    }
    let (_, title, active) = qc
        .clean_local_position()
        .map_err(|_| "clean_named_local_preset_required")?;
    if !qc.snapshot.scenes.contains_key(&active) {
        return Err("missing_active_scene");
    }
    let raw = qc.working_grid().map_err(|_| "missing_qc_grid")?;
    let first = |table: &str| {
        qc.snapshot
            .midi
            .get(table)?
            .iter()
            .find(|m| **m != MidiMessage::default())
    };
    if first("midi_messages").is_some() {
        return Err("on_load_midi");
    }
    if first("midi_messages_general").is_some() {
        return Err("legacy_midi");
    }

    // The projection supplies a candidate only. Always check the raw
    // records, including duplicate fields, every empty entry and PC 0,
    // through the same strict validators as the selection planner.
    let unsupported = "unsupported_midi_configuration";
    if let Some(message) = first("midi_messages_general_v2") {
        let pc = u8::try_from(message.param3).map_err(|_| unsupported)?;
        let index = wire::native_scene_pc(raw, title, pc)
            .map_err(|_| unsupported)?
            .ok_or(unsupported)?;
        return Ok(Configuration::Single { index, pc });
    }
    check_silent_grid(raw, title).map_err(|_| unsupported)?;
    wire::check_scene_midi(raw).map_err(|_| unsupported)?;
    Ok(Configuration::Control)
}

impl SceneMap {
    /// List verified H90 destinations even when the supplied QC cannot
    /// support a native trial. Discovery never constructs a plan or permit.
    pub fn discover(qc: &Qc, playlist: &Playlist, references: &[Playlist]) -> Result<Value> {
        let h90 = playlist.scene_programs_with_references(references)?;
        let mut readiness = match configuration(qc) {
            Err(reason) => json!({"status":"blocked","reason":reason}),
            Ok(Configuration::Control) => json!({
                "status":"control_only","configuration":"empty_tables"
            }),
            Ok(Configuration::Single { index, pc }) => {
                // The wire validator accepts only PC 0..=98. Resolve the
                // exact destination in the already checked list. A standard
                // layout can qualify without a supplemental reference.
                let slot = pc + 1;
                let current = h90["active_slot"]
                    .as_u64()
                    .context("missing active H90 slot")?;
                let program = h90["programs"]
                    .as_array()
                    .context("missing H90 destinations")?
                    .iter()
                    .find(|row| row["slot"] == slot);
                let referenced = h90["reference_requirements"]["slots"]
                    .as_array()
                    .is_some_and(|slots| slots.iter().any(|s| *s == slot));
                let distinct = current != u64::from(slot);
                let mut report = json!({
                    "configuration":"single_v2_pc","configured_v2_index":index,
                    "channel":1,"program_change":pc,
                    "candidate":{"slot":slot,"program":program.map(|p| &p["name"]),
                        "eligible":program.is_some(),"referenced":referenced,
                        "distinct_from_current":distinct}
                });
                let reason = match (distinct, program) {
                    (false, _) => Some("h90_slot_already_active"),
                    (_, None) => Some("h90_slot_not_eligible"),
                    _ => None,
                };
                if let Some(reason) = reason {
                    report["status"] = "blocked".into();
                    report["reason"] = reason.into();
                } else {
                    report["status"] = "candidate".into();
                }
                report
            }
        };
        readiness["scene_assignment_verified"] = false.into();
        readiness["footswitch_assignment_verified"] = false.into();
        readiness["midi_transmission_verified"] = false.into();
        Ok(json!({"h90":h90,"native_scene_readiness":readiness,
            "device_access":false,"device_writes":0,"selection_authorized":false}))
    }
}
