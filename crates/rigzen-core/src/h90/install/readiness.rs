//! The experimental writer and the source review must accept exactly
//! the same program shape. Playlist similarity has no bearing on permits.
use super::{Definition, Playlist, codes};
use serde_json::{Value, json};

pub(crate) fn creation_supported(item: &Definition) -> bool {
    crate::h90::models::BOOK
        .layout(codes(item))
        .is_some_and(|shape| shape.create.contains(&item.routing.as_str()))
}

impl Playlist {
    /// Deliberately exclude display names and device-assigned IDs from
    /// this search. Preserve routing, side labels, controls and mappings.
    pub(crate) fn existing_settings(&self, d: &Definition) -> Value {
        let mut matches = Vec::new();
        let mut unresolved = Vec::new();
        let mut candidates = 0;
        for (&slot, e) in &self.entries {
            if e.codes != codes(d) {
                continue;
            }
            candidates += 1;
            match Definition::read(&e.raw) {
                Ok(mut item) => {
                    let renamed = item.name != d.name;
                    item.name.clone_from(&d.name);
                    if &item == d {
                        matches.push(json!({"slot":slot,"title_changed":renamed}));
                    }
                }
                Err(_) => unresolved.push(slot),
            }
        }
        json!({"saved_entries":self.entries.len(),"same_effect_codes":candidates,
            "settings_matches":matches,"unresolved_slots":unresolved,
            "scope":"one_saved_playlist","absence_from_device_proven":false})
    }
}
