//! Synthetic Room definitions for offline examples. No playlist or preset is bundled.
use super::*;
use crate::h90::{edit::ROOM, general::property_name};

fn properties(program: bool) -> Properties {
    (0..=28)
        .filter_map(|id| {
            let (name, kind) = property_name(program, id)?;
            let scalar = match kind {
                1 => PropertyValue::Float(id as f32 * 0.25),
                3 => PropertyValue::Integer(id % 2),
                _ => unreachable!(),
            };
            Some((
                id,
                Property {
                    name: name.into(),
                    scalar,
                },
            ))
        })
        .collect()
}

fn targets(second: bool) -> Targets {
    (0..6)
        .map(|id| {
            let (bank, object) = if second {
                (5, "activeBypassMomentary-obj")
            } else {
                (4, "alg-out-gain-obj")
            };
            (
                id,
                Target {
                    bank,
                    side_index: u8::from(id >= 3),
                    object: object.into(),
                },
            )
        })
        .collect()
}

pub(crate) fn room(parallel: bool, cc: Option<u8>) -> Definition {
    let mut controls = ROOM
        .iter()
        .map(|f| (f.key.to_string(), Scalar::Float(f.min)))
        .collect::<Settings>();
    controls.insert(
        "dcay".into(),
        Scalar::Float(if parallel { 2.25 } else { 1.5 }),
    );
    controls.insert(
        "mmix".into(),
        Scalar::Float(if parallel { 24. } else { 16. }),
    );
    let mut assignments = vec![
        Mapping {
            knob: 9,
            control: "dcay".into(),
            kind: "hot_switch".into(),
            hot_switch: Some(2),
            source_code: None,
            cc: None,
            start: Scalar::Float(0.),
            end: Scalar::Float(0.75),
        },
        Mapping {
            knob: 2,
            control: "diff".into(),
            kind: "expression".into(),
            hot_switch: None,
            source_code: Some(0),
            cc: None,
            start: Scalar::Float(0.875),
            end: Scalar::Integer(0),
        },
    ];
    if cc.is_some() {
        assignments.push(Mapping {
            knob: 10,
            control: "mmix".into(),
            kind: "midi_cc".into(),
            hot_switch: None,
            source_code: None,
            cc,
            start: Scalar::Float(0.),
            end: Scalar::Float(1.),
        });
    }
    Definition {
        name: if parallel {
            "Parallel demo"
        } else {
            "Series demo"
        }
        .into(),
        routing: if parallel { "parallel" } else { "series" }.into(),
        program: properties(true),
        targets: [targets(false), targets(true)],
        a: Side {
            label: "Room".into(),
            properties: properties(false),
            algorithm: Some(Algorithm {
                code: 6160897,
                name: "Room".into(),
                product: "com.eventide.h9.room".into(),
                version: "3".into(),
                preset_name: "Example".into(),
                controls,
                assignments,
                auxiliary: Settings::new(),
            }),
        },
        b: Side {
            label: "Default".into(),
            properties: properties(false),
            algorithm: None,
        },
    }
}
