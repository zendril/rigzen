use super::*;
use crate::h90::{builder, source::tests::program};

#[test]
fn legacy_position_trial_excludes_incomplete_and_mode_linked_rows() {
    let text = |n: &str| Property::Text(Some(n.to_owned()));
    let scalar = |v: f32| Property::Float(v.to_bits());
    let integer = Property::Integer;
    let fields = Fields::from([
        (-65536, text("Blend")),
        (-65535, scalar(0.)),
        (-65534, scalar(100.)),
        (-65533, scalar(0.01)),
        (-65532, scalar(10.)),
        (-65531, text("blend")),
        (-65526, text("tjknobs-knob1")),
        (-65522, scalar(0.)),
        (-65521, scalar(1.)),
        (-65520, integer(31)),
        (-65518, integer(2)),
        (-65515, text("Effect")),
        (-65514, integer(1)),
        (0, scalar(75.)),
        (1, scalar(0.75)),
        (2, text("Right")),
        (3, text("Blend")),
    ]);
    let eligible = |fields: &Fields| describe([0, 6, 0], fields).is_some_and(|r| r.legacy_position);
    assert!(eligible(&fields));
    for key in fields.keys() {
        let mut changed = fields.clone();
        changed.remove(key);
        assert!(!eligible(&changed));
    }
    for (key, value) in [
        (4, integer(0)),
        (3, text("Wrong")),
        (-65521, scalar(0.95)),
        (-65522, integer(0)),
        (-65515, text("Other")),
    ] {
        let mut changed = fields.clone();
        changed.insert(key, value);
        assert!(!eligible(&changed));
    }
}

#[test]
fn endpoint_excess_is_only_visible_for_exact_recovery() -> Result<()> {
    let at = [0, 6, 0];
    let level = 100.0_f32;
    let extra = level.next_up();
    let make = |n: f32| {
        let text = |s: &str| Property::Text(Some(s.into()));
        Fields::from([
            (-65526, text("tjknobs-knob10")),
            (-65536, text("Mix")),
            (-65535, Property::Float(0)),
            (-65534, Property::Float(level.to_bits())),
            (-65520, Property::Integer(31)),
            (0, Property::Float(n.to_bits())),
            (1, Property::Float(1f32.to_bits())),
            (2, text("100")),
        ])
    };
    let sample = |n: f32, position: f32| {
        let mut fields = make(n);
        fields.insert(1, Property::Float(position.to_bits()));
        fields.insert(2, Property::Text(Some(" 15".into())));
        describe(at, &fields).unwrap()
    };
    let original = sample(15., 0.3);
    let off = 15f32.next_up().next_up();
    assert!(residue_pair(&original, &sample(off, 0.3)));
    assert!(!residue_pair(&original, &sample(off.next_up(), 0.3)));
    assert!(!residue_pair(&original, &sample(off, 0.3f32.next_up())));
    let mut over = make(extra);
    let mut base = make(level);
    assert!(describe(at, &over).is_none());
    assert!(Sample::read(at, &over).is_err());
    assert!(describe_sample([0, 6, 1], &over, true).is_none());
    assert!(describe_sample(at, &make(extra.next_up()), true).is_none());
    assert!(check_target(at, &mut base.clone(), &mut over.clone(), level).is_err());
    check_target(at, &mut over, &mut base, level)?;
    assert_eq!(base, over);
    Ok(())
}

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
fn choice_requires_a_complete_ordered_menu_and_only_the_integer_can_change() -> Result<()> {
    let make = |value, menu: &str| {
        let text = |s: &str| Property::Text(Some(s.into()));
        Fields::from([
            (-65526, text("Wave1-obj")),
            (-65536, text("Wave 1")),
            (-65535, Property::Float(0)),
            (-65534, Property::Float(2f32.to_bits())),
            (-65520, Property::Integer(19)),
            (-65529, text(menu)),
            (0, Property::Integer(value)),
        ])
    };
    for bank in 0..=1 {
        let at = [bank, 6, 18];
        let original = make(0, "A,B,C");
        let entry = describe(at, &original).unwrap();
        assert_eq!(entry.choices, ["A", "B", "C"]);
        for menu in ["A,C", "A,A,C", "A,,C", "A, B,C", "A,B,C,D", "A,B,C\n"] {
            assert!(describe(at, &make(1, menu)).is_none());
        }
        assert!(describe(at, &make(3, "A,B,C")).is_none());
        let mut altered = make(1, "A,C,B");
        assert!(check_target(at, &mut original.clone(), &mut altered, 1.).is_err());
        let mut fractional = original.clone();
        fractional.insert(0, Property::Float(1.5f32.to_bits()));
        assert!(describe(at, &fractional).is_none());
        let mut linked = original.clone();
        linked.insert(2, Property::Integer(0));
        assert!(describe(at, &linked).is_none());
        for (a, b) in [(0, 2), (2, 0)] {
            let mut prior = make(a, "A,B,C");
            let mut next = make(b, "A,B,C");
            check_target(at, &mut prior, &mut next, b as f32)?;
            assert_eq!(prior, next);
        }
    }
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
    let mut updated = linked.clone();
    updated.extend([(0, scalar(3.)), (1, scalar(0.375)), (3, text("3 ms"))]);
    assert!(check_target(at, &mut linked.clone(), &mut updated, 3.).is_err());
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
fn stopped_timing_position_rejects_every_other_property_and_any_larger_error() -> Result<()> {
    let scalar = |v: f32| Property::Float(v.to_bits());
    let text = |s: &str| Property::Text(Some(s.into()));
    let at = [1, 6, 3];
    let original = Fields::from([
        (-65536, text("Rate")),
        (-65526, text("rate-obj")),
        (-65535, scalar(0.)),
        (-65534, scalar(10.)),
        (-65533, scalar(0.02)),
        (-65522, scalar(0.)),
        (-65521, scalar(1.)),
        (-65520, Property::Integer(42)),
        (0, scalar(2.)),
        (1, scalar(0.25)),
        (2, Property::Integer(3)),
        (3, text(" 2 Hz")),
        (4, Property::Integer(0)),
    ]);
    let start = Sample::read(at, &original)?;
    let mut stopped = original.clone();
    stopped.insert(0, scalar(2f32.next_down()));
    let check = |fields: &Fields| stopped_timing_pair(&start, &Sample::read(at, fields)?);
    check(&stopped)?;
    assert!(time_position(at, &mut original.clone(), &mut stopped.clone()).is_err());
    for (k, v) in [
        (0, scalar(2.)),
        (0, scalar(2f32.next_up())),
        (0, scalar(2f32.next_down().next_down())),
        (1, scalar(0.25f32.next_down())),
        (2, Property::Integer(4)),
        (3, text("2 Hz")),
        (4, Property::Integer(1)),
        (-65526, text("other-obj")),
        (-65533, scalar(0.1)),
        (5, Property::Integer(0)),
    ] {
        let mut changed = stopped.clone();
        changed.insert(k, v);
        assert!(check(&changed).is_err());
    }
    for key in stopped.keys() {
        let mut missing = stopped.clone();
        missing.remove(key);
        assert!(check(&missing).is_err());
    }
    Ok(())
}

#[test]
fn stopped_pre_delay_is_an_exact_exception_and_never_a_normal_live_change() -> Result<()> {
    let scalar = |value: f32| Property::Float(value.to_bits());
    let text = |s: &str| Property::Text(Some(s.to_owned()));
    let initial = Fields::from([
        (-65536, text("Pre Delay")),
        (-65535, scalar(1.)),
        (-65534, scalar(999.)),
        (-65533, scalar(1.)),
        (-65526, text("pdly-obj")),
        (-65520, Property::Integer(42)),
        (0, scalar(999.)),
        (1, scalar(1.)),
        (2, Property::Integer(0)),
        (3, text("999 ms")),
        (4, Property::Integer(0)),
    ]);
    let mut observed = initial.clone();
    observed.extend([
        (0, scalar(998.)),
        (1, scalar(0.99)),
        (2, Property::Integer(22)),
        (3, text("998 ms")),
    ]);
    assert!(check_target(PRE_DELAY, &mut initial.clone(), &mut observed.clone(), 998.).is_err());
    let allowed = |at, mut prior: Fields, mut after: Fields| {
        stopped_delay_fields(at, &mut prior, &mut after).is_ok() && prior == after
    };
    assert!(allowed(PRE_DELAY, initial.clone(), observed.clone()));
    assert!(!allowed([0, 6, 5], initial.clone(), observed.clone()));
    assert!(!allowed(PRE_DELAY, observed.clone(), initial.clone()));
    for (key, value) in [
        (-65526, text("different-obj")),
        (-65533, scalar(0.1)),
        (0, scalar(997.)),
        (1, scalar(1.)),
        (2, Property::Integer(0)),
        (2, Property::Integer(21)),
        (3, text("998 s")),
        (4, Property::Integer(1)),
        (5, Property::Integer(0)),
    ] {
        let mut bad = observed.clone();
        bad.insert(key, value);
        assert!(!allowed(PRE_DELAY, initial.clone(), bad));
    }
    Ok(())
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
            (6, 18, "choice", 0., 0, 3),
            (6, 35, "choice", 30., 0, 3),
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
        ([0, 6, 2], 1.5, "choice"),
        ([0, 6, 2], 31., "choice"),
        ([0, 6, 2], -1., "choice"),
        ([0, 4, 2], 1., "choice"),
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
fn copied_sound_checks_every_property_despite_different_slot_identity_and_marker() -> Result<()> {
    let accepted = room(14., Some(1), Some(20))?;
    let mut copy = room(14., None, Some(20))?;
    let s = Snapshot::read(&copy)?;
    let payload = s.b.payload(WORKING)?;
    let slot = s.b.field_pos(payload, 1, 4)?.unwrap();
    let meta = s.b.required(s.program, 0)?;
    let id = s.b.required(meta, 0)?;
    copy[slot..slot + 4].copy_from_slice(&2u32.to_le_bytes());
    copy[id + 4] ^= 1;
    same_controls(&accepted, &copy)?;
    assert!(same(&accepted, &copy).is_err());
    for other in [room(14., None, Some(21))?, room(15., None, Some(20))?] {
        assert!(same_controls(&accepted, &other).is_err());
    }
    let s = Snapshot::read(&copy)?;
    let row = s.controls()?[&[0, 6, 0]];
    for prop in s.b.tables(row, 3, 128)? {
        let key = s.b.uint(prop, 0)?;
        if !matches!(key, 1 | 2) {
            continue;
        }
        let cell = s.b.required(prop, 2)?;
        let pos = if key == 1 {
            s.b.field_pos(cell, 0, 4)?.unwrap()
        } else {
            s.b.required(cell, 0)? + 4
        };
        let mut altered = copy.clone();
        altered[pos] ^= 1;
        assert!(same_controls(&accepted, &altered).is_err());
    }
    Ok(())
}

#[test]
fn recall_inspection_keeps_a_repeated_knob_label_strict() -> Result<()> {
    let data = room(55., None, None)?;
    let snapshot = Snapshot::read(&data)?;
    let at = [0, 6, 0];
    let mut start = fields(&snapshot.b, snapshot.controls()?[&at])?;
    start.insert(3, Property::Text(Some("Mix".into())));
    let mut recalled = start.clone();
    recalled.insert(0, Property::Float(55_f32.next_up().to_bits()));
    let report = recall_knob(at, &start, &recalled)?;
    assert_eq!(report["changes"].as_array().unwrap().len(), 1);
    assert_eq!(report["changes"][0]["property"], 0);
    recalled.insert(3, Property::Text(Some("Other".into())));
    assert!(recall_knob(at, &start, &recalled).is_err());
    start.insert(3, Property::Text(Some("Other".into())));
    assert!(recall_knob(at, &start, &recalled).is_err());
    Ok(())
}

#[test]
fn failed_recall_reports_only_typed_unmapped_knobs_and_never_becomes_a_match() -> Result<()> {
    use serde_json::json;
    let accepted = room(14., Some(1), None)?;
    let copy = room(16., None, None)?;
    assert!(same_controls(&accepted, &copy).is_err());
    let changes = recall_differences(&accepted, &copy)?;
    assert_eq!(
        changes,
        [
            json!({"address":[0,6,0],"control":"Mix","object":"tjknobs-knob10","changes":[
                {"property":0,"before":14.0,"after":16.0},
                {"property":1,"before":14./128.,"after":16./128.},
                {"property":2,"before":" 14","after":" 16"}
            ]})
        ]
    );
    let signed = recall_differences(&room(-0., Some(1), None)?, &room(0., None, None)?)?;
    let scalar = &signed[0]["changes"][0];
    assert!(scalar["before"].as_f64().unwrap().is_sign_negative());
    assert!(scalar["after"].as_f64().unwrap().is_sign_positive());
    for (a, b) in [
        (accepted.clone(), room(14., None, None)?),
        (accepted.clone(), room(16., None, Some(11))?),
        (room(14., Some(1), Some(11))?, room(16., None, Some(11))?),
    ] {
        assert!(recall_differences(&a, &b).is_err());
    }
    let s = Snapshot::read(&copy)?;
    let controls = s.controls()?;
    let mix = controls[&[0, 6, 0]];
    let word = |t, index| s.b.field_pos(t, index, 4).map(|p| p.unwrap());
    let prop = |row, key: i32| -> Result<usize> {
        let p =
            s.b.tables(row, 3, 128)?
                .into_iter()
                .find(|&p| s.b.uint(p, 0).ok() == Some(key as u32))
                .unwrap();
        word(s.b.required(p, 2)?, 0)
    };
    // A second unassigned knob is reported separately in address order.
    // Replacing a controller target invalidates the entire inspection.
    let size = prop(controls[&[0, 6, 2]], 0)?;
    let mut other = copy.clone();
    other[size..size + 4].copy_from_slice(&23.5f32.to_le_bytes());
    let both = recall_differences(&accepted, &other)?;
    assert_eq!(both.len(), 2);
    assert_eq!(both[0], changes[0]);
    assert_eq!(both[1]["address"], json!([0, 6, 2]));
    let side =
        s.b.tables(s.program, 2, 6)?
            .into_iter()
            .find_map(|target| s.b.field_pos(target, 2, 1).unwrap())
            .unwrap();
    other[side] ^= 1;
    assert!(recall_differences(&accepted, &other).is_err());
    for (offset, value) in [
        (prop(mix, 0)?, f32::NAN.to_bits()),
        (prop(mix, 1)?, f32::INFINITY.to_bits()),
        (prop(mix, -65532)?, 23f32.to_bits()),
        (prop(controls[&[0, 4, 0]], 0)?, 11f32.to_bits()),
        (word(mix, 2)?, 27),
    ] {
        let mut bad = copy.clone();
        bad[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        assert!(recall_differences(&accepted, &bad).is_err());
        assert!(recall_differences(&bad, &accepted).is_err());
    }
    Ok(())
}

#[test]
fn failed_recall_can_isolate_one_dormant_subdivision_without_a_scalar_change() -> Result<()> {
    use serde_json::json;

    // Give the synthetic display knob a linked layout, reusing two optional
    // declarations for the mode and subdivision. Keep the display unchanged.
    let mut original = room(14., Some(1), None)?;
    let s = Snapshot::read(&original)?;
    let at = [0, 6, 0];
    let row = s.controls()?[&at];
    let mut linked = original.clone();
    let mut subdivision = 0;
    let mut sync = 0;
    for p in s.b.tables(row, 3, 128)? {
        let key = s.b.field_pos(p, 0, 4)?.unwrap();
        let ty = s.b.field_pos(p, 1, 1)?.unwrap();
        let cell = s.b.required(p, 2)?;
        let pos = s.b.field_pos(cell, 0, 4)?.unwrap();
        match s.b.uint(p, 0)? as i32 {
            -65526 => {
                let obj = s.b.required(cell, 0)? + 4;
                linked[obj..obj + 14].copy_from_slice(b"room-delay-obj");
            }
            -65520 => linked[pos..pos + 4].copy_from_slice(&42_u32.to_le_bytes()),
            -65531 => {
                subdivision = pos;
                linked[key..key + 4].copy_from_slice(&2_u32.to_le_bytes());
                linked[ty] = 3;
                linked[pos..pos + 4].copy_from_slice(&9_u32.to_le_bytes());
            }
            -65532 => {
                sync = pos;
                linked[key..key + 4].copy_from_slice(&4_u32.to_le_bytes());
                linked[ty] = 3;
                linked[pos..pos + 4].fill(0);
            }
            2 => linked[key..key + 4].copy_from_slice(&3_u32.to_le_bytes()),
            _ => {}
        }
    }
    assert!(subdivision > 0 && sync > 0);
    original = linked.clone();
    linked[subdivision..subdivision + 4].copy_from_slice(&7_u32.to_le_bytes());
    assert!(same_controls(&original, &linked).is_err());
    assert!(manual_changes(&original, &linked).is_err());
    assert!(changed(&original, &linked, at, 14.).is_err());
    assert_eq!(
        recall_differences(&original, &linked)?,
        [
            json!({"address":at,"control":"Mix","object":"room-delay-obj",
            "tempo_sync":false, "changes":[{"property":2,"before":9,"after":7}]})
        ]
    );
    linked[sync] = 1;
    assert!(recall_differences(&original, &linked).is_err());
    linked[sync] = 0;
    linked[subdivision] = 32;
    assert!(recall_differences(&original, &linked).is_err());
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

#[test]
fn measured_time_requires_the_normalized_axis_and_preserves_the_subdivision() -> Result<()> {
    let scalar = |v: f32| Property::Float(v.to_bits());
    let text = |v: &str| Property::Text(Some(v.into()));
    let at = [0, 6, 2];
    let sample = |value: f32, position: f32, display: &str| {
        Fields::from([
            (-65536, text("Time")),
            (-65526, text("delay-obj")),
            (-65520, Property::Integer(42)),
            (-65535, scalar(1.)),
            (-65534, scalar(100.)),
            (-65533, scalar(1.)),
            (-65522, scalar(0.)),
            (-65521, scalar(1.)),
            (0, scalar(value)),
            (1, scalar(position)),
            (2, Property::Integer(7)),
            (3, text(display)),
            (4, Property::Integer(0)),
        ])
    };
    let start = sample(15., 0.5, "15 ms");
    let stop = sample(13., 0.46875, "13 ms");
    let compare =
        |mut a: Fields, mut b: Fields| time_position(at, &mut a, &mut b).is_ok() && a == b;
    assert!(compare(start.clone(), stop.clone()));
    assert!(compare(stop.clone(), start.clone()));
    // A time can move below the precision of the display. The unchanged
    // label is acceptable only for observing a pending point or its return.
    let rounded = sample(14.99, 0.499, "15 ms");
    assert!(compare(start.clone(), rounded.clone()));
    assert!(compare(rounded, start.clone()));
    assert!(check_target(at, &mut start.clone(), &mut stop.clone(), 13.).is_err());
    for (key, value) in [
        (2, Property::Integer(8)),
        (4, Property::Integer(1)),
        (5, Property::Integer(0)),
        (0, scalar(15.)),
        (1, scalar(0.5)),
        (3, text("bad\nlabel")),
        (-65521, scalar(2.)),
        (-65522, Property::Integer(0)),
        (-65526, text("other-obj")),
    ] {
        let mut bad = stop.clone();
        bad.insert(key, value);
        assert!(!compare(start.clone(), bad));
    }
    for key in [2, 4, -65521, -65522] {
        let mut bad = start.clone();
        bad.remove(&key);
        assert!(!compare(bad, stop.clone()));
    }
    Ok(())
}

impl Sample {
    pub(in crate::h90) fn timing_point(
        at: Address,
        label: &str,
        key: &str,
        value: f32,
        position: f32,
        subdivision: u32,
    ) -> Result<Self> {
        Self::timing_point_with_max(at, label, key, value, position, subdivision, 10.)
    }

    pub(in crate::h90) fn timing_point_with_max(
        at: Address,
        label: &str,
        key: &str,
        value: f32,
        position: f32,
        subdivision: u32,
        max: f32,
    ) -> Result<Self> {
        let scalar = |v: f32| Property::Float(v.to_bits());
        let text = |s: &str| Property::Text(Some(s.into()));
        Self::read(
            at,
            &Fields::from([
                (-65536, text(label)),
                (-65526, text(key)),
                (-65520, Property::Integer(42)),
                (-65535, scalar(1.)),
                (-65534, scalar(max)),
                (-65533, scalar(1.)),
                (-65522, scalar(0.)),
                (-65521, scalar(1.)),
                (0, scalar(value)),
                (1, scalar(position)),
                (2, Property::Integer(subdivision)),
                (3, text(&format!("{value}"))),
                (4, Property::Integer(0)),
            ]),
        )
    }
}

impl Sample {
    pub(in crate::h90) fn grid_sample(
        at: Address,
        label: &str,
        grid: &crate::h90::profile::ObjectGrid,
        value: f32,
        position: f32,
        display: &str,
    ) -> Result<Self> {
        let text = |s: &str| Property::Text(Some(s.into()));
        let num = |v: f32| Property::Float(v.to_bits());
        Self::read(
            at,
            &BTreeMap::from([
                (-65536, text(label)),
                (-65535, num(0.)),
                (-65534, num(grid.maximum.into())),
                (-65533, num(1. / f32::from(grid.ticks))),
                (-65532, num(0.)),
                (-65531, text(grid.key)),
                (-65530, text("%s %+3.0f%%")),
                (-65529, text(grid.labels)),
                (-65526, text(&format!("{}-obj", grid.key))),
                (-65522, num(0.)),
                (-65521, num(1.)),
                (-65520, Property::Integer(31)),
                (-65518, Property::Integer(3)),
                (-65515, text(grid.section)),
                (-65514, Property::Integer(3)),
                (0, num(value)),
                (1, num(position)),
                (2, text(display)),
                (3, text(label)),
            ]),
        )
    }
}

#[test]
fn object_grid_requires_the_exact_list_titles_and_typed_metadata() -> Result<()> {
    let rule = crate::h90::profile::LIVE
        .position_rule("PolySynth", 21, "Play Style")
        .unwrap();
    let grid = rule.object_grid.as_ref().unwrap();
    let sample = Sample::grid_sample([0, 6, 21], rule.label, grid, 0., 0., "Poly")?;
    assert!(sample.object_grid_metadata(grid, rule.label));
    for (key, bad) in [
        (-65529, "Hybrid,Poly,Mono"),
        (-65515, "Effect"),
        (-65530, "%.1f"),
        (-65531, "Other"),
        (-65526, "Other-obj"),
        (-65536, "Play Style "),
        (3, "Play Style "),
        (2, "Poly "),
        (2, "Unknown"),
    ] {
        let mut altered = sample.clone();
        altered
            .properties
            .insert(key, Property::Text(Some(bad.into())));
        assert!(!altered.object_grid_metadata(grid, rule.label), "{key}");
    }
    for key in [
        -65535, -65534, -65533, -65532, -65522, -65521, -65520, -65518, -65514, 4,
    ] {
        let mut altered = sample.clone();
        altered.properties.insert(key, Property::Integer(9));
        assert!(!altered.object_grid_metadata(grid, rule.label), "{key}");
    }
    Ok(())
}

impl Sample {
    pub(in crate::h90) fn legacy_grid_point(
        at: Address,
        label: &str,
        object: &str,
        max: f32,
        resolution: f32,
        value: f32,
        position: f32,
    ) -> Result<Self> {
        let mut fields = Self::measured_point(at, label, object, 3., 0.5)?.properties;
        fields.insert(2, Property::Text(Some(value.to_string())));
        for (key, n) in [
            (-65535, 0f32),
            (-65534, max),
            (-65533, resolution),
            (-65532, 0.),
            (0, value),
            (1, position),
        ] {
            fields.insert(key, Property::Float(n.to_bits()));
        }
        Self::read(at, &fields)
    }

    pub(in crate::h90) fn measured_point(
        at: Address,
        label: &str,
        key: &str,
        value: f32,
        position: f32,
    ) -> Result<Self> {
        let mut fields = Self::timing_point(at, label, key, value, position, 0)?.properties;
        fields.insert(-65520, Property::Integer(31));
        fields.insert(2, Property::Text(Some(value.to_string())));
        fields.remove(&3);
        fields.remove(&4);
        if key.starts_with("tjknobs-knob") {
            fields.extend([
                (-65532, Property::Float(3f32.to_bits())),
                (-65531, Property::Text(Some("Raw".into()))),
                (-65518, Property::Integer(2)),
                (-65515, Property::Text(Some("Effect".into()))),
                (-65514, Property::Integer(1)),
                (3, Property::Text(Some(label.into()))),
            ]);
        }
        Self::read(at, &fields)
    }
}
