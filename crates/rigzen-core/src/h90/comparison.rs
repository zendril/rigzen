//! Compare a working reply with a specific saved program. No inference from
//! rounded display strings, edit markers, playlist positions or labels alone.
use super::{Program, edit, effects, sysex::Working};
use serde::Serialize;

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
    // Working keys for these Spring switches differ from their saved keys.
    // Position alone is insufficient to infer the switch encoding.
    if matches!(field.key, "styp" | "trpp") {
        return Err("unverified_switch_encoding");
    }
    let bank = u32::from(side == 'B');
    let mut hits = work
        .controls
        .iter()
        .filter(|c| c.address[..2] == [bank, 6] && c.key.as_deref() == Some(field.key));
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
    // The working protocol also allows integer and text properties. Only the
    // float property is verified for these native controls.
    let working = c
        .value
        .as_f64()
        .filter(|v| c.value.is_f64() && effects::valid(field, *v))
        .ok_or("invalid_working_value")?;
    Ok((saved as f32, working as f32))
}

pub(crate) fn from_inputs(
    program: Option<&Program>,
    report: Option<&super::sysex::Report>,
) -> Option<Comparison> {
    Some(compare(program?, report?.working.as_ref()?))
}

fn compare(program: &Program, work: &Working) -> Comparison {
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
    let sides: &[(char, &[edit::Field])] = if edit::is_room(program) {
        &[('A', edit::ROOM)]
    } else if effects::fields(program).is_err() {
        return Comparison::Unavailable {
            reason: "unsupported_layout",
        };
    } else if program.algorithm_data.contains_key(&'B') {
        &[('A', effects::ROTARY), ('B', effects::SPRING)]
    } else {
        &[('A', effects::SPRING)]
    };

    let mut matched = 0;
    let mut differences = Vec::new();
    let mut unresolved = Vec::new();
    for &(side, fields) in sides {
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
                .filter(|u| u.reason == "unverified_switch_encoding")
                .count(),
            2
        );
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
