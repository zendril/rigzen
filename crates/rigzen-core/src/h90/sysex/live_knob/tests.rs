use super::*;
use crate::h90::{builder, source::tests::program};

#[test]
fn gate_format_tracks_only_its_off_boundary() -> Result<()> {
    let make = |threshold: f32, label: &str| {
        let text = |s: &str| Property::Text(Some(s.into()));
        Fields::from([
            (-65526, text("threshold-obj")),
            (-65536, text("Gate Thresh")),
            (-65535, Property::Float((-100f32).to_bits())),
            (-65534, Property::Float(0)),
            (-65520, Property::Integer(1)),
            (-65530, text(label)),
            (0, Property::Float(threshold.to_bits())),
        ])
    };
    let off = make(-100., "Gate Thresh: Off");
    let on = make(-85., "Gate Thresh: %.1f dB");
    let check = |at, mut a: Fields, mut b: Fields, value| -> Result<()> {
        check_target(at, &mut a, &mut b, value)?;
        ensure!(a == b, "unexpected additional property");
        Ok(())
    };
    check([1, 6, 10], off.clone(), on.clone(), -85.)?;
    check([1, 6, 10], on.clone(), off.clone(), -100.)?;
    assert!(check([1, 6, 9], off.clone(), on, -85.).is_err());
    assert!(check([1, 6, 10], off, make(-85., "invalid"), -85.).is_err());
    Ok(())
}

#[test]
fn gain_bypass_and_subdivision_are_distinct_controls() -> Result<()> {
    fn scalar(value: f32) -> Property {
        Property::Float(value.to_bits())
    }
    let text = |s: &str| Property::Text(Some(s.to_owned()));
    let base = Fields::from([
        (-65526, text("alg-in-gain-obj")),
        (-65536, text("In Gain")),
        (-65535, scalar(-60.)),
        (-65534, scalar(12.)),
        (-65520, Property::Integer(1)),
        (-65532, scalar(13.)),
        (0, scalar(-2.)),
    ]);
    let gain = [1, 4, 0];
    let observed = describe(gain, &base).unwrap();
    assert_eq!(observed.default, None);
    assert_eq!(observed.position, None);
    assert!(describe([1, 4, 1], &base).is_none());
    let mut changed = base.clone();
    changed.insert(0, scalar(-2.5));
    check_target(gain, &mut base.clone(), &mut changed, -2.5)?;
    let bypass = Fields::from([
        (-65526, text("alg-bypass-obj")),
        (-65536, text("Bypass")),
        (-65535, scalar(0.)),
        (-65534, scalar(1.)),
        (-65520, Property::Integer(45)),
        (0, Property::Integer(0)),
        (2, text("Bypass")),
        (3, text("Active")),
    ]);
    let mut next = bypass.clone();
    next.insert(0, Property::Integer(1));
    for side in 0..=1 {
        let at = [side, 4, 2];
        let mut off = next.clone();
        assert!(check_target(at, &mut bypass.clone(), &mut off, 1.).is_err());
        off.insert(3, text("Bypass"));
        for (mut prior, mut after, expected) in [
            (bypass.clone(), off.clone(), 1.),
            (off.clone(), bypass.clone(), 0.),
        ] {
            check_target(at, &mut prior, &mut after, expected)?;
            assert_eq!(prior, after);
        }
        off.insert(3, text("Bypass "));
        assert!(describe(at, &off).is_none());
        off.insert(3, text("Bypass"));
        off.insert(2, text("Active"));
        assert!(describe(at, &off).is_none());
    }
    let mut linked = base;
    linked.extend([
        (-65526, text("rate-obj")),
        (-65536, text("Rate")),
        (-65520, Property::Integer(42)),
        (0, scalar(2.)),
        (1, scalar(0.25)),
        (2, Property::Integer(0)),
        (3, text("2 ms")),
        (4, Property::Integer(0)),
    ]);
    let at = [0, 6, 2];
    assert!(!describe(at, &linked).unwrap().tempo);
    linked.insert(4, Property::Integer(1));
    assert!(describe(at, &linked).unwrap().tempo);
    linked.remove(&4);
    assert!(describe(at, &linked).unwrap().tempo);
    linked.insert(1, scalar(1.1));
    assert!(describe(at, &linked).is_none());
    Ok(())
}

fn room(mix: f32, marker: Option<u8>, cc: Option<u8>) -> Result<Vec<u8>> {
    let data = builder::working_example(
        "Synthetic",
        std::iter::empty(),
        &program(false, cc),
        marker,
        Some(mix),
    )?;
    let frame = data.split_inclusive(|b| *b == 0xf7).nth(1).unwrap();
    let (kind, bytes) = wire::decode(frame, &mut 100_000)?;
    assert_eq!(kind, WORKING);
    Ok(bytes)
}

#[test]
fn command_is_one_typed_property_and_never_an_arbitrary_address() -> Result<()> {
    for side in 0..=1 {
        for (group, index, mode, value, expected_key, expected_kind) in [
            (4, 0, "float", -3.5, 0, 1),
            (4, 1, "float", 0., 0, 1),
            (4, 2, "bypass", 1., 0, 3),
            (4, 2, "bypass", 0., 0, 3),
            (6, 0, "display", 25., 2, 2),
            (6, 8, "float", -3.125, 0, 1),
            (6, 15, "position", 0.577_432, 1, 1),
            (6, 2, "position", 0., 1, 1),
        ] {
            let at = [side, group, index];
            let (msg, hash) = encode(at, value, mode)?;
            let (kind, bytes) = wire::decode(&msg, &mut 512)?;
            assert_eq!(kind, EDIT);
            assert_eq!(hash, digest(&bytes));
            let b = Buffer(&bytes);
            let row = b.required(b.payload(EDIT)?, 0)?;
            assert_eq!(address(&b, row)?, at);
            let prop = b.tables(row, 3, 1)?[0];
            assert_eq!(b.byte(prop, 1)?, expected_kind);
            assert_eq!(b.uint(prop, 0)?, expected_key);
            let val = b.required(prop, 2)?;
            match expected_kind {
                1 => assert_eq!(b.uint(val, 0)?, value.to_bits()),
                2 => assert_eq!(b.text(val, 0)?, value.to_string()),
                3 => assert_eq!(b.uint(val, 0)?, value as u32),
                _ => unreachable!(),
            }
        }
    }
    for (at, v, mode) in [
        ([2, 4, 0], 1., "float"),
        ([0, 4, 0], 12.1, "float"),
        ([1, 4, 1], -60.1, "float"),
        ([1, 4, 2], 0.5, "bypass"),
        ([0, 4, 2], 1., "float"),
        ([1, 4, 0], 1., "display"),
        ([1, 4, 7], 1., "bypass"),
        ([0, 6, 2], 1., "bypass"),
        ([0, 6, 36], 1., "float"),
        ([1, 6, 9], f32::NAN, "float"),
        ([1, 6, 0], 1.01, "position"),
        ([0, 6, 1], f32::INFINITY, "display"),
        ([0, 6, 1], -1., "position"),
        ([0, 6, 0], 1., "raw"),
        ([0, 13, 5], 1., "float"),
    ] {
        assert!(encode(at, v, mode).is_err());
    }
    Ok(())
}

#[test]
fn variation_and_reversal_require_the_same_selection_and_every_other_property() -> Result<()> {
    let before = room(14., None, None)?;
    let after = room(16., Some(1), None)?;
    let back = room(14., Some(1), None)?;
    let at = [0, 6, 0];
    let list = rows(&before)?;
    let r = list.iter().find(|v| v.address == at).unwrap();
    assert_eq!(r.value, 14.);
    assert_eq!(r.display.as_deref(), Some("14"));
    assert_eq!(r.name, "Mix");
    assert_eq!(r.widget, 31);
    assert_eq!(r.default, Some(32.));
    assert!(r.float && !r.tempo && r.position.is_some());
    changed(&before, &after, at, 16.)?;
    changed(&after, &back, at, 14.)?;
    same(&before, &back)?;
    assert!(same(&before, &after).is_err());
    assert!(changed(&before, &after, at, 15.).is_err());
    assert!(changed(&before, &after, [1, 6, 0], 16.).is_err());
    assert!(changed(&before, &before, at, 14.).is_err());
    assert!(changed(&before, &room(16., Some(1), Some(2))?, at, 16.).is_err());
    assert!(
        changed(
            &room(14., None, Some(2))?,
            &room(16., Some(1), Some(2))?,
            at,
            16.
        )
        .is_err()
    );
    let mut other = after.clone();
    *other.last_mut().unwrap() ^= 1;
    assert!(changed(&before, &other, at, 16.).is_err());
    let mut other = after.clone();
    let snapshot = Snapshot::read(&other)?;
    let row = snapshot.controls()?[&[0, 4, 0]];
    let props = snapshot.b.tables(row, 3, 128)?;
    let primary = props
        .iter()
        .copied()
        .find(|&p| snapshot.b.uint(p, 0).ok() == Some(0))
        .unwrap();
    let pos = snapshot.b.required(primary, 2)?;
    let p = snapshot.b.field_pos(pos, 0, 4)?.unwrap();
    other[p..p + 4].copy_from_slice(&11.0_f32.to_le_bytes());
    assert!(changed(&before, &other, at, 16.).is_err());
    Ok(())
}

#[test]
fn live_feedback_requires_independent_working_read_and_corresponding_marker() -> Result<()> {
    let after = room(16., Some(1), None)?;
    let snapshot = Snapshot::read(&after)?;
    let meta = snapshot.b.required(snapshot.program, 0)?;
    let id = snapshot.b.text(meta, 0)?;
    let at = [0, 6, 0];
    let events = builder::mix_events(&id, 99, 16);
    feedback(&events, &after, at, 16.)?;
    for bad in [
        builder::mix_events("other", 99, 16),
        builder::mix_events(&id, 98, 16),
        builder::mix_events(&id, 99, 15),
        events[..events.len() - 1].to_vec(),
        [events.as_slice(), events.as_slice()].concat(),
    ] {
        assert!(feedback(&bad, &after, at, 16.).is_err());
    }
    assert!(feedback(&events, &after, at, 17.).is_err());
    assert!(feedback(&events, &after, [1, 6, 0], 16.).is_err());
    Ok(())
}
