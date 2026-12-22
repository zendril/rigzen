use super::*;
use crate::h90::builder::Object;
use serde_json::json;

fn synthetic(rule: &Guarded, value: f32) -> (Row, Effect, [Value; 1], Option<Map<String, Value>>) {
    let key = rule.exercise_key;
    let (object, _) = comparison::legacy_field(rule.algorithm, rule.index, key).unwrap();
    let legacy = object != key;
    let position = (rule.widget == 31).then_some(value / rule.bounds[1]);
    let row = Row {
        address: [1, 6, rule.index],
        object: object.into(),
        name: rule.label.into(),
        value,
        min: rule.bounds[0],
        max: rule.bounds[1],
        position,
        resolution: Some(rule.resolution),
        widget: rule.widget,
        float: true,
        tempo: false,
        legacy_position: rule.widget == 31,
        default: None,
        display: position.map(|_| {
            if rule.exercise == Exercise::Seconds {
                format!("{value} s")
            } else {
                value.round().to_string()
            }
        }),
        choices: vec![],
    };
    let effect = Effect {
        label: "Synthetic".into(),
        code: 0,
        properties: Default::default(),
        payload: legacy.then(Default::default),
        assignments: vec![],
        objects: vec![Object {
            name: object.into(),
            properties: vec![(0, 1, value.to_bits())],
        }],
    };
    let checks = [
        json!({"address":row.address,"key":key,"status":"exact","saved":value,
        "working":value,"linked":{}}),
    ];
    let fields = legacy.then(|| Map::from_iter([(key.into(), json!(value))]));
    (row, effect, checks, fields)
}

#[test]
fn each_registered_exercise_binds_one_independent_scalar_and_exact_wire_return() {
    assert_eq!(LIVE.guarded.len(), 18);
    for rule in &LIVE.guarded {
        let original = if rule.exercise == Exercise::Feedback {
            4.
        } else {
            2.25
        };
        let (mut r, mut e, mut checks, mut payload) = synthetic(rule, original);
        let get = |r: &Row, e: &Effect, c: &[Value], p: Option<&Map<String, Value>>| {
            spec(rule, r, c, e, p).map(|s| s.1)
        };
        let mode = get(&r, &e, &checks, payload.as_ref())
            .unwrap_or_else(|| panic!("{}.{}", rule.algorithm, rule.label));
        let target = Target {
            address: r.address,
            side: 'B',
            algorithm: rule.algorithm.into(),
            control: r.name.clone(),
            draft_control: Some(rule.label),
            current: original,
            min: r.min,
            max: r.max,
            step: None,
            mode: mode.into(),
            position: r.position,
            default: None,
            unit: rule.unit.into(),
            points: None,
        };
        let probe = target.probe().unwrap();
        assert!(probe < original && probe >= 0.);
        assert!(target.standalone() && target.matches_standalone(&r));
        assert!(target.validate_requested(f64::from(probe)).is_ok());
        assert!(target.validate_requested(f64::from(probe) + 1e-9).is_err());
        assert!(target.validate_requested(f64::from(target.max)).is_err());
        assert!(target.wire_value(target.max, false).is_err());
        assert_eq!(target.verified_values(), Some([original, probe]));
        assert_eq!(target.wire_value(probe, false).unwrap(), (mode, probe));
        if r.widget == 1 {
            assert_eq!(
                target.wire_value(original, true).unwrap(),
                ("float", original)
            );
        } else {
            assert!(target.restore_by_value());
        }
        assert!(
            get(
                &r,
                &e,
                &[checks[0].clone(), checks[0].clone()],
                payload.as_ref()
            )
            .is_none()
        );
        checks[0]["linked"]["other"] = json!({});
        assert!(get(&r, &e, &checks, payload.as_ref()).is_none());
        checks[0]["linked"] = json!({});
        r.resolution = None;
        assert!(get(&r, &e, &checks, payload.as_ref()).is_none());
        r.resolution = Some(rule.resolution);
        r.max += 1.;
        assert!(get(&r, &e, &checks, payload.as_ref()).is_none());
        r.max -= 1.;
        if let Some(p) = payload.as_mut() {
            p.insert(format!("{}_hot_switch", rule.exercise_key), json!(1.));
        } else {
            e.objects[0].properties.push((1, 1, 0));
        }
        assert!(get(&r, &e, &checks, payload.as_ref()).is_none());
    }
}

#[test]
fn only_an_exact_display_or_exact_reversible_fraction_can_be_offered() {
    let seconds = LIVE.guarded_numeric("Hall", 1, "Decay").unwrap();
    let (mut row, _, _, _) = synthetic(seconds, 2.35);
    assert_eq!(seconds.proposal(row.value), Some(2.));
    assert!(seconds.reversible(&row));
    row.display = Some("2.350 s".into());
    assert!(seconds.reversible(&row));
    for text in ["2.4 s", "2.35 ms", "2.35", "Infinite", "2.3501 s"] {
        row.display = Some(text.into());
        assert!(!seconds.reversible(&row));
    }
    let rule = LIVE.guarded_numeric("Crystals", 8, "Feedback A").unwrap();
    let (mut row, _, _, _) = synthetic(rule, 31.25);
    assert!(rule.reversible(&row));
    assert!(!rule.text_return(row.value));
    row.position = Some(0.31250003);
    assert!(!rule.reversible(&row));
    row.position = None;
    assert!(!rule.reversible(&row));
    for rule in LIVE
        .guarded
        .iter()
        .filter(|d| d.exercise == Exercise::Feedback)
    {
        assert!(rule.proposal(0.).is_some_and(|v| v > 0. && v <= 1.));
        for start in [-1., -0., f32::NAN, f32::INFINITY, rule.bounds[1]] {
            assert_eq!(rule.proposal(start), None);
        }
    }
}
