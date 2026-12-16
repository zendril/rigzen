//! Compare earlier and later archive records without granting write authority.
//! An unchanged directory cannot establish the contents of unrelated QC files.
use super::{H90, Qc, guard::endpoint};
use crate::{h90::sysex::Playlist, source::Source};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[cfg(test)]
mod tests;

impl Qc {
    pub fn compare_directory(&self, earlier: &Self, position: u32) -> Result<Value> {
        let selected = endpoint(&self.state)?;
        ensure!(
            position == selected.position && position < 256,
            "expected the nominated QC position in the later capture"
        );
        let before = earlier
            .state
            .directory
            .as_ref()
            .context("missing earlier QC directory")?;
        let after = self
            .state
            .directory
            .as_ref()
            .context("missing later QC directory")?;
        ensure!(
            before.slots.len() == 256 && after.slots.len() == 256,
            "incomplete QC directory evidence"
        );
        let mut issues = vec![];
        if before.name != after.name {
            issues.push("qc_directory_name_changed");
        }
        if earlier.fingerprint == self.fingerprint {
            issues.push("same_qc_capture");
        }
        let pair = earlier
            .state
            .binding
            .as_ref()
            .zip(self.state.binding.as_ref());
        if let Some((a, b)) = pair {
            if a.device != b.device {
                issues.push("qc_device_changed");
            }
            if a.setlist != b.setlist {
                issues.push("qc_setlist_changed");
            }
            if b.observed_us <= a.observed_us {
                issues.push("qc_observation_not_later");
            }
        } else {
            issues.push("qc_capture_binding_unavailable");
        }
        let records = pair.filter(|(a, b)| a.records.len() == 256 && b.records.len() == 256);
        if records.is_none() {
            issues.push("qc_record_hashes_unavailable");
        }
        let changed = |i: usize| {
            before.slots[i] != after.slots[i]
                || records.is_some_and(|(a, b)| a.records[i] != b.records[i])
        };
        let other: Vec<_> = (0..256)
            .filter(|&i| i != position as usize && changed(i))
            .collect();
        let target_changed = changed(position as usize);
        if let Some((a, b)) = records
            && (a.directory != b.directory) != (target_changed || !other.is_empty())
        {
            issues.push("qc_directory_fingerprint_inconsistent");
        }
        let comparable = issues.is_empty();
        if !other.is_empty() {
            issues.push("other_qc_records_changed");
        }
        Ok(
            json!({"position":position,"earlier_blank_record":records.map(|(a,_)|a.blank_records.contains(&position)),
            "target_record_changed":records.map(|_|target_changed),
            "observed_changes_outside_target":other,
            "other_record_count":255,"other_records_match":comparable.then_some(other.is_empty()),
            "issues":issues,"unrelated_preset_bytes_verified":false,
            "safe_to_write":false}),
        )
    }
}

fn aliases(playlist: &Playlist, targets: &BTreeSet<u32>) -> Vec<u32> {
    let ids = playlist
        .slots
        .iter()
        .filter(|s| targets.contains(&s.slot))
        .map(|s| s.id.as_str())
        .collect::<BTreeSet<_>>();
    playlist
        .slots
        .iter()
        .filter(|s| !targets.contains(&s.slot) && ids.contains(s.id.as_str()))
        .map(|s| s.slot)
        .collect()
}

impl Source {
    /// Only declared roles are excluded. An alias at a third slot is still
    /// unrelated material and its saved bytes must match independently.
    pub fn compare_playlists(&self, earlier: &H90, later: &H90) -> Result<Value> {
        let (primary, manual) = self.program_slots();
        let first = primary
            .or(later.state.selected_saved_slot)
            .context("missing H90 selection")?;
        ensure!(
            later.state.selected_saved_slot == Some(first),
            "H90 primary target mismatch"
        );
        let targets = [Some(first), manual]
            .into_iter()
            .flatten()
            .collect::<BTreeSet<_>>();
        let a = earlier
            .report
            .playlist
            .as_ref()
            .context("missing earlier H90 playlist")?;
        let b = later
            .report
            .playlist
            .as_ref()
            .context("missing later H90 playlist")?;
        ensure!(
            earlier.saved_hashes.len() == 99
                && later.saved_hashes.len() == 99
                && a.slots.len() == 99
                && b.slots.len() == 99,
            "two complete H90 playlist captures required"
        );
        let mut other = vec![];
        let mut changed = vec![];
        let mut issues = vec![];
        for (old, new) in a.slots.iter().zip(&b.slots) {
            ensure!(old.slot == new.slot, "H90 playlist order changed");
            let slot = old.slot;
            if old != new || earlier.saved_hashes[&slot] != later.saved_hashes[&slot] {
                if targets.contains(&slot) {
                    changed.push(slot);
                } else {
                    other.push(slot);
                }
            }
        }
        let shared_before = aliases(a, &targets);
        let shared_after = aliases(b, &targets);
        if !shared_before.is_empty() || !shared_after.is_empty() {
            issues.push("h90_target_has_other_aliases");
        }
        if earlier.manifest == later.manifest {
            issues.push("identical_h90_manifest");
        }
        if a.name != b.name {
            issues.push("h90_playlist_name_changed");
        }
        if !other.is_empty() {
            issues.push("other_h90_slots_changed");
        }
        Ok(json!({"target_slots":targets,"target_changes":changed,
            "other_slot_count":99-targets.len(),"other_slot_changes":other,
            "other_saved_files_and_entries_match":other.is_empty(),
            "shared_before":shared_before,"shared_after":shared_after,"issues":issues,
            "physical_identity_verified":false,"observation_order_verified":false,"safe_to_write":false}))
    }
}
