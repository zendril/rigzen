//! Strict bindings for an entire saved playlist. An INIT-looking title is
//! never sufficient. Factory blanks have null side identities. Imported
//! blanks require full target validation and an exact canonical rebuild.
use super::{Buffer, Catalog, Definition, EMPTY, Ids, canonical_id, synthetic};
use crate::{
    capture, digest,
    h90::{self, builder, comparison, sysex::wire},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

// Firmware 1.13.3.91 reports the next higher f32 for 20% on this exact
// Rotary A control after recall. Leave the raw comparison and every other
// value exact, including adjacent floats on other controls.
fn observed_rotary_mix(diffs: &[comparison::Difference], controls: &[h90::sysex::Control]) -> bool {
    let [diff] = diffs else { return false };
    diff.side == 'A'
        && diff.key == "mmis"
        && diff.unit == "%"
        && diff.saved == 20.0
        && diff.working == 20.0f32.next_up()
        && controls.iter().any(|c| {
            c.address == [0, 6, 0]
                && c.key.as_deref() == Some("mmis")
                && c.object == "tjknobs-knob10"
                && c.display.as_deref() == Some("20")
                && c.label.as_deref() == Some("Mix")
                && c.value.as_f64() == Some(f64::from(diff.working))
        })
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Entry {
    pub raw: Arc<[u8]>,
    pub name: String,
    pub ids: Ids,
    pub codes: [u32; 2],
    pub blank: bool,
    pub catalog_only: bool,
}

impl Entry {
    /// Library effects can share numeric codes, even with Thru. Require a
    /// matching device catalog and keep these entries out of legacy bindings.
    pub(super) fn decode_target(raw: Arc<[u8]>, profile: &super::DeviceProfile) -> Result<Self> {
        let (ids, codes) = Ids::read(&raw)?;
        let mut extended = false;
        let book = &h90::models::BOOK;
        for (i, reference) in ids.references.iter().enumerate() {
            let name = profile
                .effect_name(reference)
                .context("saved H90 effect is missing from target catalog")?;
            if name == book.thru.name {
                ensure!(codes[i] == book.thru.code, "conflicting Thru code");
            } else if let Some(m) = book.named(name) {
                extended |= m.code != codes[i];
            } else {
                extended = true;
            }
        }
        if !extended {
            return Self::decode(raw);
        }
        let p = h90::factory::program(&raw)?;
        for i in 0..2 {
            let fx = builder::Effect::read(&p, i)?;
            let has_payload = fx.payload.is_some() || !fx.objects.is_empty();
            let name = profile
                .effect_name(&ids.references[i])
                .context("unknown H90 effect")?;
            let empty = name == book.thru.name || name == "Mute";
            ensure!(
                has_payload != empty && fx.code == codes[i],
                "inconsistent H90 library effect payload"
            );
            if let Some(model) = book.named(name) {
                let data = p
                    .algorithm_data
                    .get(&['A', 'B'][i])
                    .context("absent registered H90 effect")?;
                ensure!(
                    (model.code == fx.code || book.code(fx.code).is_none())
                        && data.get("product_id").and_then(Value::as_str) == Some(model.product)
                        && data.get("version").and_then(Value::as_str) == Some(model.version)
                        && data.get("algorithm_name").and_then(Value::as_str) == Some(name),
                    "conflicting registered H90 identity"
                );
            } else {
                ensure!(book.code(fx.code).is_none(), "conflicting H90 library code");
                if let Some(data) = p.algorithm_data.get(&['A', 'B'][i]) {
                    let product = data
                        .get("product_id")
                        .and_then(Value::as_str)
                        .context("absent product")?;
                    ensure!(
                        data.get("algorithm_name").and_then(Value::as_str) == Some(name)
                            && book.algorithms.iter().all(|m| m.product != product),
                        "conflicting H90 library identity"
                    );
                }
            }
        }
        Ok(Self {
            raw,
            name: p.name,
            ids,
            codes,
            blank: false,
            catalog_only: true,
        })
    }
    pub(super) fn decode(raw: Arc<[u8]>) -> Result<Self> {
        let program = h90::parse_native(&raw)?;
        let (ids, codes) = Ids::read(&raw)?;
        for (i, side) in ['A', 'B'].into_iter().enumerate() {
            let alg = program.algorithm_data.get(&side);
            ensure!(
                alg.is_some() == (codes[i] != 0),
                "H90 effect table and code disagree"
            );
            if codes[i] != 0
                && let Some(model) = h90::models::BOOK.code(codes[i])
            {
                let data = alg.context("absent H90 algorithm")?;
                ensure!(
                    data.get("product_id").and_then(Value::as_str) == Some(model.product)
                        && data.get("version").and_then(Value::as_str) == Some(model.version),
                    "conflicting H90 effect identity"
                );
            }
        }
        let b = Buffer(&raw);
        let r = b.follow(0)?;
        let m = b.required(r, 0)?;
        let empty_side = |n: usize| -> Result<bool> {
            Ok(
                b.has_shape(b.required(m, 3 + n)?, &[18, 24, 4, 8, 0, 12, 16, 0, 20])?
                    && b.has_shape(b.required(r, 2 + n)?, &[4, 4])?,
            )
        };
        let general = b.required(r, 1)?;
        let blank = program.name == "INIT Program"
            && codes == [0, 0]
            && ids.sides == [EMPTY, EMPTY]
            && ids.references[0] == ids.references[1]
            && b.has_shape(r, &[12, 20, 4, 8, 12, 16])?
            && b.has_shape(m, &[26, 24, 4, 8, 0, 12, 16, 0, 0, 0, 0, 0, 20])?
            && (b.has_shape(general, &[4, 6])? || b.has_shape(general, &[4, 4])?)
            && empty_side(0)?
            && empty_side(1)?;
        Ok(Self {
            raw,
            name: program.name,
            ids,
            codes,
            blank,
            catalog_only: false,
        })
    }

    pub(super) fn matches(&self, requested: &Definition) -> bool {
        if self.catalog_only || self.name != requested.name || self.codes != super::codes(requested)
        {
            return false;
        }
        if requested.routing == "series" && h90::models::BOOK.series_trial(self.codes).is_some() {
            return Definition::reference(&self.raw, self.codes).is_ok_and(|d| &d == requested);
        }
        Definition::read(&self.raw).is_ok_and(|d| &d == requested)
    }
}

#[derive(Clone)]
pub struct Playlist {
    pub(super) profile: Option<super::DeviceProfile>,
    pub(super) list: String,
    pub(super) name: String,
    pub(super) entries: BTreeMap<u8, Entry>,
    pub(super) catalog: Catalog,
    pub(super) working: Option<u8>,
    pub(super) working_sha256: String,
    pub(super) working_controls: Option<usize>,
    // Optional diagnostics for a draft-bound selection only.
    pub(super) library_working: Option<Value>,
    // Kept apart from exact matches. This is only used to verify a trial
    // recall and its return. Never grants an edit, save or install.
    pub(super) trial_rounded_mix: bool,
    pub(super) working_performance: Option<Box<comparison::Performance>>,
    pub(super) edit_marker: Option<u8>,
    pub(super) manifest: Option<String>,
}

impl Playlist {
    pub fn device_profile(&self) -> Result<&super::DeviceProfile> {
        self.profile
            .as_ref()
            .context("complete H90 target profile required")
    }

    /// Recheck the saved files, playlist table, active program and both
    /// effect references in every row of a checksum-checked archive.
    pub fn from_capture(manifest: String, files: &BTreeMap<String, Vec<u8>>) -> Result<Self> {
        capture::H90::decode(manifest.clone(), files, true, None)?;
        let syx = &files["snapshot.syx"];
        let report = h90::sysex::inspect(syx)?;
        let working = report
            .working
            .as_ref()
            .context("missing H90 working program")?;
        let (first, last) = syx.split_at(
            syx.iter()
                .position(|b| *b == 0xf7)
                .context("missing playlist frame")?
                + 1,
        );
        let mut budget = crate::MAX_INPUT_BYTES;
        let (kind, data) = wire::decode(first, &mut budget)?;
        ensure!(kind == 0x28, "expected a playlist");
        let b = Buffer(&data);
        let root = b.follow(0)?;
        let table = b.required(b.required(root, 1)?, 0)?;
        let list = b.text(table, 0)?;
        ensure!(
            canonical_id(&list) && list != EMPTY,
            "invalid H90 playlist identity"
        );
        let profile = match (files.get("identity.syx"), files.get("effects.syx")) {
            (None, None) => None,
            (Some(device), Some(effects)) => Some(super::DeviceProfile::decode(device, effects)?),
            _ => anyhow::bail!("incomplete H90 target profile"),
        };
        let mut catalog = Catalog::default();
        let mut entries = BTreeMap::new();
        let mut unique = BTreeMap::<String, Entry>::new();
        for row in b.tables(table, 3, 99)? {
            let index = b.uint(row, 5)?;
            ensure!(index < 99, "invalid H90 index");
            let slot = index as u8 + 1;
            let id = b.text(row, 0)?;
            let native = &files[&format!("{slot:02}.pgm90")];
            let entry = if let Some(v) = unique.get(&id) {
                ensure!(&*v.raw == native.as_slice(), "inconsistent H90 alias");
                v.clone()
            } else {
                let v = match &profile {
                    Some(p) => Entry::decode_target(Arc::from(native.as_slice()), p),
                    None => Entry::decode(Arc::from(native.as_slice())),
                }
                .with_context(|| format!("reading H90 slot {slot}"))?;
                if v.catalog_only {
                    catalog.check_scope(&v.ids)?;
                } else {
                    catalog.register(&v.ids, v.codes)?;
                }
                unique.insert(id.clone(), v.clone());
                v
            };
            ensure!(
                id == entry.ids.program
                    && b.name(row)? == entry.name
                    && b.text(row, 4)? == list
                    && entry.ids.references == [b.text(row, 2)?, b.text(row, 3)?],
                "H90 slot {slot} and saved references disagree"
            );
            ensure!(
                entries.insert(slot, entry).is_none(),
                "duplicate H90 destination"
            );
        }
        ensure!(entries.len() == 99, "incomplete H90 installation inventory");
        let slot = u8::try_from(working.slot)?;
        let selected = entries.get(&slot).context("missing active entry")?;
        let active = if selected.catalog_only {
            None
        } else {
            Some(h90::parse_native(&selected.raw)?)
        };
        let mut trial_rounded_mix = false;
        let (working_controls, working_performance) = match (
            &active,
            comparison::from_inputs(active.as_ref(), Some(&report)),
        ) {
            (
                Some(active),
                Some(comparison::Comparison::Controls {
                    matched,
                    differences,
                    unresolved,
                    performance,
                }),
            ) => {
                let complete = matched > 0
                    && unresolved.is_empty()
                    && active.preset_ids == working.preset_ids
                    && active.preset_labels == working.preset_labels;
                trial_rounded_mix = complete
                    && matched == 9
                    && working.edit_marker.is_none()
                    && h90::models::BOOK.series_trial(entries[&slot].codes)
                        == Some(["Rotary", "Thru"])
                    && observed_rotary_mix(&differences, &working.controls);
                (
                    (complete && differences.is_empty()).then_some(matched),
                    Some(performance),
                )
            }
            _ => (None, None),
        };
        let library_working = profile.as_ref().and_then(|p| {
            let refs = &selected.ids.references;
            let names = [p.effect_name(&refs[0])?, p.effect_name(&refs[1])?];
            let saved = h90::factory::program(&selected.raw).ok()?;
            comparison::performance::library(&saved, working, names).ok()
        });
        let playlist = Self {
            profile: None,
            list,
            name: b.name(table)?,
            entries,
            catalog,
            working: Some(slot),
            working_controls,
            library_working,
            trial_rounded_mix,
            working_performance,
            working_sha256: digest(last),
            edit_marker: working.edit_marker,
            manifest: Some(manifest),
        };
        match profile {
            None => Ok(playlist),
            Some(p) => playlist.with_profile(p),
        }
    }

    pub(super) fn simulated() -> Result<Self> {
        let catalog = Catalog::simulated();
        let mut ids = catalog.bind([0, 0], |k| Ok(synthetic(&format!("init/{k}"))))?;
        ids.sides = [EMPTY.to_string(), EMPTY.to_string()];
        let blank = Entry::decode(builder::empty(&ids)?.into())?;
        ensure!(
            blank.blank,
            "simulated H90 placeholder has unexpected layout"
        );
        Ok(Self {
            profile: None,
            list: synthetic("playlist"),
            name: "Rehearsal".into(),
            entries: (1..=99).map(|i| (i, blank.clone())).collect(),
            catalog,
            working: None,
            working_sha256: String::new(),
            working_controls: None,
            library_working: None,
            trial_rounded_mix: false,
            working_performance: None,
            edit_marker: None,
            manifest: None,
        })
    }

    /// Check observed post-PC events only against a separate, validated target
    /// snapshot. No event can substitute for a fresh playlist/working read.
    pub fn check_recall_events(&self, slot: u8, snapshot: &[u8], events: &[u8]) -> Result<Value> {
        // Notifications are corroboration only. They can be compared
        // after a trial PC without enabling another ordinary operation.
        self.check_selection_for(&self.fingerprint()?, self, Some(slot), self.active_trial())?;
        self.compare_recall_events(slot, snapshot, events)
    }

    /// Validate notifications for a clean library recall. No ordinary
    /// working capabilities are inferred from the independent observation.
    pub fn check_library_events(&self, slot: u8, snapshot: &[u8], events: &[u8]) -> Result<Value> {
        self.library_observation(self, slot)?;
        self.compare_recall_events(slot, snapshot, events)
    }

    fn compare_recall_events(&self, slot: u8, snapshot: &[u8], events: &[u8]) -> Result<Value> {
        ensure!(
            self.working == Some(slot),
            "wrong H90 program in independent snapshot"
        );
        let start = snapshot
            .iter()
            .position(|b| *b == 0xf7)
            .context("missing H90 list")?
            + 1;
        let reply = &snapshot[start..];
        ensure!(
            digest(reply) == self.working_sha256,
            "working reply differs from target archive"
        );
        if self.library_working.is_some()
            && self.entries[&slot].catalog_only
            && self
                .device_profile()?
                .effect_name(&self.entries[&slot].ids.references[0])
                == Some("Looper")
        {
            return h90::sysex::recall::compare_empty_looper(events, reply, slot);
        }
        h90::sysex::recall::compare(events, reply, slot)
    }

    pub(super) fn active_trial(&self) -> Option<u8> {
        let slot = self.working?;
        if self.entries.get(&slot)?.catalog_only {
            return None;
        }
        h90::models::BOOK.series_trial(self.entries.get(&slot)?.codes)?;
        Some(slot)
    }

    pub(super) fn checked_working(&self) -> Option<usize> {
        self.checked_working_for(None)
    }

    // A matched trial readback can only verify the specific trial slot
    // on one side of a separately reviewed recall. Never a normal start.
    pub(super) fn checked_working_for(&self, trial_slot: Option<u8>) -> Option<usize> {
        if self.active_trial() != trial_slot {
            return None;
        }
        self.working_controls
            .or_else(|| {
                (self.trial_rounded_mix && trial_slot.is_some() && self.edit_marker.is_none())
                    .then_some(10)
            })
            .filter(|_| {
                self.working_performance
                    .as_ref()
                    .is_some_and(|p| p.supported_fields_match)
            })
    }

    pub(super) fn reserved(&self) -> BTreeSet<String> {
        let mut values = BTreeSet::from([self.list.clone(), EMPTY.to_owned()]);
        if let Some(profile) = &self.profile {
            profile.reserve(&mut values);
        }
        for item in self.entries.values() {
            item.ids.reserve(&mut values);
        }
        values
    }

    pub(super) fn aliases(&self, slot: u8) -> Vec<u8> {
        let id = &self.entries[&slot].ids.program;
        self.entries
            .iter()
            .filter_map(|(&s, item)| (&item.ids.program == id).then_some(s))
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn with_test_edit_marker(mut self) -> Self {
        self.edit_marker = Some(1);
        self
    }

    pub(crate) fn fingerprint(&self) -> Result<String> {
        let state = self
            .entries
            .iter()
            .map(|(i, e)| (*i, digest(&e.raw)))
            .collect::<BTreeMap<_, _>>();
        let base = digest(&serde_json::to_vec(&(
            &self.list,
            &self.name,
            state,
            self.working,
            &self.working_sha256,
            &self.manifest,
        ))?);
        if let Some(device) = &self.profile {
            Ok(digest(&serde_json::to_vec(&(base, &device.fingerprint))?))
        } else {
            Ok(base)
        }
    }

    /// Exclude all collection references, even unused declarations. Preserve
    /// separate INIT groups so the operator can review each file independently.
    pub(crate) fn survey_slots(
        &self,
        programs: &BTreeMap<u8, Definition>,
    ) -> Result<(Value, bool)> {
        let reserved: BTreeSet<_> = programs.keys().copied().collect();
        ensure!(
            self.profile.is_some() && self.manifest.is_some(),
            "survey requires an H90 target archive"
        );
        let known = self.require_known_start().is_ok();
        // Keep the v1 display field for older readers. It is not a prerequisite
        // for every source. Use exactly the same resolver as the stage planner.
        let book = &crate::h90::models::BOOK;
        let room = book.named("Room").is_some_and(|m| {
            self.catalog
                .bind([m.code, book.thru.code], |_| Ok(String::new()))
                .is_ok()
        });
        let required = programs
            .iter()
            .map(|(slot, definition)| Ok((*slot, self.catalog.requirements(definition)?)))
            .collect::<Result<BTreeMap<_, _>>>()?;
        let references = required.values().all(|item| item["available"] == true);
        let mut by_digest = BTreeMap::<String, Vec<u8>>::new();
        let mut claimed = vec![];
        let mut other = vec![];
        let mut unresolved = vec![];
        for (&slot, entry) in &self.entries {
            if !entry.blank {
                other.push(slot);
            } else if reserved.contains(&slot) {
                claimed.push(slot);
            } else if !known
                || !references
                || self
                    .working
                    .is_some_and(|s| self.aliases(slot).contains(&s))
            {
                unresolved.push(slot);
            } else {
                by_digest.entry(digest(&entry.raw)).or_default().push(slot);
            }
        }
        let available = by_digest.values().map(Vec::len).sum::<usize>() >= 2;
        Ok((
            json!({"inventory":self.inventory()?,"known_unique_working_selection":known,
            "source_effect_references":required,"source_references_available":references,
            "room_references_available":room,"non_init_positions":other,"declared_positions":reserved,
            "reserved_init_positions":claimed,"excluded_init_positions":unresolved,
            "has_same_template_pair":by_digest.values().any(|group|group.len()>=2),
            "unclaimed_init_by_sha256":by_digest,"external_references_checked":false}),
            available,
        ))
    }

    /// The INIT digest is deliberately private evidence for later review.
    /// Identify the INIT bytes to bind into a separate operator review.
    /// The full plan still checks aliases, active state, profile and policy.
    pub fn init_digest(&self, slot: u8) -> Result<String> {
        let entry = self
            .entries
            .get(&slot)
            .filter(|e| e.blank)
            .context("H90 destination must be a verified INIT slot")?;
        Ok(digest(&entry.raw))
    }

    pub fn inventory(&self) -> Result<Value> {
        let mut placeholders = BTreeMap::<String, Vec<u8>>::new();
        for (slot, e) in &self.entries {
            if e.blank {
                placeholders.entry(digest(&e.raw)).or_default().push(*slot);
            }
        }
        let mut result = json!({
            "format":"rigzen.h90-inventory","version":1,"offline_only":true,"hardware_ready":false,
            "playlist_sha256":self.fingerprint()?,"saved_count":self.entries.len(),
            "init_candidates_by_sha256":placeholders,"reference_dependencies":self.catalog.summary(),
            "working_slot":self.working,"edit_marker":self.edit_marker,"clean_working_state_proven":false,
            "matched_working_controls":self.working_controls,"working_performance":self.working_performance
        });
        if let Some(profile) = &self.profile {
            result["target"] = profile.overview();
            result["reference_source"] = "device_catalog_cross_checked_with_playlist".into();
        }
        Ok(result)
    }
}

#[cfg(test)]
mod trial_accuracy {
    use super::*;
    #[test]
    fn limited_rotary_recall_equivalence_never_hides_other_differences() {
        let sample = |working: f32| comparison::Difference {
            side: 'A',
            key: "mmis",
            unit: "%",
            saved: 20.,
            working,
        };
        let adjacent = 20.0f32.next_up();
        let mut c = h90::sysex::Control {
            address: [0, 6, 0],
            object: "tjknobs-knob10".into(),
            value: json!(adjacent),
            label: Some("Mix".into()),
            key: Some("mmis".into()),
            display: Some("20".into()),
            has_mapping: false,
            midi_cc: None,
        };
        let test = |d: &[comparison::Difference], c: &h90::sysex::Control| {
            observed_rotary_mix(d, std::slice::from_ref(c))
        };
        assert!(test(&[sample(adjacent)], &c));
        assert!(!test(&[sample(adjacent), sample(adjacent)], &c));
        assert!(!test(&[sample(adjacent.next_up())], &c));
        assert!(!test(&[sample(20.0f32.next_down())], &c));
        let mut wrong = sample(adjacent);
        wrong.saved = 19.999;
        assert!(!test(&[wrong], &c));
        c.address[0] = 1;
        assert!(!test(&[sample(adjacent)], &c));
    }
}
