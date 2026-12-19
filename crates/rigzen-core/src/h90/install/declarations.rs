//! Read declarations on demand. These are observations from one mode of one
//! active effect. Never treat a widget, key or declared range as a transport.
use super::*;
use crate::h90::Buffer;
use crate::h90::{models::BOOK, tone};

#[path = "declarations/metadata.rs"]
mod metadata;

impl Buffer<'_> {
    fn working_tables(&self, program: usize) -> Result<BTreeMap<[u32; 3], usize>> {
        // Join declarations by native address even when controls are
        // reordered for presentation.
        let mut tables = BTreeMap::new();
        for t in self.tables(program, 1, 1024)? {
            let address = [
                self.byte(t, 0)?.into(),
                self.byte(t, 1)?.into(),
                self.uint(t, 2)?,
            ];
            ensure!(
                tables.insert(address, t).is_none(),
                "ambiguous H90 parameter address"
            );
        }
        Ok(tables)
    }

    fn declarations(&self, row: usize) -> Result<(Value, Option<f32>)> {
        let mut result = serde_json::Map::new();
        let mut position = None;
        for p in self.tables(row, 3, 128)? {
            let key = match self.uint(p, 0)? as i32 {
                // Position is a separate observation, never computed from
                // the numeric value or parsed from the formatted display.
                1 => {
                    let n = f32::from_bits(self.uint(self.required(p, 2)?, 0)?);
                    ensure!(
                        self.byte(p, 1)? == 1
                            && (0.0..=1.).contains(&n)
                            && position.replace(n).is_none(),
                        "invalid or repeated H90 knob position"
                    );
                    continue;
                }
                -65535 => "min",
                -65534 => "max",
                -65533 => "resolution",
                -65532 => "default",
                -65529 => "choice_labels",
                -65527 => "steps",
                -65520 => "widget",
                -65519 => "enabled",
                -65516 => "choice_values",
                _ => continue,
            };
            let cell = self.required(p, 2)?;
            let value = match self.byte(p, 1)? {
                1 => {
                    let n = f32::from_bits(self.uint(cell, 0)?);
                    ensure!(n.is_finite(), "invalid H90 declaration");
                    json!(n)
                }
                2 => {
                    let s = self.text(cell, 0)?;
                    ensure!(s.len() <= 2048, "oversized H90 declaration");
                    json!(s.trim())
                }
                3 => json!(self.uint(cell, 0)? as i32),
                _ => anyhow::bail!("unknown H90 declaration type"),
            };
            ensure!(
                result.insert(key.to_owned(), value).is_none(),
                "duplicate H90 declaration"
            );
        }
        if let (Some(min), Some(max)) = (result.get("min"), result.get("max")) {
            ensure!(
                min.as_f64().zip(max.as_f64()).is_some_and(|(l, r)| l <= r),
                "invalid H90 bounds"
            );
        }
        Ok((Value::Object(result), position))
    }
}

impl WorkingObservation {
    pub fn profile(&self) -> Result<&crate::h90::install::DeviceProfile> {
        self.inventory
            .profile
            .as_ref()
            .context("a complete H90 target is required")
    }

    pub(in crate::h90) fn draft_algorithms(&self) -> Result<std::collections::BTreeSet<&str>> {
        Ok(self.profile()?.algorithm_names())
    }

    pub fn models(&self, query: Option<&str>) -> Result<Value> {
        let mut data = tone::discover(query);
        let profile = self
            .inventory
            .profile
            .as_ref()
            .context("a complete H90 target is required")?;
        let inventory = self.inventory.discover(query)?;
        let mut directory = inventory["effects"].clone();
        let names = profile.algorithm_names();
        let display = data["draft"]["display"]["algorithms"]
            .as_object_mut()
            .context("missing H90 draft display profiles")?;
        display.retain(|name, _| names.contains(name.as_str()));
        let draft_profiles = display.len();
        let mut settings_only = 0usize;
        for (name, entry) in directory.as_object_mut().context("missing H90 directory")? {
            let scope = if name == BOOK.thru.name {
                "thru"
            } else if BOOK.named(name).is_some() {
                "native"
            } else if display.contains_key(name) {
                "display_only"
            } else {
                settings_only += 1;
                "settings_only"
            };
            entry["draft_controls"] = scope.into();
        }
        data["directory"] = directory;
        data["saved_programs"] = inventory["saved_programs"].clone();
        data["coverage"] = json!({
            "effect_entries":inventory["effect_entries"],
            "algorithms":profile.algorithm_count(),
            "registered_algorithms":inventory["registered_algorithms"],
            "matching_display_profiles":draft_profiles,
            "matching_settings_only":settings_only,
            "catalog_only":inventory["catalog_only"],
            "saved_positions_checked":inventory["saved_positions_checked"],
            "unmatched_saved_sides":inventory["unmatched_saved_sides"],
            "control_values_inferred":false,"device_write_allowed":false
        });
        let b = Buffer(&self.working_data);
        let program = b.required(b.payload(sysex::WORKING)?, 0)?;
        let meta = b.required(program, 0)?;
        let tables = b.working_tables(program)?;
        ensure!(
            tables.len() == self.working.controls.len(),
            "inconsistent working controls"
        );
        let entry = &self.inventory.entries[&self.slot];
        let saved = parse_native(&entry.raw)?;
        let ready = self.checked_differences(&saved).is_ok()
            && crate::h90::source::Definition::read(&entry.raw).is_ok();
        let mut active = BTreeMap::new();
        for (i, side) in ['A', 'B'].into_iter().enumerate() {
            let preset = b.required(meta, 3 + i)?;
            let reference = b.text(preset, 3)?;
            let name = profile.effect_name(&reference);
            if query.is_some_and(|q| !name.is_some_and(|s| q.eq_ignore_ascii_case(s))) {
                continue;
            }
            let same = reference == entry.ids.references[i]
                && saved.id.as_ref() == Some(&self.working.id)
                && saved.preset_ids.get(&side) == self.working.preset_ids.get(&side)
                && b.uint(preset, 2)? == entry.codes[i];
            let model = BOOK
                .code(entry.codes[i])
                .filter(|m| same && name == Some(m.name));
            let bank = i as u32;
            let mode = self.tempo_mode(bank);
            let mut controls = Vec::new();
            for row in &self.working.controls {
                if row.address[..2] != [bank, 6] {
                    continue;
                }
                let table = tables
                    .get(&row.address)
                    .context("missing H90 parameter address")?;
                let index = row.address[2] as usize;
                let declaration = b.declarations(*table);
                let field = model.and_then(|m| m.controls.get(index)).and_then(|f| {
                    let (target, _, _) =
                        comparison::checked_control(&saved, &self.working, side, index, f).ok()?;
                    (target.address == row.address).then_some(f)
                });
                let registered = field.filter(|f| {
                    declaration
                        .as_ref()
                        .is_ok_and(|(d, _)| d["min"] == f.min && d["max"] == f.max)
                });
                let state = match (&declaration, registered) {
                    (Err(_), _) => "unresolved",
                    (Ok(_), Some(_)) => "registered",
                    (Ok(_), None) => "observed_only",
                };
                let (domain, position) = declaration.unwrap_or_default();
                let text = self.direct_text(
                    side,
                    model,
                    row,
                    registered.is_some(),
                    ready.then_some(&saved),
                );
                controls.push(
                    json!({"index":index,"address":row.address,"value_property":sysex::WORKING_VALUE,
                    "tag":row.key,"label":row.label,"display":row.display,"normalized_knob":position,
                    "value":row.value,"assignment_present":row.has_mapping,"status":state,
                    "registered_name":field.map(|f|f.name),"unit":registered.map(|f|f.unit),
                    "declaration":domain,"direct_text":text}),
                );
            }
            active.insert(
                side,
                json!({"algorithm":name,"version":model.map(|m|m.version),
                    "tempo_mode":{"address":[bank,4,4],"code":mode},
                    "matches_saved_side":same,"controls":controls}),
            );
        }
        data["current"] = json!({"source":"working_reply","slot":self.slot,
            "sides":active,"freshness_proven":false,"device_write_allowed":false,
            "edit_marker_present":self.inventory.edit_marker.is_some(),
            "supported_settings_match_saved":self.inventory.checked_working().is_some(),
            "untrusted_device_text":true});
        Ok(data)
    }
}

#[test]
fn declarations_are_separate_from_registration_and_never_expose_device_references() -> Result<()> {
    let obs = super::tests::mix_sample(None, None)?;
    let catalog = obs.models(Some("room"))?;
    let current = &catalog["current"]["sides"]["A"];
    assert_eq!(current["algorithm"], "Room");
    assert_eq!(current["version"], "3");
    assert_eq!(current["tempo_mode"], json!({"address":[0,4,4],"code":0}));
    assert_eq!(catalog["current"]["device_write_allowed"], false);
    assert_eq!(catalog["current"]["edit_marker_present"], false);
    assert_eq!(catalog["current"]["supported_settings_match_saved"], true);
    assert_eq!(catalog["coverage"]["algorithms"], 3);
    assert_eq!(catalog["directory"]["Room"]["draft_controls"], "native");
    let synthetic = obs.models(None)?;
    assert_eq!(synthetic["draft"]["display"]["algorithms"], json!({}));
    assert_eq!(synthetic["coverage"]["matching_display_profiles"], 0);
    assert_eq!(synthetic["coverage"]["matching_settings_only"], 0);
    let unavailable = br#"{"format":"rigzen.h90.draft","version":1,"name":"Delay","a":{"algorithm":"UltraTap","controls":{"Taps":8}}}"#;
    assert!(tone::draft(unavailable, None, None, false).is_ok());
    assert!(tone::draft(unavailable, Some(&obs), None, false).is_err());
    assert_eq!(catalog["saved_programs"]["rebuilt"], 1);
    let assignment = &catalog["algorithms"]["Room"]["controls"]["Decay"]["assignment"];
    assert_eq!(assignment["kind"], "hot_switch");
    assert_eq!(assignment["allowed_hot_switch"], json!([2]));
    assert_eq!(assignment["working_write"], false);
    assert_eq!(current["matches_saved_side"], true);
    let mix = current["controls"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["tag"] == "mmix")
        .unwrap();
    assert_eq!(mix["declaration"]["min"], 0.);
    assert_eq!(mix["declaration"]["max"], 100.);
    assert_eq!(mix["declaration"]["default"], 32.);
    assert_eq!(mix["status"], "registered");
    assert_eq!(mix["address"], json!([0, 6, 0]));
    assert_eq!(mix["value_property"], 0);
    assert_eq!(mix["value"], 14.);
    assert_eq!(mix["unit"], "%");
    assert_eq!(mix["display"], "14");
    assert_eq!(mix["normalized_knob"], 14. / 128.);
    assert_eq!(mix["direct_text"]["eligible_for_preview"], true);
    assert_eq!(mix["direct_text"]["format"], "whole_percent");
    assert_eq!(mix["direct_text"]["verified_percent"], json!([14, 15]));
    assert_eq!(
        catalog["algorithms"]["Room"]["controls"]["Mix"]["default"],
        32.42
    );
    assert!(catalog["algorithms"]["Room"]["controls"]["Decay"]["working_entry"].is_null());
    let output = catalog.to_string();
    for reference in &obs.inventory.entries[&obs.slot].ids.references {
        assert!(!output.contains(reference));
    }
    assert!(!output.contains(&obs.working.id));
    Ok(())
}
