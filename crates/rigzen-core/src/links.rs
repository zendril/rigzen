//! Potential on-load MIDI links between independent offline exports.
use crate::{
    h90::sysex::Playlist,
    qc::{MidiMessage, Snapshot},
};
use anyhow::{Result, ensure};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Serialize)]
pub struct Report {
    pub source: &'static str,
    pub playlist: String,
    pub channel: u8,
    pub first_pc: u8,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub historical_qc_indices: Vec<usize>,
    pub programs: Vec<Program>,
    pub unresolved: Vec<Unresolved>,
}

#[derive(Serialize)]
pub struct Program {
    /// All positions sharing the same native program, including unreferenced aliases.
    pub playlist_slots: Vec<u32>,
    pub name: String,
    pub shared: bool,
    pub references: Vec<Reference>,
}

#[derive(Serialize)]
pub struct Reference {
    pub qc_index: usize,
    pub preset: String,
    /// Snapshot context only. This does not identify a scene-change trigger.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_scene_at_capture: Option<char>,
    pub midi_index: usize,
    pub program_change: u32,
    pub playlist_slot: u32,
}

#[derive(Serialize)]
pub struct Unresolved {
    pub qc_index: usize,
    pub preset: String,
    pub issues: Vec<Issue>,
}

#[derive(Serialize)]
pub struct Issue {
    pub reason: &'static str,
    pub table: &'static str,
    pub midi_index: Option<usize>,
    pub message: Option<MidiMessage>,
}

const ON_LOAD: &str = "midi_messages";

/// Interpret PC numbers only under the supplied channel and linear offset.
/// This does not verify live wiring, saved state, custom maps, or actual recall.
pub fn analyze(qc: &[Snapshot], playlist: &Playlist, channel: u8, first_pc: u8) -> Result<Report> {
    ensure!(!qc.is_empty(), "at least one QC snapshot is required");
    ensure!((1..=16).contains(&channel), "MIDI channel must be 1–16");
    ensure!(first_pc < 128, "first PC must be 0–127");
    ensure!(!playlist.slots.is_empty(), "empty H90 playlist");
    let mut seen = BTreeSet::new();
    for slot in &playlist.slots {
        ensure!(
            slot.slot > 0 && seen.insert(slot.slot) && !slot.id.is_empty(),
            "invalid or duplicate H90 slot"
        );
    }

    let mut groups: BTreeMap<&str, Program> = BTreeMap::new();
    let mut unresolved = Vec::new();
    for (qc_index, preset) in qc.iter().enumerate() {
        let mut issues = Vec::new();
        let mut candidates = Vec::new();
        for (table, expected) in [
            (ON_LOAD, 12),
            ("midi_messages_general", 10),
            ("midi_messages_general_v2", 120),
        ] {
            let messages = preset
                .midi
                .get(table)
                .map(Vec::as_slice)
                .unwrap_or_default();
            if messages.len() != expected {
                issues.push(Issue {
                    reason: "unexpected_table_length",
                    table,
                    midi_index: None,
                    message: None,
                });
            }
            for (i, &msg) in messages.iter().enumerate() {
                if msg == MidiMessage::default() {
                    continue;
                }
                if table == ON_LOAD && msg.kind == 3 && msg.channel == u32::from(channel) {
                    candidates.push((i, msg));
                } else {
                    // General slots have no proven mapping to scene changes here.
                    issues.push(Issue {
                        reason: "other_midi_message",
                        table,
                        midi_index: Some(i),
                        message: Some(msg),
                    });
                }
            }
        }

        let ambiguous = candidates.len() > 1;
        if candidates.is_empty() {
            issues.push(Issue {
                reason: "no_matching_on_load_pc",
                table: ON_LOAD,
                midi_index: None,
                message: None,
            });
        }
        for (i, msg) in candidates {
            let mut reject = |reason| {
                issues.push(Issue {
                    reason,
                    table: ON_LOAD,
                    midi_index: Some(i),
                    message: Some(msg),
                })
            };
            if ambiguous {
                reject("multiple_on_load_pc");
                continue;
            }
            if msg.param3 > 127 || msg.param3 < u32::from(first_pc) {
                reject("pc_out_of_range");
                continue;
            }
            // Keep the opaque bank words conservative. Only the observed unbanked
            // pattern can participate in a simple linear playlist hypothesis.
            if (msg.param1, msg.param2) != (u32::MAX, u32::MAX) {
                reject("unverified_bank_fields");
                continue;
            }
            let target = msg.param3 - u32::from(first_pc) + 1;
            let Some(slot) = playlist.slots.iter().find(|s| s.slot == target) else {
                reject("slot_missing");
                continue;
            };
            let program = groups.entry(&slot.id).or_insert_with(|| Program {
                playlist_slots: playlist
                    .slots
                    .iter()
                    .filter(|s| s.id == slot.id)
                    .map(|s| s.slot)
                    .collect(),
                name: slot.name.clone(),
                shared: false,
                references: Vec::new(),
            });
            program.shared = !program.references.is_empty() || program.playlist_slots.len() > 1;
            program.references.push(Reference {
                qc_index,
                preset: preset.name.clone(),
                active_scene_at_capture: preset.active_scene,
                midi_index: i,
                program_change: msg.param3,
                playlist_slot: target,
            });
        }
        if !issues.is_empty() {
            unresolved.push(Unresolved {
                qc_index,
                preset: preset.name.clone(),
                issues,
            });
        }
    }
    // Keep native identifiers out of output and ordering.
    let mut programs = groups.into_values().collect::<Vec<_>>();
    programs.sort_by_key(|p| p.playlist_slots[0]);
    Ok(Report {
        source: "offline_midi_hypothesis",
        playlist: playlist.name.clone(),
        channel,
        first_pc,
        historical_qc_indices: Vec::new(),
        programs,
        unresolved,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Rig, h90::sysex::Slot};

    fn snapshot(pc: u32) -> Snapshot {
        let mut s = Rig::demo().qc.unwrap();
        for (name, count) in [
            (ON_LOAD, 12),
            ("midi_messages_general", 10),
            ("midi_messages_general_v2", 120),
        ] {
            s.midi
                .insert(name.to_string(), vec![MidiMessage::default(); count]);
        }
        s.midi.get_mut(ON_LOAD).unwrap()[4] = MidiMessage {
            kind: 3,
            channel: 2,
            param1: u32::MAX,
            param2: u32::MAX,
            param3: pc,
        };
        s
    }

    fn playlist() -> Playlist {
        let slot = |slot, id: &str| Slot {
            slot,
            name: "Repeated".into(),
            id: id.to_string(),
        };
        Playlist {
            name: "Test".into(),
            slots: vec![
                slot(1, "private-one"),
                slot(3, "private-three"),
                slot(4, "private-three"),
            ],
        }
    }

    #[test]
    fn omitted_zero_program_survives_sparse_json_and_protobuf_beside_an_empty_message() {
        use prost::Message;
        let mut s = snapshot(0);
        let table = s.midi.get_mut(ON_LOAD).unwrap();
        for i in [3, 4] {
            let mut sparse = serde_json::to_value(table[i]).unwrap();
            sparse.as_object_mut().unwrap().retain(|_, v| v != 0);
            assert!(sparse.get("param3").is_none());
            let parsed: MidiMessage = serde_json::from_value(sparse).unwrap();
            table[i] = MidiMessage::decode(parsed.encode_to_vec().as_slice()).unwrap();
        }
        assert_eq!(table[3], MidiMessage::default());
        assert_eq!(table[4].kind, 3);
        assert_eq!(table[4].param3, 0);
        let active = analyze(std::slice::from_ref(&s), &playlist(), 2, 0).unwrap();
        assert!(active.unresolved.is_empty());
        let link = &active.programs[0].references[0];
        assert_eq!(
            (link.midi_index, link.program_change, link.playlist_slot),
            (4, 0, 1)
        );
        s.midi.get_mut(ON_LOAD).unwrap()[4] = MidiMessage::default();
        let inactive = analyze(&[s], &playlist(), 2, 0).unwrap();
        assert!(inactive.programs.is_empty());
        assert_eq!(
            inactive.unresolved[0].issues[0].reason,
            "no_matching_on_load_pc"
        );
    }

    #[test]
    fn maps_by_slot_not_title_or_vector_position_and_groups_aliases() {
        let qc = [snapshot(1), snapshot(3), snapshot(4), snapshot(1)];
        let report = analyze(&qc, &playlist(), 2, 1).unwrap();
        assert!(report.unresolved.is_empty());
        assert_eq!(report.programs.len(), 2);
        let [one, other] = report.programs.as_slice() else {
            panic!("missing groups")
        };
        assert!(one.shared);
        assert_eq!(one.playlist_slots, [1]);
        assert_eq!(one.references[1].qc_index, 3);
        assert_eq!(other.playlist_slots, [3, 4]);
        assert_eq!(other.references[1].playlist_slot, 4);
        assert_eq!(other.references[0].midi_index, 4);
        assert!(!serde_json::to_string(&report).unwrap().contains("private-"));
    }

    #[test]
    fn conflicting_pc_and_missing_or_uncertain_routes_stay_unresolved() {
        let mut a = snapshot(0);
        a.midi.get_mut(ON_LOAD).unwrap()[5] = a.midi[ON_LOAD][4];
        let mut bank = snapshot(2);
        bank.midi.get_mut(ON_LOAD).unwrap()[4].param1 = 7;
        let qc = [a, bank, snapshot(1), snapshot(128)];
        let report = analyze(&qc, &playlist(), 2, 0).unwrap();
        assert!(report.programs.is_empty());
        assert_eq!(report.unresolved.len(), 4);
        assert_eq!(report.unresolved[0].issues.len(), 2);
        assert_eq!(
            report.unresolved[1].issues[0].reason,
            "unverified_bank_fields"
        );
        assert_eq!(report.unresolved[2].issues[0].reason, "slot_missing");
        assert_eq!(report.unresolved[3].issues[0].reason, "pc_out_of_range");
        assert!(analyze(&qc, &playlist(), 0, 0).is_err());
        assert!(analyze(&qc, &playlist(), 2, 128).is_err());
        assert!(analyze(&qc, &playlist(), 1, 0).unwrap().programs.is_empty());
    }

    #[test]
    fn keeps_other_traffic_visible_even_with_a_single_candidate() {
        let mut s = snapshot(0);
        s.midi.get_mut("midi_messages_general_v2").unwrap()[98] = MidiMessage {
            kind: 4,
            ..Default::default()
        };
        let report = analyze(&[s], &playlist(), 2, 0).unwrap();
        assert_eq!(report.programs[0].references[0].playlist_slot, 1);
        assert_eq!(report.unresolved[0].issues[0].midi_index, Some(98));
        assert_eq!(
            report.unresolved[0].issues[0].table,
            "midi_messages_general_v2"
        );
        assert_eq!(
            analyze(&[snapshot(0)], &playlist(), 2, 1)
                .unwrap()
                .unresolved[0]
                .issues[0]
                .reason,
            "pc_out_of_range"
        );
    }
}
