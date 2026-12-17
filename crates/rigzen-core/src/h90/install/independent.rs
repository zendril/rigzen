//! Reconstruct both program files without consulting settings, effect
//! references or identities from existing non-INIT playlist entries.
use super::{Definition, Playlist, builder, codes, digest, reidentify};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeMap;

impl Playlist {
    pub(crate) fn verify_source_pair(
        &self,
        after: &Self,
        order: [u8; 2],
        programs: &BTreeMap<u8, Definition>,
    ) -> Result<Value> {
        ensure!(
            order[0] != order[1]
                && programs.len() == 2
                && order.iter().all(|s| programs.contains_key(s)),
            "expected two different declared H90 roles"
        );
        let profile = self
            .profile
            .as_ref()
            .context("a device effect catalog is required")?;
        let mut built = BTreeMap::new();
        for slot in order {
            let initial = self
                .entries
                .get(&slot)
                .context("missing initial H90 slot")?;
            ensure!(
                initial.blank,
                "the H90 source proof requires two original INIT destinations"
            );
            let d = &programs[&slot];
            let ids = profile.reconstruction_ids(&initial.ids.scope, codes(d), slot)?;
            built.insert(slot, builder::build_with(d, &ids)?);
        }
        // Existing entries now serve only as negative checks. The saved
        // programs contribute their three new object IDs for comparison.
        self.check_others(after, &order.into())?;
        let mut reserved = self.reserved();
        let mut records = Vec::new();
        for slot in order {
            let saved = after.entries.get(&slot).context("missing saved program")?;
            saved.ids.ensure_fresh(&reserved)?;
            saved.ids.reserve(&mut reserved);
            let file = &built[&slot];
            let named = reidentify(file, saved.ids.identities())?;
            ensure!(
                named.as_slice() == saved.raw.as_ref() && after.aliases(slot) == [slot],
                "H90 file differs from the independently compiled role at {slot}"
            );
            records.push(json!({"slot":slot,"saved_file_match":true,"own_identities":3,
                "byte_count":file.len(),"rebuilt_sha256":digest(file),"saved_sha256":digest(&named)}));
        }
        Ok(
            json!({"format":"rigzen.independent-programs","version":1,"roles":records,
            "initial_settings_used":false,"reference_sources":["target_effect_catalog","init_destination_scope"],
            "distinct_new_program_and_side_ids":6,"unrelated_saved_entries_checked":97,
            "existing_program_ids_excluded":true,"saved_files_match_after_id_binding":true,
            "delivery_proven":false,"device_write_allowed":false}),
        )
    }
}
