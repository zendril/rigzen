//! A scene can only point to a unique, independently comparable saved program.
//! The derived PC uses the same guarded selection path as h90-select.
use super::{Definition, Entry, Playlist, Selection};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[cfg(test)]
mod reference_tests;

// Native comparison already checks each registered object, key, value type
// and address against the firmware profile. Account for the complete saved
// object vectors here too, including every linked position and subdivision.
fn check_unassigned_objects(
    entry: &Entry,
    names: [&str; 2],
    knobs: &Value,
    count: u64,
) -> Result<()> {
    let saved = crate::h90::factory::program(&entry.raw)?;
    let mut total = 0;
    for (bank, side) in ["A", "B"].into_iter().enumerate() {
        let effect = crate::h90::builder::Effect::read(&saved, bank)?;
        let rows = knobs["sides"][side]["controls"]
            .as_array()
            .context("missing H90 object controls")?;
        ensure!(
            effect.code == entry.codes[bank]
                && effect.payload.is_none()
                && effect.assignments.is_empty()
                && effect.objects.is_empty() == matches!(names[bank], "Thru" | "Mute")
                && rows.len() == effect.objects.len()
                && rows
                    .iter()
                    .enumerate()
                    .all(|(i, row)| row["address"] == json!([bank, 6, i])),
            "expected unassigned native H90 objects or a verified empty side"
        );
        total += rows.len();
        for object in &effect.objects {
            let row = rows
                .iter()
                .find(|row| row["key"] == object.name)
                .context("missing native H90 scene control")?;
            let linked = row["linked"]
                .as_object()
                .context("missing linked H90 scene comparison")?;
            ensure!(
                row["status"] == "exact"
                    && row["scalar_status"] == "exact"
                    && row["saved"].is_number()
                    && row["saved"] == row["working"]
                    && linked.len() + 1 == object.properties.len(),
                "native H90 scene control differs or lacks a linked value"
            );
            for &(id, _, _) in &object.properties {
                let field = match id {
                    0 => continue,
                    1 => "position",
                    2 => "subdivision",
                    _ => anyhow::bail!("unsupported linked H90 scene control"),
                };
                let value = linked
                    .get(field)
                    .context("missing linked H90 scene control")?;
                ensure!(
                    value["status"] == "exact"
                        && value["saved"].is_number()
                        && value["saved"] == value["working"],
                    "linked H90 scene control differs"
                );
            }
        }
    }
    ensure!(
        total as u64 == count,
        "incomplete H90 scene object comparison"
    );
    Ok(())
}

impl Playlist {
    pub(super) fn check_scene_reference(&self, observed: &Self, slot: u8) -> Result<Value> {
        let mut checked = self.library_observation(observed, slot)?;
        let entry = &self.entries[&slot];
        let profile = self.device_profile()?;
        let names = entry
            .ids
            .references
            .each_ref()
            .map(|id| profile.effect_name(id));
        let [Some(a), Some(b)] = names else {
            anyhow::bail!("missing H90 scene algorithm identity");
        };
        let report = observed
            .library_working
            .as_ref()
            .context("missing H90 scene comparison")?;
        let knobs = &report["knobs"];
        let count = knobs["knobs"]
            .as_u64()
            .context("missing H90 scene knob count")?;
        ensure!(
            entry.catalog_only
                && ![a, b].contains(&"Looper")
                && knobs["sides"]["A"]["algorithm"] == a
                && knobs["sides"]["B"]["algorithm"] == b
                && count > 0
                && knobs["complete"] == true
                && knobs["matched"] == count
                && knobs["scalar_matches"] == count
                && knobs["scalar_mismatches"] == 0
                && knobs["linked_mismatches"] == 0
                && knobs["linked_unmapped"] == 0
                && knobs["counts"]["mismatches"] == 0
                && knobs["counts"]["unmapped"] == 0
                && knobs["counts"]["normalized"] == 0,
            "H90 scene reference requires identified non-Looper library effects and all knobs matching at native precision"
        );
        let p = &report["performance"];
        ensure!(
            matches!(report["routing"].as_str(), Some("series" | "parallel"))
                && p["routing"] == report["routing"]
                && p["properties_matched"] == 39
                && p["controller_targets_matched"] == 12
                && p["differences"] == json!([])
                && p["assignments"] == json!({}),
            "H90 scene reference requires matching routing, 39 properties and 12 controller targets"
        );
        if [a, b] == ["Hall", "Thru"] {
            // The ordinary reader cannot name these Hall assignments. Keep
            // the exact pre-existing exception for its two observed records.
            ensure!(
                entry.codes == [6160654, 0]
                    && report["routing"] == "series"
                    && count == 10
                    && knobs["sides"]["B"]["controls"] == json!([])
                    && knobs["sides"]["A"]["controls"]
                        .as_array()
                        .is_some_and(|rows| rows.len() == 10
                            && rows.iter().all(|r| matches!(
                                r["status"].as_str(),
                                Some("exact" | "precision")
                            )))
                    && p["unresolved"]
                        == json!([
                            "saved.A.assignment_table",
                            "saved.A.knob5",
                            "saved.A.knob8",
                            "unexpected_mapping.0.6.2",
                            "unexpected_mapping.0.6.8"
                        ])
                    && report["controller_records"]
                        == json!({"saved":2,"working":2,"matched":2,
                        "unresolved":0,"all_match":true,"assignment_semantics_verified":false}),
                "H90 scene reference requires series Hall + Thru with ten matching controls and both matching native records"
            );
        } else {
            // supported_fields_match also requires a nonempty assignment
            // table. Prove absence independently on both sides of the recall.
            ensure!(
                p["unresolved"] == json!([])
                    && report["controller_records"]
                        == json!({"saved":0,"working":0,"matched":0,
                        "unresolved":0,"all_match":true,"assignment_semantics_verified":false}),
                "additional H90 scene references require no controller assignments or unresolved fields"
            );
            check_unassigned_objects(entry, [a, b], knobs, count)?;
        }
        checked["working_controls_matched"] = count.into();
        checked["assignment_semantics_verified"] = false.into();
        Ok(checked)
    }

    pub(crate) fn scene_references<'a>(
        &self,
        references: &'a [Self],
    ) -> Result<BTreeMap<u8, &'a Self>> {
        let mut eligible = BTreeMap::new();
        for archive in references {
            let slot = archive
                .working
                .context("missing H90 scene reference slot")?;
            self.check_scene_reference(archive, slot)?;
            ensure!(
                eligible.insert(slot, archive).is_none(),
                "duplicate H90 scene reference slot"
            );
        }
        Ok(eligible)
    }

    pub(crate) fn scene_requirements(references: &BTreeMap<u8, &Self>) -> Value {
        let mut requirements = json!({"slots":references.keys().collect::<Vec<_>>(),
            "clean_unique_selection_required":true,
            "device_profile_and_identity_must_match":true,"saved_files_required":99,
            "properties_required":39, "controller_targets_required":12,
            "matching_working_fingerprint_required":true,
            "notification_pair_required_on_entry_or_exit":true,
            "assignment_semantics_verified":false,"complete_working_state_verified":false});
        // Preserve the original Hall-only reviews and approval IDs verbatim.
        let mut layouts = BTreeMap::new();
        for (&slot, archive) in references {
            let report = archive
                .library_working
                .as_ref()
                .expect("checked H90 scene reference");
            let knobs = &report["knobs"];
            let linked = ["A", "B"]
                .iter()
                .flat_map(|&side| {
                    knobs["sides"][side]["controls"]
                        .as_array()
                        .into_iter()
                        .flatten()
                })
                .filter_map(|row| row["linked"].as_object())
                .map(|m| m.len())
                .sum::<usize>();
            layouts.insert(slot, json!({
                "routing":report["routing"],
                "algorithms":[knobs["sides"]["A"]["algorithm"],knobs["sides"]["B"]["algorithm"]],
                "knobs_at_native_precision_required":knobs["knobs"],
                "exact_linked_values_required":linked,
                "assignments_must_be_absent":report["controller_records"]["saved"] == 0,
                "matching_native_controller_records_required":report["controller_records"]["saved"]
            }));
        }
        if layouts
            .values()
            .all(|r| r["algorithms"] == json!(["Hall", "Thru"]))
        {
            requirements["routing"] = "series".into();
            requirements["algorithms"] = json!(["Hall", "Thru"]);
            requirements["knobs_at_native_precision_required"] = 10.into();
            requirements["matching_native_controller_records_required"] = 2.into();
        } else {
            requirements["layouts_by_slot"] = json!(layouts);
        }
        requirements
    }

    pub(crate) fn scene_reference_digest(references: &BTreeMap<u8, &Self>) -> Result<String> {
        let identities = references
            .iter()
            .map(|(&slot, r)| Ok((slot, r.fingerprint()?)))
            .collect::<Result<BTreeMap<_, _>>>()?;
        Ok(crate::digest(&serde_json::to_vec(&identities)?))
    }

    pub(crate) fn scene_program(
        &self,
        slot: u8,
        name: &str,
        references: &BTreeMap<u8, &Self>,
    ) -> Result<()> {
        if !references.contains_key(&slot) {
            self.require_alternate(slot)?;
        }
        ensure!(
            self.entries[&slot].name == name,
            "H90 scene program name differs at slot {slot}"
        );
        Ok(())
    }

    pub(crate) fn check_native_scene(
        &self,
        observed: &Self,
        slot: u8,
        references: &BTreeMap<u8, &Self>,
    ) -> Result<()> {
        if let Some(origin) = references.get(&slot) {
            self.check_scene_reference(observed, slot)?;
            ensure!(
                origin.fingerprint()? == observed.fingerprint()?,
                "unexpected H90 working program"
            );
        } else {
            self.check_selection_for(&self.fingerprint()?, observed, Some(slot), None)?;
        }
        Ok(())
    }

    pub(crate) fn scene_state(&self, references: &BTreeMap<u8, &Self>) -> Result<(u8, String)> {
        let slot = self.working.context("missing active H90 program")?;
        let identity = self.fingerprint()?;
        if let Some(origin) = references.get(&slot) {
            origin.check_scene_reference(self, slot)?;
            ensure!(
                origin.fingerprint()? == identity,
                "active H90 program differs from the clean scene reference"
            );
        } else {
            self.require_known_start()?;
        }
        Ok((slot, identity))
    }

    pub(crate) fn scene_selection(
        &self,
        slot: u8,
        name: &str,
        source: &str,
        references: &BTreeMap<u8, &Self>,
    ) -> Result<Option<Selection<'_>>> {
        let (active, _) = self.scene_state(references)?;
        self.scene_program(slot, name, references)?;
        if active == slot {
            return Ok(None);
        }
        let origin = references.get(&active).copied();
        let destination = references.get(&slot).copied();
        if origin.is_some() || destination.is_some() {
            return Selection::scene_reference(self, slot, source, origin, destination).map(Some);
        }
        let definition = Definition::read(&self.entries[&slot].raw)?;
        Selection::new(self, slot, &definition, source).map(Some)
    }

    /// List only programs we can compare after recall. No native IDs or file hashes.
    pub fn scene_programs(&self) -> Result<Value> {
        self.scene_programs_with_references(&[])
    }

    pub fn scene_programs_with_references(&self, archives: &[Self]) -> Result<Value> {
        let references = self.scene_references(archives)?;
        let (active, _) = self.scene_state(&references)?;
        let programs = self
            .entries
            .iter()
            .filter_map(|(&slot, entry)| {
                self.scene_program(slot, &entry.name, &references).ok()?;
                Some(json!({"slot":slot, "name":entry.name}))
            })
            .collect::<Vec<_>>();
        let mut result = json!({"active_slot":active, "programs":programs});
        if !references.is_empty() {
            result["reference_requirements"] = Self::scene_requirements(&references);
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::h90::install::guarded_target;

    #[test]
    fn scene_programs_block_blank_wrong_or_dirty_targets_and_skip_matching() -> Result<()> {
        let mut prior = guarded_target()?;
        let name = prior.entries[&99].name.clone();
        assert_eq!(prior.scene_programs()?["active_slot"], 99);
        let refs = BTreeMap::new();
        assert!(prior.scene_selection(99, &name, "test", &refs)?.is_none());
        assert!(prior.scene_selection(99, "wrong", "test", &refs).is_err());
        assert!(prior.scene_selection(1, "INIT", "test", &refs).is_err());
        assert!(prior.scene_selection(0, "", "test", &refs).is_err());
        prior.edit_marker = Some(1);
        assert!(prior.scene_selection(99, &name, "test", &refs).is_err());
        Ok(())
    }
}
