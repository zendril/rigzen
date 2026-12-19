//! Compare the saved program with the independent working reply. Tables in
//! a snapshot are evidence only. They are never used to build a program.
use crate::h90::{
    Buffer, Program, assignments,
    builder::Ids,
    sysex::{Control, Working},
};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(in crate::h90) struct Tables {
    layout: bool,
    routing: Option<&'static str>,
    references: Option<(Ids, [u32; 2])>,
    targets: [Option<Value>; 2],
    pub(in crate::h90) mappings: BTreeMap<[u32; 3], [u8; 36]>,
    // Multiple sources on one knob are kept apart from single-record
    // working edits, even when the first source looks familiar.
    pub(in crate::h90) multiple_mappings: BTreeMap<[u32; 3], Vec<[u8; 36]>>,
    // Named object controls can put a subdivision in property 2, followed
    // by display text in property 3. Keep their auxiliary values read-only.
    pub(in crate::h90) object_modes: BTreeMap<[u32; 3], BTreeMap<u32, u32>>,
}

impl Tables {
    pub(in crate::h90) fn read(b: &Buffer<'_>, program: usize, meta: usize) -> Self {
        Self {
            layout: b
                .has_shape(program, &[12, 20, 4, 8, 12, 16])
                .unwrap_or(false)
                || b.has_shape(program, &[14, 24, 8, 12, 16, 20, 7])
                    .unwrap_or(false),
            routing: b.routing_metadata(meta).ok(),
            references: Ids::metadata(b, meta).ok(),
            targets: [1, 2].map(|i| b.target_objects(program, i, true).ok()),
            mappings: BTreeMap::new(),
            multiple_mappings: BTreeMap::new(),
            object_modes: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Default, Serialize)]
pub struct Performance {
    pub supported_fields_match: bool,
    pub routing: Option<&'static str>,
    pub properties_matched: usize,
    pub controller_targets_matched: usize,
    pub assignments: BTreeMap<String, &'static str>,
    pub differences: Vec<String>,
    pub unresolved: Vec<String>,
    pub complete_working_state_verified: bool,
}

// Check object and native address together. Both latency controls have
// the same object name on this firmware, so the index is essential.
pub(in crate::h90) fn object(group: u32, index: u32) -> Option<&'static str> {
    if group == 4 {
        return [
            "alg-in-gain-obj",
            "alg-out-gain-obj",
            "alg-bypass-obj",
            "alg-tails-obj",
            "alg-tempo-mode-obj",
            "alg-hotknob-obj",
            "alg-killdry-obj",
        ]
        .get(index as usize)
        .copied();
    }
    if group != 0 {
        return None;
    }
    let name = [
        "program-mix-obj",
        "program-in-gain-obj",
        "program-out-gain-obj",
        "program-bypass-obj",
        "routing_option-obj",
        "insert_option0-obj",
        "insert_option1-obj",
        "insert-latency0-obj",
        "insert-latency0-obj",
        "insert-send0-obj",
        "insert-send1-obj",
        "insert-return0-obj",
        "insert-return1-obj",
        "insert-polarity0-obj",
        "insert-polarity1-obj",
        "insert-mix0-obj",
        "insert-mix1-obj",
        "program-hotknob-obj",
        "",
        "insert-bypass0-obj",
        "insert-bypass1-obj",
        "insert-tails0-obj",
        "insert-tails1-obj",
        "program-tempo-obj",
        "program-hotswitch1-obj",
        "program-hotswitch2-obj",
        "program-hotswitch3-obj",
        "program-killdry-obj",
        "program-tails-obj",
    ]
    .get(index as usize)
    .copied()?;
    (!name.is_empty()).then_some(name)
}

fn control(work: &Working, address: [u32; 3]) -> Option<&Control> {
    let expected = object(address[1], address[2])?;
    work.controls
        .iter()
        .find(|c| c.address == address && c.object == expected)
}

fn raw(v: &Value, kind: &str) -> Option<u32> {
    match kind {
        "float" if v.is_f64() => Some((v.as_f64()? as f32).to_bits()),
        "integer" => v.as_i64()?.try_into().ok(),
        _ => None,
    }
}

impl Performance {
    fn check<T: PartialEq>(&mut self, path: String, saved: Option<T>, working: Option<T>) -> bool {
        match (saved, working) {
            (Some(a), Some(b)) if a == b => return true,
            (Some(_), Some(_)) => self.differences.push(path),
            _ => self.unresolved.push(path),
        }
        false
    }

    fn general(&mut self, tables: &Value, work: &Working) {
        for (section, bank, group) in [("program", 0, 0), ("A", 0, 4), ("B", 1, 4)] {
            let Some(props) = tables[section]["rows"].as_object() else {
                self.unresolved.push(format!("general.{section}"));
                continue;
            };
            for (index, p) in props {
                let ty = p["type"].as_str().unwrap_or_default();
                let current = index
                    .parse()
                    .ok()
                    .and_then(|i| control(work, [bank, group, i]));
                self.properties_matched += usize::from(self.check(
                    format!("general.{section}.{index}"),
                    raw(&p["value"], ty),
                    current.and_then(|c| raw(&c.value, ty)),
                ));
            }
        }
        for (i, current) in work.tables.targets.iter().enumerate() {
            let key = format!("targets_{}", i + 1);
            let saved = tables[&key]["rows"].as_object();
            for n in 0..6 {
                let id = n.to_string();
                self.controller_targets_matched += usize::from(self.check(
                    format!("{key}.{id}"),
                    saved.and_then(|m| m.get(&id)),
                    current.as_ref().and_then(|m| m.get(&id)),
                ));
            }
        }
    }

    fn mappings(&mut self, program: &Program, saved: &Value, work: &Working) {
        let buffer = Buffer(&program.native);
        let mut claimed = BTreeSet::new();
        for (bank, side) in ['A', 'B'].into_iter().enumerate() {
            if !program.algorithm_data.contains_key(&side) {
                continue;
            }
            let records = buffer.saved_mappings(side).ok();
            for (name, row) in saved.as_object().into_iter().flatten() {
                let Some((letter, key)) = row["target"].as_str().and_then(|s| s.split_once('.'))
                else {
                    continue;
                };
                if letter.as_bytes() != [side as u8] {
                    continue;
                }
                let Some(knob) = row["knob"].as_u64().and_then(|v| u8::try_from(v).ok()) else {
                    self.unresolved.push(name.clone());
                    continue;
                };
                let mut controls = work.controls.iter().filter(|c| {
                    c.address[..2] == [bank as u32, 6] && c.key.as_deref() == Some(key)
                });
                // The knob number is a native target object, independent
                // of its position in the working algorithm's knob array.
                let expected = format!("tjknobs-knob{knob}");
                let c = controls
                    .next()
                    .filter(|c| c.object == expected && controls.next().is_none());
                let original = records.as_ref().and_then(|r| r.get(&knob));
                let result = if let Some(c) = c {
                    let actual = work.tables.mappings.get(&c.address);
                    claimed.insert(c.address);
                    match (row["status"].as_str(), original, actual, c.has_mapping) {
                        (Some("observed"), Some(r), Some(bytes), true) if &r.bytes == bytes => {
                            "matched"
                        }
                        (Some("absent"), None, None, false) => "absent_on_both",
                        (Some("observed"), Some(_), _, _) | (Some("absent"), None, Some(_), _) => {
                            "different"
                        }
                        _ => "unresolved",
                    }
                } else {
                    "unresolved"
                };
                match result {
                    "different" => self.differences.push(name.clone()),
                    "unresolved" => self.unresolved.push(name.clone()),
                    _ => {}
                }
                self.assignments.insert(name.clone(), result);
            }
        }
        for [bank, group, index] in work
            .tables
            .mappings
            .keys()
            .filter(|k| !claimed.contains(*k))
        {
            self.unresolved
                .push(format!("unexpected_mapping.{bank}.{group}.{index}"));
        }
    }
}

// A library selection can establish identity and routing separately from
// individual knobs. Unmapped controls must never grant ordinary edit access.
pub(in crate::h90) fn library(
    program: &Program,
    work: &Working,
    names: [&str; 2],
) -> anyhow::Result<Value> {
    let routing = Buffer(&program.native).route()?;
    anyhow::ensure!(
        work.edit_marker.is_none()
            && work.tables.layout
            && work.tables.references == Some(Ids::read(&program.native)?)
            && program.id.as_ref() == Some(&work.id)
            && program.name == work.name
            && program.preset_ids == work.preset_ids
            && program.preset_labels == work.preset_labels
            && work.tables.routing == Some(routing)
            && control(work, [0, 0, 4]).and_then(|c| c.value.as_i64())
                == Some(i64::from(routing == "parallel")),
        "H90 library working identity, sides or routing disagree"
    );
    let knobs = super::native_controls(program, work, names)?;
    let records = controller_records(program, work)?;
    Ok(
        serde_json::json!({"routing":routing,"knobs":knobs,"performance":compare(program,work),
        "controller_records":records}),
    )
}

// Match the full native source, input range and both endpoints on each
// side and target. Record equality does not give an unknown source a name
// or authorize writing it. Device order can differ for a shared target.
fn controller_records(program: &Program, work: &Working) -> anyhow::Result<Value> {
    use crate::h90::builder::Effect;
    type Index<'a> = BTreeMap<(u32, &'a str), Vec<[u8; 36]>>;
    let effects = [Effect::read(program, 0)?, Effect::read(program, 1)?];
    let mut saved = Index::new();
    let mut working = Index::new();
    for (bank, effect) in effects.iter().enumerate() {
        for record in &effect.assignments {
            let mut packed = [0; 36];
            packed[..4].copy_from_slice(&record.kind.to_le_bytes());
            packed[4..].copy_from_slice(&record.data);
            saved
                .entry((bank as u32, &record.target))
                .or_default()
                .push(packed);
        }
    }
    let mut unresolved = 0;
    let mut seen = BTreeSet::new();
    for c in &work.controls {
        let [bank, group, _] = c.address;
        let key = (bank, c.object.as_str());
        if !c.has_mapping && !saved.contains_key(&key) {
            continue;
        }
        let effect_property = group == 4 && object(group, c.address[2]) == Some(c.object.as_str());
        if bank > 1 || !(group == 6 || effect_property) || !seen.insert(key) {
            unresolved += 1;
            continue;
        }
        match (
            work.tables.mappings.get(&c.address),
            work.tables.multiple_mappings.get(&c.address),
        ) {
            (Some(bytes), None) if c.has_mapping => {
                working.insert(key, vec![*bytes]);
            }
            (None, Some(records)) if c.has_mapping => {
                working.insert(key, records.clone());
            }
            (None, None) if !c.has_mapping => {}
            _ => unresolved += 1,
        }
    }
    let expected = saved.values().map(Vec::len).sum::<usize>();
    let observed = working.values().map(Vec::len).sum::<usize>();
    let mut matched = 0;
    for (key, mut original) in saved {
        if let Some(mut now) = working.remove(&key) {
            original.sort_unstable();
            now.sort_unstable();
            if original == now {
                matched += original.len();
            }
        }
    }
    Ok(
        serde_json::json!({"saved":expected,"working":observed,"matched":matched,
        "unresolved":unresolved,"all_match":matched==expected && matched==observed && unresolved==0,
        "assignment_semantics_verified":false}),
    )
}

pub(super) fn compare(program: &Program, work: &Working) -> Performance {
    let saved = if let Some(codes) = super::trial_codes(program) {
        assignments::performance_with(program, |side| {
            crate::h90::models::BOOK.code(codes[usize::from(side == 'B')])
        })
    } else {
        assignments::performance(program)
    };
    let mut result = Performance {
        routing: work.tables.routing,
        ..Default::default()
    };
    if !work.tables.layout {
        result.unresolved.push("working_layout".into());
    }
    if !work.tables.multiple_mappings.is_empty() {
        result
            .unresolved
            .push("multiple_controller_mappings".into());
    }
    for key in saved["unresolved"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        result.unresolved.push(format!("saved.{key}"));
    }
    result.check(
        "effect_references".into(),
        Ids::read(&program.native).ok().as_ref(),
        work.tables.references.as_ref(),
    );
    result.check(
        "side_labels".into(),
        Some(&program.preset_labels),
        Some(&work.preset_labels),
    );
    result.check(
        "routing".into(),
        saved["routing"]["value"].as_str(),
        work.tables.routing,
    );
    let route = work.tables.routing.map(|s| i64::from(s == "parallel"));
    // Both accepted saved metadata layouts omit the insert selectors.
    // Require the observed zero options. Other encodings need evidence.
    for (i, expected, key) in [
        (4, route, "routing_control"),
        (5, Some(0), "insert_option_0"),
        (6, Some(0), "insert_option_1"),
    ] {
        result.check(
            key.into(),
            expected,
            control(work, [0, 0, i]).and_then(|c| c.value.as_i64()),
        );
    }
    result.general(&saved["general"], work);
    result.mappings(program, &saved["assignments"], work);
    result.supported_fields_match = result.differences.is_empty()
        && result.unresolved.is_empty()
        && result.properties_matched == 39
        && result.controller_targets_matched == 12
        && !result.assignments.is_empty();
    result
}
