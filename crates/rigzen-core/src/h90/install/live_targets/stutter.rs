//! Trigger Mode has three nominal entries but only two candidates for
//! reversible working edits. Keep it outside the saved menu registry.
use super::*;

impl Target {
    pub(in crate::h90::install) fn stutter_trigger(&self) -> bool {
        self.algorithm == "Stutter"
            && self.address[1..] == [6, 3]
            && self.control == "Trigger Mode"
            && self.mode == "choice"
    }
}

pub(in crate::h90::install) fn selector(row: &Row) -> bool {
    matches!(row.address, [0..=1, 6, 3])
        && row.object == "TRIGMODE-obj"
        && row.name == "Trigger Mode"
        && row.widget == 19
        && !row.float
        && !row.tempo
        && row.position.is_none()
        && row.resolution == Some(1.)
        && (row.min, row.max) == (0., 2.)
        && row.choices == ["Chance", "Envelope", "Manual"]
        && matches!(row.value, 0. | 1.)
}

/// Bind the selector and both dependent amounts on the same effect.
/// Even a matching linked position or a dormant controller disqualifies it.
pub(super) fn binding(
    trigger: &Row,
    effect: &Effect,
    rows: &[Row],
    working: &[Control],
    controls: &[Value],
) -> bool {
    if !selector(trigger) || effect.code != 0 || effect.payload.is_some() {
        return false;
    }
    let bank = trigger.address[0];
    for (index, object, name) in [
        (3, "TRIGMODE-obj", "Trigger Mode"),
        (4, "CHANCE-obj", "Chance"),
        (5, "ENVSENS-obj", "Env Sens"),
    ] {
        let at = [bank, 6, index];
        let Some(row) = rows.iter().find(|r| r.address == at) else {
            return false;
        };
        let Some(observed) = working.iter().find(|c| c.address == at) else {
            return false;
        };
        let Some(checked) = matched(row, controls) else {
            return false;
        };
        if row.name != name
            || row.object != object
            || !independent(row, observed)
            || checked["key"] != object
            || checked["status"] != "exact"
            || checked["saved"].as_f64() != Some(f64::from(row.value))
            || !checked["linked"].as_object().is_some_and(|m| m.is_empty())
            || effect.assignments.iter().any(|a| a.target == object)
        {
            return false;
        }
        let expected = if index == 3 {
            if !selector(row) || row.value != trigger.value {
                return false;
            }
            (0, 3, row.value as u32)
        } else {
            if knob("Stutter", row, controls) != Some((name, "float", "raw")) {
                return false;
            }
            (0, 1, row.value.to_bits())
        };
        let mut objects = effect.objects.iter().filter(|o| o.name == object);
        if !objects.next().is_some_and(|o| o.properties == [expected]) || objects.next().is_some() {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::h90::builder::{Assignment, Object};

    #[test]
    fn selector_and_amounts_require_independent_matching_saved_and_working_objects() {
        for fault in 0..=25 {
            let mut effect = Effect {
                label: "Synthetic".into(),
                code: 0,
                properties: Default::default(),
                payload: None,
                assignments: vec![],
                objects: vec![],
            };
            let mut rows = vec![];
            let mut working = vec![];
            let mut controls = vec![];
            for (index, object, name, value) in [
                (3, "TRIGMODE-obj", "Trigger Mode", 1_f32),
                (4, "CHANCE-obj", "Chance", 21.),
                (5, "ENVSENS-obj", "Env Sens", 27.),
            ] {
                let float = index != 3;
                let address = [0, 6, index];
                rows.push(Row {
                    address,
                    object: object.into(),
                    name: name.into(),
                    float,
                    value,
                    choices: if float {
                        vec![]
                    } else {
                        vec!["Chance".into(), "Envelope".into(), "Manual".into()]
                    },
                    min: 0.,
                    max: if float { 100. } else { 2. },
                    default: None,
                    resolution: Some(1.),
                    widget: if float { 1 } else { 19 },
                    tempo: false,
                    legacy_position: false,
                    position: None,
                    display: None,
                });
                working.push(Control {
                    address,
                    object: object.into(),
                    label: Some(name.into()),
                    key: None,
                    display: None,
                    value: if float { json!(value) } else { json!(1) },
                    midi_cc: None,
                    has_mapping: false,
                });
                effect.objects.push(Object {
                    name: object.into(),
                    properties: vec![if float {
                        (0, 1, value.to_bits())
                    } else {
                        (0, 3, 1)
                    }],
                });
                controls.push(json!({"address":address,"key":object,"status":"exact","linked":{},"saved":value,"working":value}));
            }
            match fault {
                0 => (),
                1 => rows[0].address[0] = 1,
                2 => rows[0].address[2] = 2,
                3 => rows[0].widget = 1,
                4 => rows[0].resolution = Some(0.5),
                5 => rows[0].choices.swap(0, 1),
                6 => rows[0].object = "Other-obj".into(),
                7 => rows[0].float = true,
                8 => rows[0].max = 1.,
                9 => rows[0].position = Some(0.),
                10 => rows[0].tempo = true,
                11 => working[0].value = json!(1.0),
                12 => working[0].has_mapping = true,
                13 => {
                    working[2].midi_cc = Some(crate::h90::sysex::MidiCc {
                        number: 0,
                        raw_endpoints: [0., 1.],
                    })
                }
                14 => effect.objects[0].properties[0] = (0, 1, 1_f32.to_bits()),
                15 => effect.objects[0].properties[0] = (0, 3, 0),
                16 => effect.objects[0].properties.push((2, 3, 0)),
                17 => effect.objects[1].properties.push((1, 1, 0)),
                18 => effect.objects.push(effect.objects[0].clone()),
                19 => controls[0]["linked"] = json!({"position":{"status":"exact"}}),
                20 => controls[0]["status"] = "precision".into(),
                21 => controls[0]["saved"] = json!(1.000000001),
                22 => effect.code = 3,
                23 => effect.payload = Some(vec![]),
                24 | 25 => effect.assignments.push(Assignment {
                    target: rows[fault - 24].object.clone(),
                    kind: 1,
                    data: [0; 32],
                }),
                _ => unreachable!(),
            }
            assert_eq!(
                binding(&rows[0], &effect, &rows, &working, &controls),
                fault == 0,
                "fault {fault}"
            );
        }
    }
}
