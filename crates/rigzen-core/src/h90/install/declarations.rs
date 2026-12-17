//! Read declarations on demand. These are observations from one mode of one
//! active effect. Never treat a widget, key or declared range as a transport.
use super::*;
use crate::h90::Buffer;
use crate::h90::{models::BOOK, tone};

impl Buffer<'_> {
    fn declarations(&self, row: usize) -> Result<Value> {
        let mut result = serde_json::Map::new();
        for p in self.tables(row, 3, 128)? {
            let key = match self.uint(p, 0)? as i32 {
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
        Ok(Value::Object(result))
    }
}

impl WorkingObservation {
    pub fn models(&self, query: Option<&str>) -> Result<Value> {
        let mut data = tone::discover(query);
        let profile = self
            .inventory
            .profile
            .as_ref()
            .context("a complete H90 target is required")?;
        let inventory = self.inventory.discover(query)?;
        data["directory"] = inventory["effects"].clone();
        let b = Buffer(&self.working_data);
        let program = b.required(b.payload(sysex::WORKING)?, 0)?;
        let meta = b.required(program, 0)?;
        let tables = b.tables(program, 1, 1024)?;
        ensure!(
            tables.len() == self.working.controls.len(),
            "inconsistent working controls"
        );
        let entry = &self.inventory.entries[&self.slot];
        let saved = parse_native(&entry.raw)?;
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
            let mut controls = Vec::new();
            for (table, row) in tables.iter().zip(&self.working.controls) {
                if row.address[..2] != [i as u32, 6] {
                    continue;
                }
                let index = row.address[2] as usize;
                let declaration = b.declarations(*table);
                let field = model.and_then(|m| m.controls.get(index)).filter(|f| {
                    comparison::checked_control(&saved, &self.working, side, index, f).is_ok()
                });
                let state = match (&declaration, field) {
                    (Err(_), _) => "unresolved",
                    (Ok(d), Some(f)) if d["min"] == f.min && d["max"] == f.max => "registered",
                    (Ok(_), _) => "observed_only",
                };
                controls.push(
                    json!({"index":index,"tag":row.key,"label":row.label,"display":row.display,
                    "value":row.value,"assignment_present":row.has_mapping,"status":state,
                    "registered_name":field.map(|f|f.name),"declaration":declaration.ok()}),
                );
            }
            active.insert(
                side,
                json!({"algorithm":name,"matches_saved_side":same,"controls":controls}),
            );
        }
        data["current"] = json!({"source":"working_reply","slot":self.slot,
            "sides":active,"freshness_proven":false,"untrusted_device_text":true});
        Ok(data)
    }
}

#[test]
fn declarations_are_separate_from_registration_and_never_expose_device_references() -> Result<()> {
    let obs = super::tests::mix_sample(None, None)?;
    let catalog = obs.models(Some("room"))?;
    let current = &catalog["current"]["sides"]["A"];
    assert_eq!(current["algorithm"], "Room");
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
    assert_eq!(mix["value"], 14.);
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
