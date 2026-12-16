//! Synthetic independent working messages for the supported Room layout.
//! Tests change working fields without changing the saved program.
use super::*;
use crate::h90::{
    comparison::{self, Comparison, Performance},
    edit, parse_native,
    source::tests::program,
    sysex,
};

fn prop(w: &mut Writer, key: i32, ty: u8, word: u32, text: Option<&str>) -> usize {
    let v = match text {
        Some(s) => {
            let t = w.text(s);
            w.table(&[4], vec![0; 4], &[(4, t)])
        }
        None => w.table(&[4], word.to_le_bytes().to_vec(), &[]),
    };
    let mut body = vec![0; 12];
    body[..4].copy_from_slice(&key.to_le_bytes());
    body[4] = ty;
    w.table(&[4, 8, 12], body, &[(12, v)])
}

fn control(
    w: &mut Writer,
    at: [u32; 3],
    object: &str,
    key: Option<&str>,
    scalar: PropertyValue,
    record: Option<&[u8; 36]>,
) -> usize {
    let mut props = vec![prop(w, -65526, 2, 0, Some(object))];
    if let Some(k) = key {
        props.push(prop(w, -65531, 2, 0, Some(k)));
    }
    let (ty, value) = match scalar {
        PropertyValue::Integer(n) => (3, n),
        PropertyValue::Float(f) => (1, f.to_bits()),
    };
    props.push(prop(w, 0, ty, value, None));
    let all = w.pointers(&props);
    let mut links = vec![(12, all)];
    if let Some(bytes) = record {
        w.push(bytes);
        let vector = w.push(&1u32.to_le_bytes());
        links.push((16, vector));
    }
    let mut body = vec![0; 16];
    body[0] = at[0] as u8;
    body[1] = at[1] as u8;
    body[4..8].copy_from_slice(&at[2].to_le_bytes());
    w.table(
        &[4, 5, 8, 12, if record.is_some() { 16 } else { 0 }],
        body,
        &links,
    )
}

fn frame(saved: &[u8], slot: u8, edit: impl FnOnce(&mut Definition)) -> Result<Vec<u8>> {
    let mut d = Definition::read(saved)?;
    edit(&mut d);
    let (ids, _) = Ids::read(saved)?;
    let mut w = Writer::default();
    let meta = w.metadata(&d, &ids)?;
    let mut rows = vec![];
    for (bank, group, fields) in [
        (0, 0, &d.program),
        (0, 4, &d.a.properties),
        (1, 4, &d.b.properties),
    ] {
        for (&i, p) in fields {
            rows.push(control(
                &mut w,
                [bank, group, i],
                comparison::object(group, i).unwrap(),
                None,
                p.scalar,
                None,
            ));
        }
    }
    for (i, obj) in [
        "routing_option-obj",
        "insert_option0-obj",
        "insert_option1-obj",
    ]
    .iter()
    .enumerate()
    {
        let n = u32::from(i == 0 && d.routing == "parallel");
        rows.push(control(
            &mut w,
            [0, 0, i as u32 + 4],
            obj,
            None,
            PropertyValue::Integer(n),
            None,
        ));
    }
    let alg = d.a.algorithm.as_ref().unwrap();
    let props = alg.payload()?;
    let controls = [10, 9, 8, 7, 1, 2, 6, 5, 4, 3];
    for (i, (field, knob)) in edit::ROOM.iter().zip(controls).enumerate() {
        let object = format!("tjknobs-knob{knob}");
        let mapping = alg.assignments.iter().find(|a| a.knob == knob).map(|a| {
            let (header, high, low, end) = a.record().unwrap();
            let mut raw = [0u8; 36];
            raw[0] = 1;
            raw[4..20].copy_from_slice(&header);
            raw[24..28].copy_from_slice(&high.to_le_bytes());
            raw[28..32].copy_from_slice(&low.to_le_bytes());
            raw[32..36].copy_from_slice(&end.to_le_bytes());
            raw
        });
        let v = PropertyValue::Float(props[field.key].as_f64().unwrap() as f32);
        rows.push(control(
            &mut w,
            [0, 6, i as u32],
            &object,
            Some(field.key),
            v,
            mapping.as_ref(),
        ));
    }
    rows.reverse();
    let controls = w.pointers(&rows);
    let t1 = w.targets(&d.targets[0], false)?;
    let t2 = w.targets(&d.targets[1], true)?;
    let inner = w.table(
        &[4, 8, 12, 16],
        vec![0; 16],
        &[(4, meta), (8, controls), (12, t1), (16, t2)],
    );
    let mut body = vec![0; 8];
    body[4] = slot - 1;
    let payload = w.table(&[4, 8], body, &[(4, inner)]);
    let top = w.table(&[7, 8], vec![0, 0, 0, 0x15, 0, 0, 0, 0], &[(8, payload)]);
    let delta = w.reversed.len() + 4 - top;
    w.push(&(delta as u32).to_le_bytes());
    w.reversed.reverse();
    Ok(sysex::wire::frame_body(1, 0x15, w.reversed))
}

fn compared(saved: &[u8], reply: &[u8]) -> Result<Box<Performance>> {
    let p = parse_native(saved)?;
    let snapshot = sysex::inspect(reply)?;
    let Some(Comparison::Controls {
        performance,
        matched: 10,
        differences,
        unresolved,
    }) = comparison::from_inputs(Some(&p), Some(&snapshot))
    else {
        anyhow::bail!("working program did not match")
    };
    ensure!(
        differences.is_empty() && unresolved.is_empty(),
        "working controls changed"
    );
    Ok(performance)
}

pub(in crate::h90) fn performance_example(saved: &[u8], slot: u8) -> Result<Box<Performance>> {
    let result = compared(saved, &frame(saved, slot, |_| {})?)?;
    ensure!(
        result.supported_fields_match,
        "unresolved synthetic working data: {:?} {:?}",
        result.differences,
        result.unresolved
    );
    Ok(result)
}

#[test]
fn a_matching_knob_does_not_hide_cc_absence_or_wrong_route_properties_and_targets() -> Result<()> {
    for parallel in [false, true] {
        for cc in [None, Some(0), Some(127)] {
            let saved = program(parallel, cc);
            let r = performance_example(&saved, 1)?;
            assert_eq!(r.properties_matched, 39);
            assert_eq!(r.controller_targets_matched, 12);
            assert_eq!(
                r.assignments["A.mmix.midi_cc"],
                if cc.is_some() {
                    "matched"
                } else {
                    "absent_on_both"
                }
            );
            assert!(!r.complete_working_state_verified);
        }
    }
    let saved = program(false, Some(0));
    let changed = frame(&saved, 1, |d| {
        d.a.algorithm
            .as_mut()
            .unwrap()
            .assignments
            .retain(|m| m.knob != 10);
        d.routing = "parallel".into();
        d.program.get_mut(&0).unwrap().scalar = PropertyValue::Float(20.);
        d.b.properties.get_mut(&2).unwrap().scalar = PropertyValue::Integer(1);
        d.targets[1].get_mut(&1).unwrap().side_index = 1;
    })?;
    let r = compared(&saved, &changed)?;
    assert!(!r.supported_fields_match);
    for reason in [
        "routing",
        "A.mmix.midi_cc",
        "general.program.0",
        "general.B.2",
        "targets_2.1",
    ] {
        assert!(
            r.differences.iter().any(|s| s == reason),
            "{reason}: {:?}",
            r.differences
        );
    }
    assert_eq!(r.properties_matched, 37);
    assert_eq!(r.controller_targets_matched, 11);
    Ok(())
}

#[test]
fn unknown_target_shape_is_unresolved_instead_of_matching_or_rewriting_the_saved_bank() -> Result<()>
{
    let saved = program(false, None);
    let changed = frame(&saved, 1, |d| {
        d.targets[1].get_mut(&0).unwrap().side_index = 1
    })?;
    let r = compared(&saved, &changed)?;
    assert!(!r.supported_fields_match);
    assert_eq!(r.controller_targets_matched, 6);
    assert!(r.unresolved.contains(&"targets_2.0".into()));
    assert!(r.differences.is_empty());
    Ok(())
}

#[test]
fn working_records_are_bound_to_their_target_index_and_entire_payload() -> Result<()> {
    let saved = program(false, None);
    let reply = frame(&saved, 1, |_| {})?;
    let p = parse_native(&saved)?;
    let mut snapshot = sysex::inspect(&reply)?;
    let work = snapshot.working.as_mut().unwrap();
    work.tables.mappings.get_mut(&[0, 6, 1]).unwrap()[35] ^= 1;
    work.tables.mappings.get_mut(&[0, 6, 5]).unwrap()[5] ^= 1;
    work.tables.mappings.insert([1, 5, 4], [0; 36]);
    work.controls
        .iter_mut()
        .find(|c| c.address == [0, 0, 4])
        .unwrap()
        .value = 1.into();
    work.controls
        .iter_mut()
        .find(|c| c.address == [0, 4, 0])
        .unwrap()
        .object = "unknown".into();
    let Some(Comparison::Controls {
        performance: r,
        matched: 10,
        ..
    }) = comparison::from_inputs(Some(&p), Some(&snapshot))
    else {
        panic!()
    };
    assert!(!r.supported_fields_match);
    assert_eq!(r.assignments["A.dcay.hot_switch"], "different");
    assert_eq!(r.assignments["A.diff.expression"], "different");
    assert!(r.differences.contains(&"routing_control".into()));
    assert!(r.unresolved.contains(&"general.A.0".into()));
    assert!(r.unresolved.contains(&"unexpected_mapping.1.5.4".into()));
    Ok(())
}
