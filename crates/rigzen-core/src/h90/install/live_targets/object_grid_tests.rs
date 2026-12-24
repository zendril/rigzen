//! A required companion must agree on the complete object layout.
//! Use synthetic values only. The two labels never imply scalar values.
use super::*;
use crate::h90::{
    builder::{Assignment, Object},
    comparison::native_controls::{Kind, Profiles},
    profile::{LIVE, active},
};
use serde_json::json;

#[test]
fn object_grid_trials_are_standalone_and_require_the_whole_verified_start() -> anyhow::Result<()> {
    let native: Profiles = active("native_profiles");
    let mut count = 0;
    for rule in &LIVE.positions {
        let Some(grid) = &rule.object_grid else {
            continue;
        };
        let at = [0, 6, rule.index];
        let layout = &native.effects[rule.algorithm];
        let mut effect = Effect {
            label: "Synthetic".into(),
            code: layout.code,
            properties: Default::default(),
            payload: None,
            assignments: vec![],
            objects: vec![],
        };
        let mut controls = vec![];
        let index = rule.index as usize;
        for (i, field) in layout.controls.iter().enumerate() {
            let mut values = vec![(0, if field.kind == Kind::Float { 1 } else { 3 }, 0)];
            let mut linked = json!({});
            if i == index {
                values.push((1, 1, 0));
                linked["position"] = json!({"saved":0.,"working":0.,"status":"exact"});
            }
            effect.objects.push(Object {
                name: field.object.clone(),
                properties: values,
            });
            controls.push(
                json!({"status":"exact","scalar_status":"exact","key":field.object,
                "address":[0,6,i],"working":0.,"saved":0.,"linked":linked}),
            );
        }
        let start = grid.labels.split(',').next().unwrap();
        let sample = Sample::grid_sample(at, rule.label, grid, 0., 0., start)?;
        let row = &sample.row;
        let proposal = |r: &Row, data: &[Value], parent: &Effect| {
            object(rule.algorithm, r, data, parent, &sample)
        };
        let point = proposal(row, &controls, &effect).unwrap();
        assert_eq!(
            point,
            match rule.algorithm {
                "Quadravox+" => 1. / 35.,
                "PolySynth" => 0.75,
                _ => panic!(),
            }
        );
        assert!(standalone(rule.algorithm, row, &controls, point));
        assert!(super::super::knob(rule.algorithm, row, &controls).is_none());
        for bad in [
            Row {
                resolution: row.resolution.map(f32::next_up),
                ..row.clone()
            },
            Row {
                position: Some(point),
                ..row.clone()
            },
            Row {
                tempo: true,
                ..row.clone()
            },
            Row {
                widget: 42,
                ..row.clone()
            },
            Row {
                object: "Other-obj".into(),
                ..row.clone()
            },
            Row {
                address: [1, 6, rule.index],
                ..row.clone()
            },
            Row {
                max: row.max.next_up(),
                ..row.clone()
            },
            Row {
                display: None,
                ..row.clone()
            },
        ] {
            assert!(proposal(&bad, &controls, &effect).is_none(), "{bad:?}");
        }
        let mut changed = controls.clone();
        changed[index]["linked"]["position"]["working"] = json!(point);
        assert!(proposal(row, &changed, &effect).is_none());
        let mut changed = controls.clone();
        changed[index]["linked"]["subdivision"] = json!({"saved":1,"working":1,"status":"exact"});
        assert!(proposal(row, &changed, &effect).is_none());
        let mut changed = controls.clone();
        changed[0]["scalar_status"] = "precision".into();
        assert!(proposal(row, &changed, &effect).is_none());
        let mut changed = controls.clone();
        changed[0]["linked"] = json!({"position":{"saved":0.,"working":1.,"status":"mismatch"}});
        assert!(proposal(row, &changed, &effect).is_none());
        let mut wrong = effect.clone();
        wrong.objects[index].properties[1].2 = point.to_bits();
        assert!(proposal(row, &controls, &wrong).is_none());
        let mut wrong = effect.clone();
        wrong.objects.pop();
        assert!(proposal(row, &controls, &wrong).is_none());
        let mut wrong = effect.clone();
        wrong.code += 1;
        assert!(proposal(row, &controls, &wrong).is_none());
        let mut mapped = effect.clone();
        mapped.assignments.push(Assignment {
            target: row.object.clone(),
            kind: 1,
            data: [0; 32],
        });
        assert!(proposal(row, &controls, &mapped).is_none());
        let target = Target {
            address: at,
            side: 'A',
            algorithm: rule.algorithm.into(),
            control: rule.label.into(),
            draft_control: None,
            current: 0.,
            min: 0.,
            max: row.max,
            step: None,
            mode: "measured_position".into(),
            position: Some(0.),
            default: Some(0.),
            unit: "raw".into(),
            points: None,
        };
        let mut measured = target.clone();
        let trial = Trial {
            target,
            position: point,
            standalone: true,
            replay_only: false,
        };
        let next = grid.labels.split(',').nth(1).unwrap();
        for (label, position, ok) in [
            (next, point, true),
            (start, point, false),
            ("Other", point, false),
            (next, point.next_up(), false),
        ] {
            let observed = Sample::grid_sample(at, rule.label, grid, 1., position, label)?;
            measured.points = Some(Box::new([sample.clone(), observed]));
            assert_eq!(trial.confirmed_object_grid(&measured), Some(ok));
            assert!(trial.additional(&measured).is_none());
        }
        count += 1;
    }
    assert_eq!(count, 2);
    Ok(())
}
