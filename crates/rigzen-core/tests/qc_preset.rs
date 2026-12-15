//! Synthetic protobuf fixtures built without the reader's message types.
use rigzen_core::{
    Rig,
    qc::{self, catalog::range},
};
use serde_json::json;

fn varint(mut n: u32) -> Vec<u8> {
    let mut result = Vec::new();
    while n >= 128 {
        result.push((n & 127) as u8 | 128);
        n >>= 7;
    }
    result.push(n as u8);
    result
}
fn value(field: u32, n: u32) -> Vec<u8> {
    [varint(field << 3), varint(n)].concat()
}
fn bytes(field: u32, data: &[u8]) -> Vec<u8> {
    [
        varint((field << 3) | 2),
        varint(data.len() as u32),
        data.to_vec(),
    ]
    .concat()
}

fn example(gain: f32, count: usize) -> Vec<u8> {
    let mut preset = bytes(2, b"Example");
    preset.extend(value(7, 6));
    preset.extend(bytes(9, b"private-test-id"));
    for i in 0..8 {
        preset.extend(bytes(15, &[b'A' + i]))
    }
    for row in 0..4 {
        let mut chain = value(1, 1);
        let mut bypass = vec![];
        for column in 0..8 {
            let mut block = vec![];
            let mut flags = vec![];
            if (row, column) == (3, 6) {
                block.extend(value(1, 16005));
                let mut param = value(4, 1);
                for i in 0..count {
                    let mut scalar = vec![0x15]; // field 2, fixed32
                    let n = if i == 7 { gain } else { 0.5 };
                    scalar.extend(n.to_le_bytes());
                    param.extend(bytes(5, &scalar));
                    flags.extend(bytes(1, &value(1, u32::from(i == 5))));
                }
                block.extend(bytes(2, &param));
            }
            chain.extend(bytes(5, &block));
            bypass.extend(bytes(1, &flags));
        }
        if row == 2 {
            let mut lane = value(1, 90001);
            lane.extend(bytes(2, &bytes(5, &bytes(3, b"unknown-selector"))));
            lane.extend(bytes(2, &bytes(5, &value(1, 0))));
            chain.extend(bytes(8, &lane));
        }
        preset.extend(bytes(11, &chain));
        preset.extend(bytes(18, &bypass));
    }
    for tag in [16, 17, 33] {
        preset.extend(bytes(tag, &[]));
        let midi = [value(1, 3), value(2, 5), value(3, u32::MAX), value(5, tag)].concat();
        preset.extend(bytes(tag, &midi));
    }
    preset
}

#[test]
fn binary_reader_retains_positions_typed_zeros_and_midi_sentinels() {
    let rig = Rig::inspect(Some(&example(0.6019026, 8)), None).unwrap();
    let p = rig.qc.as_ref().unwrap();
    assert_eq!(p.firmware, None);
    assert_eq!(p.active_scene, None);
    assert_eq!(p.default_scene, 'G');
    assert_eq!(p.scene_controls["R4C7.bypass"][5], true);
    assert_eq!(p.model_names["R4C7"], "Gain");
    assert!(!p.model_names.contains_key("R3.mixer[0]"));
    assert_eq!(
        p.static_controls["R3.mixer[0].param[0]"][0],
        json!({"string_value":"unknown-selector"})
    );
    assert_eq!(
        p.static_controls["R3.mixer[0].param[1]"][0],
        json!({"int_value":0})
    );
    for (name, id) in [
        ("midi_messages", 16),
        ("midi_messages_general", 17),
        ("midi_messages_general_v2", 33),
    ] {
        let messages = &p.midi[name];
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].kind, 0);
        assert_eq!(messages[1].channel, 5);
        assert_eq!(messages[1].param1, u32::MAX);
        assert_eq!(messages[1].param3, id);
    }
    let cmp = rig.compare("A", "H").unwrap();
    assert_eq!(cmp.changes.len(), 1);
    let ch = &cmp.changes[0];
    assert_eq!(ch.address, "R4C7.param[0]");
    assert_eq!(ch.name, Some("LEVEL"));
    assert_eq!(ch.unit, Some("dB"));
    assert!((ch.after_display.unwrap() - 3.).abs() < 0.001);
    assert!(
        !serde_json::to_string(p)
            .unwrap()
            .contains("private-test-id")
    );
}

#[test]
fn rejects_truncation_nonfinite_values_and_invalid_shapes() {
    let mut damaged = example(0.5, 8);
    damaged.pop();
    assert!(qc::parse_binary(&damaged).is_err());
    for bad in [
        example(f32::NAN, 8),
        example(f32::INFINITY, 8),
        example(0.5, 7),
        example(0.5, 9),
    ] {
        assert!(qc::parse_binary(&bad).is_err());
    }
    assert!(qc::parse_binary(&vec![0; 256 * 1024 + 1]).is_err());
}

#[test]
fn ranges_distinguish_knobs_cab_travel_and_skewed_outputs() {
    for (id, index, display, normalized) in [
        (1181, 0, 5.5, 0.5),
        (1183, 3, 5.5, 0.55),
        (12033, 4, 3.5, 0.35),
        (12079, 4, 0.35, 0.35),
        (12079, 18, 0., 0.559523155635),
        (16005, 0, 3., 0.601902595367),
        (4003, 1, 103., 0.192994433334),
        (4003, 3, 5317., 0.671475771254),
    ] {
        let r = range(id, index).unwrap();
        assert!((r.display(normalized).unwrap() - display).abs() < 1e-6);
        assert!((r.normalize(display).unwrap() - normalized).abs() < 1e-9);
        assert!(r.display(-0.01).is_none());
        assert!(r.normalize(r.max + 0.01).is_none());
        assert!(r.normalize(f64::NAN).is_none());
    }
    // No invented mic gain / loop trim, ordinal or switch scaling.
    for (id, index) in [
        (12079, 2),
        (12081, 10),
        (13008, 0),
        (4003, 2),
        (1181, 1),
        (40000, 1),
    ] {
        assert!(range(id, index).is_none());
    }
}

#[test]
fn an_absent_default_scene_is_not_evidence_of_scene_a() {
    let mut preset = example(0.5, 8);
    let start = bytes(2, b"Example").len();
    preset.drain(start..start + value(7, 6).len());
    assert!(qc::parse(&preset).is_err());
}
