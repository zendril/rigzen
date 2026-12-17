//! Check existing pedal dependencies once per saved program. Extra working
//! observations must agree with the same full playlist. No IDs from this
//! review grant permission to switch, write or skip a live preflight.
use super::{Installer, Playlist, Policy};
use crate::source::Pairings;
use anyhow::{Context, Result, ensure};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

impl Installer {
    pub fn h90_references(
        &self,
        saved: &Playlist,
        extra: &[Playlist],
    ) -> Result<serde_json::Value> {
        ensure!(!self.programs.is_empty(), "this source has no H90 programs");
        ensure!(
            extra.len() < 99,
            "supply at most one observation per position"
        );
        let mut active = BTreeMap::new();
        for (index, target) in std::iter::once(saved).chain(extra).enumerate() {
            let slot = saved
                .reference_observation(target)
                .with_context(|| format!("invalid working observation {index}"))?;
            ensure!(
                active.insert(slot, (index, target)).is_none(),
                "duplicate working observation for program {slot}"
            );
        }
        let mut programs = BTreeMap::new();
        let mut checked = BTreeMap::new();
        let mut blocked = BTreeSet::new();
        let mut missing = BTreeSet::new();
        for (&slot, program) in &self.programs {
            // A blocked or unused program must not hide an unrelated match.
            let requested = BTreeMap::from([(slot, program.clone())]);
            let plan = saved.plan(&self.fingerprint, &requested, &Policy::default())?;
            let review = plan.report();
            let action = &review["actions"][slot.to_string()];
            let mut row = json!({
                "native_encoding":action["native_encoding"]["status"],
                "observation_index":null,"working_controls_matched":null,
                "saved_blockers":review["blockers"],"used_by":[]
            });
            let status = if review["already_satisfied"] != true {
                blocked.insert(slot);
                "saved_program_blocked"
            } else if let Some(&(index, working)) = active.get(&slot) {
                let verified = plan.references(&[(slot, working)])?;
                row["observation_index"] = json!(index);
                row["working_controls_matched"] =
                    verified.report["programs"][slot.to_string()]["working_controls_matched"]
                        .clone();
                checked.extend(verified.programs);
                "existing_reference_checked"
            } else if saved.require_alternate(slot).is_err() {
                blocked.insert(slot);
                "unsupported_working_layout"
            } else {
                missing.insert(slot);
                "missing_working_observation"
            };
            row["status"] = json!(status);
            programs.insert(slot, row);
        }

        let mut presets = BTreeMap::new();
        let mut requested = BTreeSet::new();
        let mut linked = 0;
        for (name, preset) in &self.presets {
            let roles: Option<Pairings> = serde_json::from_value(self.pairings[name].clone())?;
            let mut requires = Vec::new();
            if let Some(binding) = &roles {
                for (slot, role) in [
                    (Some(binding.on_preset_load.slot), "on_preset_load"),
                    (binding.manual.map(|r| r.slot), "manual"),
                ] {
                    let Some(slot) = slot else {
                        continue;
                    };
                    let item = programs.get_mut(&slot).context("undeclared H90 role")?;
                    item["used_by"]
                        .as_array_mut()
                        .context("missing role list")?
                        .push(json!({"preset":name,"role":role}));
                    requires.push(slot);
                    requested.insert(slot);
                }
            }
            let pending = |set: &BTreeSet<u8>| {
                requires
                    .iter()
                    .copied()
                    .filter(|i| set.contains(i))
                    .collect::<Vec<_>>()
            };
            let ready = !requires.is_empty() && requires.iter().all(|i| checked.contains_key(i));
            let status = if requires.is_empty() {
                if preset.midi.is_empty() {
                    "no_h90_role"
                } else {
                    "external_midi_target_unresolved"
                }
            } else if ready {
                // Check both the on-load mapping in the QC and the separate
                // manual role against the same verified native programs.
                self.exercise_pairing(name, preset, &checked)?;
                linked += 1;
                "existing_references_checked"
            } else {
                "incomplete_references"
            };
            presets.insert(
                name,
                json!({"status":status,"pairings":roles,
                "missing_working_slots":pending(&missing),"blocked_slots":pending(&blocked)}),
            );
        }
        let relevant =
            |set: &BTreeSet<u8>| requested.intersection(set).copied().collect::<Vec<_>>();
        let mut result = json!({
            "format":"rigzen.h90-references","version":1,"source_sha256":self.fingerprint,
            "programs":programs,"presets":presets,"observations_checked":active.len(),
            "references_checked":checked.len(),"presets_with_checked_references":linked,
            "missing_working_slots_for_presets":relevant(&missing),
            "blocked_slots_for_presets":relevant(&blocked),
            "offline_only":true,"freshness_proven":false,"physical_pairings_verified":false,
            "device_write_allowed":false,"hardware_ready":false
        });
        self.annotate(&mut result);
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        h90::{self, install::two_roles},
        qc,
        source::{Load, Manual, Source},
    };
    fn setup() -> Result<(Installer, Playlist, Playlist)> {
        let first = h90::source::example_room(false, None);
        let mut second = h90::source::example_room(false, Some(20));
        second.name = "Second voice".into();
        let (_, start, other) = two_roles(&first.encode()?, &second.encode()?)?;
        let q = qc::source::example_preset()?;
        let source = Source::assemble(
            Some(q),
            Some(first),
            Some(second),
            Some(Load {
                channel: 6,
                first_pc: 0,
                slot: 1,
            }),
            Some(Manual {
                scene: 'F',
                slot: 3,
            }),
        )?;
        let mut installer = Installer::source(&source, &Default::default(), None)?;
        let mut solo = installer.presets["preset"].clone();
        solo.name = "Shared program".into();
        installer.presets.insert("single".into(), solo);
        let mut paired = installer.pairings["preset"].clone();
        paired["manual"] = serde_json::Value::Null;
        installer.pairings["single"] = paired;
        Ok((installer, start, other))
    }

    #[test]
    fn shared_slots_are_proved_once_and_a_manual_role_is_never_implied() -> Result<()> {
        let (mut installer, start, other) = setup()?;
        let single = installer.h90_references(&start, &[])?;
        assert_eq!(single["references_checked"], 1);
        assert_eq!(single["presets_with_checked_references"], 1);
        assert_eq!(single["programs"]["1"]["observation_index"], 0);
        assert_eq!(single["programs"]["1"]["working_controls_matched"], 10);
        assert_eq!(
            single["programs"]["1"]["used_by"].as_array().unwrap().len(),
            2
        );
        assert_eq!(single["missing_working_slots_for_presets"], json!([3]));
        assert_eq!(
            single["presets"]["preset"]["status"],
            "incomplete_references"
        );
        assert_eq!(
            single["presets"]["single"]["status"],
            "existing_references_checked"
        );
        let complete = installer.h90_references(&start, std::slice::from_ref(&other))?;
        assert_eq!(complete["programs"]["3"]["observation_index"], 1);
        assert_eq!(complete["presets_with_checked_references"], 2);
        assert_eq!(complete["missing_working_slots_for_presets"], json!([]));
        assert_eq!(
            complete["presets"]["preset"]["pairings"]["program_change"],
            0
        );
        assert_eq!(
            complete["presets"]["preset"]["pairings"]["manual"]["scene"],
            "F"
        );
        for flag in [
            "device_write_allowed",
            "hardware_ready",
            "physical_pairings_verified",
            "freshness_proven",
        ] {
            assert_eq!(complete[flag], false);
        }
        installer.programs.get_mut(&3).unwrap().name = "Changed".into();
        let blocked = installer.h90_references(&start, &[other])?;
        assert_eq!(blocked["blocked_slots_for_presets"], json!([3]));
        assert_eq!(blocked["missing_working_slots_for_presets"], json!([]));
        assert_eq!(blocked["presets_with_checked_references"], 1);
        assert_eq!(blocked["programs"]["3"]["status"], "saved_program_blocked");
        Ok(())
    }

    #[test]
    fn only_needed_selections_appear_once_even_for_shared_or_unused_programs() -> Result<()> {
        let (mut installer, start, other) = setup()?;
        let shared = installer.h90_references(&other, &[])?;
        assert_eq!(shared["missing_working_slots_for_presets"], json!([1]));
        for key in ["preset", "single"] {
            assert_eq!(shared["presets"][key]["missing_working_slots"], json!([1]));
        }
        installer.presets.remove("preset");
        let unused = installer.h90_references(&start, &[])?;
        assert_eq!(
            unused["programs"]["3"]["status"],
            "missing_working_observation"
        );
        assert_eq!(unused["programs"]["3"]["used_by"], json!([]));
        assert_eq!(unused["missing_working_slots_for_presets"], json!([]));
        assert_eq!(unused["presets_with_checked_references"], 1);
        Ok(())
    }

    #[test]
    fn conflicting_playlists_duplicates_and_changed_on_load_messages_fail() -> Result<()> {
        let (mut installer, start, other) = setup()?;
        assert!(
            installer
                .h90_references(&start, std::slice::from_ref(&start))
                .is_err()
        );
        let earlier = h90::install::guarded_target()?;
        assert!(installer.h90_references(&start, &[earlier]).is_err());
        installer
            .presets
            .get_mut("preset")
            .unwrap()
            .midi
            .on_load
            .clear();
        assert!(installer.h90_references(&start, &[other]).is_err());
        Ok(())
    }
}
