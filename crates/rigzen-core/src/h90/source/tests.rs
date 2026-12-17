use super::*;

fn room(parallel: bool, cc: Option<u8>) -> Definition {
    let mut d = example_room(parallel, cc);
    let a = d.a.algorithm.as_mut().unwrap();
    a.controls
        .insert("dcay".into(), Scalar::Float(1.23456789123456));
    a.auxiliary = BTreeMap::from([
        ("aux_bool".into(), Scalar::Boolean(false)),
        ("aux_int".into(), Scalar::Integer(0)),
    ]);
    d
}

pub(crate) fn program(parallel: bool, cc: Option<u8>) -> Vec<u8> {
    room(parallel, cc).encode().unwrap()
}

#[test]
fn saved_program_keeps_both_endpoints_and_zero_cc_distinct_from_absent() {
    for (parallel, cc) in [(false, None), (true, Some(0))] {
        let bytes = program(parallel, cc);
        let program = parse(&bytes).unwrap();
        let alg = &program.algorithm_data[&'A'];
        assert_eq!(alg["dcay"], 1.23456789123456);
        assert_eq!(alg["dcay_hot_switch"], 0.75);
        assert_eq!(alg["diff_start_exp"], 0.875);
        assert_eq!(alg["diff_end_exp"], 0);
        assert!(alg["aux_int"].is_i64());
        assert_eq!(alg["aux_bool"], false);
        let perf = performance(&program);
        assert_eq!(
            perf["routing"]["value"],
            if parallel { "parallel" } else { "series" }
        );
        assert_eq!(perf["general"]["program"]["rows"]["23"]["value"], 5.75);
        assert_eq!(perf["general"]["targets_1"]["rows"]["3"]["side_index"], 1);
        let mix = &perf["assignments"]["A.mmix.midi_cc"];
        assert_eq!(
            mix["status"],
            if cc.is_some() { "observed" } else { "absent" }
        );
        assert_eq!(mix["cc"], json!(cc));
        assert_eq!(Definition::read(&bytes).unwrap().encode().unwrap(), bytes);
    }
}

#[test]
fn conflicting_endpoints_unknown_metadata_and_unresolved_targets_fail_closed() {
    let mut bytes = program(false, None);
    let buf = Buffer(&bytes);
    let root = buf.follow(0).unwrap();
    let pos = buf.tables(buf.required(root, 2).unwrap(), 4, 8).unwrap()[0];
    bytes[pos + 40..pos + 44].copy_from_slice(&0.5_f32.to_le_bytes());
    assert!(Definition::read(&bytes).is_err());
    let mut def = room(true, None);
    def.targets[0].get_mut(&3).unwrap().object = "unverified".into();
    assert!(def.encode().is_err());
    let mut def = room(false, None);
    let alg = def.a.algorithm.as_mut().unwrap();
    alg.auxiliary
        .insert("custom".into(), Scalar::Text("opaque".into()));
    assert!(def.encode().is_err());
    let mut def = room(false, None);
    def.a.algorithm.as_mut().unwrap().assignments[0].hot_switch = Some(1);
    assert!(def.encode().is_err());
}

pub(crate) fn effects(pair: bool) -> Vec<u8> {
    use crate::h90::effects::{ROTARY, SPRING};
    let mut d = room(false, None);
    d.name = "Synthetic combination".into();
    for (owner, side) in [('A', &mut d.a), ('B', &mut d.b)] {
        if !pair && owner == 'B' {
            continue;
        }
        let rotary = pair && owner == 'A';
        let (name, product, code, specs) = if rotary {
            ("Rotary", "com.eventide.h9.rotary", 6030860, ROTARY)
        } else {
            ("Spring", "com.eventide.h9.spring", 6161409, SPRING)
        };
        let curve = |knob, control: &str| Mapping {
            knob,
            control: control.into(),
            kind: "expression".into(),
            hot_switch: None,
            source_code: Some(u8::from(owner == 'B')),
            cc: None,
            start: Scalar::Float(0.125),
            end: Scalar::Float(0.75),
        };
        let assignments = if rotary {
            vec![curve(8, "rspd"), curve(7, "hspd")]
        } else {
            vec![
                Mapping {
                    knob: 1,
                    control: "tint".into(),
                    kind: "hot_switch".into(),
                    hot_switch: Some(2),
                    source_code: None,
                    cc: None,
                    start: Scalar::Float(0.),
                    end: Scalar::Float(0.375),
                },
                curve(2, "tspd"),
            ]
        };
        side.label = name.into();
        side.algorithm = Some(Algorithm {
            code,
            name: name.into(),
            product: product.into(),
            version: "3".into(),
            preset_name: "Setting".into(),
            controls: specs
                .iter()
                .map(|f| (f.key.into(), Scalar::Float(f.min)))
                .collect(),
            auxiliary: Settings::new(),
            assignments,
        });
    }
    d.encode().unwrap()
}
