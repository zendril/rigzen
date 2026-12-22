//! Compare a working reply with a specific saved program. No inference from
//! rounded display strings, edit markers, playlist positions or labels alone.
use super::{Program, edit, effects, sysex::Working};
use serde::Serialize;
pub(super) mod native_controls;
pub(in crate::h90) mod performance;
pub(in crate::h90) use native_controls::{
    legacy_field, legacy_knobs, live_variant, menu, native_controls, object_menus,
};
pub use performance::Performance;
pub(super) use performance::Tables;
#[cfg(test)]
pub(super) use performance::object;

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Comparison {
    Unavailable {
        reason: &'static str,
    },
    Controls {
        matched: usize,
        differences: Vec<Difference>,
        unresolved: Vec<Gap>,
        performance: Box<Performance>,
    },
}

#[derive(Serialize)]
pub struct Difference {
    pub side: char,
    pub key: &'static str,
    pub unit: &'static str,
    pub saved: f32,
    pub working: f32,
}

#[derive(Serialize)]
pub struct Gap {
    pub side: char,
    pub key: &'static str,
    pub reason: &'static str,
}

// The field arrays are in observed native index order. Require BOTH index and
// key, even for keys used in more than one algorithm. Other control groups
// contain unrelated parameters and assignments.
fn value_pair(
    program: &Program,
    work: &Working,
    side: char,
    index: usize,
    field: &edit::Field,
) -> Result<(f32, f32), &'static str> {
    let (_, saved, working) = checked_control(program, work, side, index, field)?;
    Ok((saved, working))
}

pub(super) fn checked_control<'a>(
    program: &Program,
    work: &'a Working,
    side: char,
    index: usize,
    field: &edit::Field,
) -> Result<(&'a super::sysex::Control, f32, f32), &'static str> {
    if program
        .preset_ids
        .get(&side)
        .is_none_or(|id| Some(id) != work.preset_ids.get(&side))
    {
        return Err("preset_identity_unverified");
    }
    if program.preset_labels.get(&side) != work.preset_labels.get(&side) {
        return Err("preset_label_mismatch");
    }
    // Spring switches carry a readable key, and their saved field name
    // is the leading token of the working object. Check both identities.
    let (key, switch_label) = field
        .working_switch
        .map_or((field.key, None), |[k, l]| (k, Some(l)));
    let bank = u32::from(side == 'B');
    let mut hits = work
        .controls
        .iter()
        .filter(|c| c.address[..2] == [bank, 6] && c.key.as_deref() == Some(key));
    let c = hits.next().ok_or("missing_key")?;
    if hits.next().is_some() {
        return Err("ambiguous_key");
    }
    if c.address[2] as usize != index {
        return Err("wrong_index");
    }
    let saved = program.algorithm_data[&side]
        .get(field.key)
        .and_then(|v| v.as_f64())
        .filter(|v| effects::valid(field, *v))
        .ok_or("invalid_saved_value")?;
    let working = if let Some(label) = switch_label {
        let token = c
            .object
            .split(|ch: char| !ch.is_ascii_alphanumeric())
            .next();
        if token != Some(field.key) || c.label.as_deref() != Some(label) {
            return Err("switch_identity_mismatch");
        }
        match c.value.as_i64() {
            Some(n @ 0..=1) => n as f64,
            _ => return Err("invalid_working_value"),
        }
    } else {
        c.value
            .as_f64()
            .filter(|v| c.value.is_f64() && effects::valid(field, *v))
            .ok_or("invalid_working_value")?
    };
    Ok((c, saved as f32, working as f32))
}

pub(crate) fn from_inputs(
    program: Option<&Program>,
    report: Option<&super::sysex::Report>,
) -> Option<Comparison> {
    Some(compare(program?, report?.working.as_ref()?))
}

// The preflight and the eventual working comparison must support the
// same layout. An empty or unfamiliar effect cannot prove a recall.
type SideFields = (char, &'static [edit::Field]);

// Read-only extension for verified trial layouts. The saved reader for
// recipes and the working editor keep the ordinary layout allowlist.
fn trial_codes(program: &Program) -> Option<[u32; 2]> {
    let book = &super::models::BOOK;
    let codes = book.program_codes(program)?;
    book.series_trial(codes)?;
    let source = super::source::Definition::reference(&program.native, codes).ok()?;
    (source.routing == "series").then_some(codes)
}

pub(super) fn recall_fields(program: &Program) -> Option<Vec<SideFields>> {
    let book = &super::models::BOOK;
    let Some(shape) = book.program(program) else {
        return Some(
            ['A', 'B']
                .into_iter()
                .zip(trial_codes(program)?)
                .filter_map(|(side, code)| Some((side, book.code(code)?.controls.as_slice())))
                .collect(),
        );
    };
    if !edit::is_room(program) {
        shape.fields(program).ok()?;
    }
    Some(
        shape
            .sides()
            .map(|(side, m)| (side, m.controls.as_slice()))
            .collect(),
    )
}

fn compare(program: &Program, work: &Working) -> Comparison {
    if !work.tables.object_modes.is_empty() {
        return Comparison::Unavailable {
            reason: "object_control_modes",
        };
    }
    if !work.tables.multiple_mappings.is_empty() {
        return Comparison::Unavailable {
            reason: "multiple_controller_mappings",
        };
    }
    let Some(id) = program.id.as_ref() else {
        return Comparison::Unavailable {
            reason: "missing_program_identity",
        };
    };
    if id != &work.id || program.name != work.name {
        return Comparison::Unavailable {
            reason: "different_program",
        };
    }
    let Some(sides) = recall_fields(program) else {
        return Comparison::Unavailable {
            reason: "unsupported_layout",
        };
    };

    let mut matched = 0;
    let mut differences = Vec::new();
    let mut unresolved = Vec::new();
    for (side, fields) in sides {
        for (index, field) in fields.iter().enumerate() {
            let key = field.key;
            match value_pair(program, work, side, index, field) {
                Ok((saved, working)) if saved == working => matched += 1,
                Ok((saved, working)) => differences.push(Difference {
                    side,
                    key,
                    unit: field.unit,
                    saved,
                    working,
                }),
                Err(reason) => unresolved.push(Gap { side, key, reason }),
            }
        }
    }
    Comparison::Controls {
        matched,
        differences,
        unresolved,
        performance: Box::new(performance::compare(program, work)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::h90::sysex::Control;
    use serde_json::json;
    use std::collections::BTreeMap;

    fn working() -> Working {
        Working {
            slot: 1,
            name: "Test".into(),
            id: "program".into(),
            edit_marker: None,
            tables: Tables::default(),
            preset_ids: BTreeMap::from([('A', "first".into()), ('B', "second".into())]),
            preset_labels: BTreeMap::from([('A', "Rotary".into()), ('B', "Spring".into())]),
            controls: vec![],
        }
    }

    fn synthetic(work: &Working) -> Program {
        let rotary = json!({
            "algorithm_name":"Rotary","product_id":"com.eventide.h9.rotary","version":"3",
            "mmis":40, "type":0,"rhmx":50,"rspd":1,"hspd":10,"tone":60,
            "dmod":11,"smod":3,"mrat":0.125,"msrc":0
        });
        let spring = json!({
            "algorithm_name":"Spring","product_id":"com.eventide.h9.spring","version":"3",
            "mmix":18.1,"dcay":2,"tnsn":8,"nspr":2,"styp":0,"mod_":12,
            "ldmp":70,"hdmp":10,"reso":6,"trpp":1,"tint":66,"tspd":2
        });
        Program {
            native: vec![],
            name: work.name.clone(),
            id: Some(work.id.clone()),
            preset_labels: work.preset_labels.clone(),
            preset_ids: work.preset_ids.clone(),
            algorithm_data: BTreeMap::from([
                ('A', rotary.as_object().unwrap().clone()),
                ('B', spring.as_object().unwrap().clone()),
            ]),
        }
    }

    fn control(address: [u32; 3], key: &str, value: f32) -> Control {
        Control {
            address,
            key: Some(key.into()),
            value: json!(value),
            label: None,
            object: "test".into(),
            display: Some("rounded".into()),
            has_mapping: false,
            midi_cc: None,
        }
    }

    #[test]
    fn pairing_uses_sides_native_precision_and_verified_encodings() {
        let mut work = working();
        let program = synthetic(&work);
        work.controls = vec![
            control([1, 6, 0], "mmix", 18.1),
            control([0, 6, 0], "mmis", 40f32.next_up()),
            control([1, 6, 4], "styp", 0.),
            control([0, 6, 1], "dcay", 2.),
            control([1, 6, 9], "trpp", 1.),
            control([1, 5, 1], "dcay", 2.),
        ];
        let Comparison::Controls {
            matched,
            differences,
            unresolved,
            ..
        } = compare(&program, &work)
        else {
            panic!()
        };
        assert_eq!(matched, 1);
        assert_eq!(differences.len(), 1);
        let d = &differences[0];
        assert_eq!(
            (d.side, d.key, d.unit, d.saved, d.working),
            ('A', "mmis", "%", 40., 40f32.next_up())
        );
        assert_eq!(unresolved.len(), 20);
        assert!(
            unresolved
                .iter()
                .any(|u| u.side == 'B' && u.key == "dcay" && u.reason == "missing_key")
        );
        assert_eq!(
            unresolved
                .iter()
                .filter(|u| matches!(u.key, "styp" | "trpp") && u.reason == "missing_key")
                .count(),
            2
        );
    }

    fn switch(bank: u32, index: u32, key: &str, label: &str, object: &str, value: i32) -> Control {
        let mut c = control([bank, 6, index], key, 0.);
        c.label = Some(label.into());
        c.object = object.into();
        c.value = json!(value);
        c
    }

    #[test]
    fn spring_switches_require_the_observed_names_types_and_sides() {
        let mut work = working();
        let mut program = synthetic(&work);
        for (bank, side) in [(1, 'B'), (0, 'A')] {
            if bank == 0 {
                let spring = program.algorithm_data.remove(&'B').unwrap();
                program.algorithm_data.insert('A', spring);
                work.preset_labels =
                    BTreeMap::from([('A', "Spring".into()), ('B', "Default".into())]);
                program.preset_labels = work.preset_labels.clone();
            }
            for bit in [0, 1] {
                work.controls = vec![
                    switch(bank, 4, "spring type", "Spring Type", "styp.example", bit),
                    switch(bank, 9, "tremolo", "Tremolo", "trpp.example", bit),
                ];
                let Comparison::Controls {
                    matched,
                    differences,
                    ..
                } = compare(&program, &work)
                else {
                    panic!()
                };
                assert_eq!(matched, 1);
                assert_eq!(differences.len(), 1);
                let d = &differences[0];
                assert_eq!(
                    (d.side, d.key, d.saved, d.working),
                    (
                        side,
                        if bit == 1 { "styp" } else { "trpp" },
                        (1 - bit) as f32,
                        bit as f32
                    )
                );
            }
        }
        let field = &effects::SPRING[4];
        let check = |work: &Working| value_pair(&program, work, 'A', 4, field);
        work.controls[0].object = "stypx.example".into();
        assert_eq!(check(&work), Err("switch_identity_mismatch"));
        work.controls[0].object = "styp.example".into();
        work.controls[0].label = Some("Tremolo".into());
        assert_eq!(check(&work), Err("switch_identity_mismatch"));
        work.controls[0].label = Some("Spring Type".into());
        for bad in [json!(0.0), json!(-1), json!(2), json!("1")] {
            work.controls[0].value = bad;
            assert_eq!(check(&work), Err("invalid_working_value"));
        }
        work.controls[0].value = json!(0);
        work.controls[0].address[0] = 1;
        assert_eq!(check(&work), Err("missing_key"));
    }

    #[test]
    fn skips_ambiguous_and_invalid_controls_and_unknown_layouts() {
        let mut work = working();
        let mut program = synthetic(&work);
        let mut integer = control([0, 6, 1], "type", 1.);
        integer.value = json!(1);
        work.controls = vec![
            control([0, 6, 0], "mmis", 40.),
            control([0, 6, 12], "mmis", 45.),
            integer,
            control([0, 6, 2], "rspd", 1.),
            control([0, 6, 3], "rhmx", 50.),
            control([1, 6, 0], "mmix", 101.),
        ];
        let Comparison::Controls {
            matched,
            differences,
            unresolved,
            ..
        } = compare(&program, &work)
        else {
            panic!()
        };
        assert_eq!(matched, 0);
        assert!(differences.is_empty());
        let gaps: BTreeMap<_, _> = unresolved.iter().map(|g| (g.key, g.reason)).collect();
        assert_eq!(gaps["mmis"], "ambiguous_key");
        assert_eq!(gaps["type"], "invalid_working_value");
        assert_eq!(gaps["rspd"], "wrong_index");
        assert_eq!(gaps["mmix"], "invalid_working_value");
        program
            .algorithm_data
            .get_mut(&'A')
            .unwrap()
            .insert("version".into(), json!("4"));
        assert!(matches!(
            compare(&program, &work),
            Comparison::Unavailable {
                reason: "unsupported_layout"
            }
        ));
        program.id = None;
        assert!(matches!(
            compare(&program, &work),
            Comparison::Unavailable {
                reason: "missing_program_identity"
            }
        ));
    }
}
