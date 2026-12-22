//! Synthetic working messages for each registered effect layout.
//! Tests change working fields without changing the saved program.
use super::*;
use crate::h90::{
    comparison::{self, Comparison, Performance},
    models::BOOK,
    parse_native,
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

// Test expectations deliberately do not consult the write registry.
fn knob_display(key: &str, n: f32) -> Option<(&'static str, f32, f32, f32, String)> {
    let label = match key {
        "mmix" | "mmis" => "Mix",
        "size" => "Size",
        "diff" => "Diffusion",
        "lolv" => "Low Level",
        "mod_" => "Mod Level",
        "tnsn" => "Tension",
        "ldmp" => "Low Damp",
        "hdmp" => "High Damp",
        "reso" => "Resonance",
        "tint" => "Trem Inten",
        "tone" => "Tone",
        "dmod" => "Depth Mod",
        "smod" => "Speed Mod",
        _ => return None,
    };
    let min = if key == "lolv" { -100. } else { 0. };
    let max = if matches!(key, "tone" | "dmod" | "smod") {
        99.
    } else {
        100.
    };
    let text = match key {
        "tone" => format!("{n:2.0}"),
        "tint" => format!("{n:3.0} "),
        _ => format!("{n:3.0}"),
    };
    // Arbitrary tapers. The writer must never send a computed position.
    let pos = match key {
        // Endpoint readback for an interrupted legacy Mix adjustment.
        "mmix" if n == 100_f32.next_up() => 1.,
        "ldmp" | "hdmp" => 1. - n / 128.,
        "lolv" => (n + 100.) / 256.,
        "mod_" => (n / 128.).powi(2),
        _ => n / 128.,
    };
    Some((label, min, max, pos, text))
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
    if let Some(label) = match key {
        Some("spring type") => Some("Spring Type"),
        Some("tremolo") => Some("Tremolo"),
        _ => None,
    } {
        props.push(prop(w, -65536, 2, 0, Some(label)));
    }
    if ty == 1
        && let Some((label, min, max, pos, text)) =
            key.and_then(|k| knob_display(k, f32::from_bits(value)))
    {
        props.push(prop(w, 1, 1, pos.to_bits(), None));
        props.push(prop(w, 2, 2, 0, Some(&text)));
        props.push(prop(w, -65536, 2, 0, Some(label)));
        props.push(prop(w, -65535, 1, min.to_bits(), None));
        props.push(prop(w, -65534, 1, max.to_bits(), None));
        props.push(prop(w, -65532, 1, 32f32.to_bits(), None));
        props.push(prop(w, -65520, 3, 31, None));
    }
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

// A complete synthetic inventory makes the working edit tests exercise
// actual frame parsing, native references, aliases and all saved files.
pub(in crate::h90) fn working_example<'a>(
    list: &str,
    entries: impl Iterator<Item = (&'a Ids, &'a str)>,
    saved: &[u8],
    marker: Option<u8>,
    mix: Option<f32>,
) -> Result<Vec<u8>> {
    let override_mix = mix.map(|v| ([0, 6, 0], v));
    working_values(list, entries, saved, marker, override_mix.as_slice())
}
pub(in crate::h90) fn working_values<'a>(
    list: &str,
    entries: impl Iterator<Item = (&'a Ids, &'a str)>,
    saved: &[u8],
    marker: Option<u8>,
    values: &[([u32; 3], f32)],
) -> Result<Vec<u8>> {
    working_recall(list, entries, saved, 99, marker, values, |_| {})
}
pub(in crate::h90) fn working_recall<'a>(
    list: &str,
    entries: impl Iterator<Item = (&'a Ids, &'a str)>,
    saved: &[u8],
    slot: u8,
    marker: Option<u8>,
    values: &[([u32; 3], f32)],
    edit: impl FnOnce(&mut Definition),
) -> Result<Vec<u8>> {
    let mut w = Writer::default();
    let parent = w.text(list);
    let title = w.text("Rehearsal");
    let mut rows = vec![];
    for (i, (ids, name)) in entries.enumerate() {
        let program = w.text(&ids.program);
        let name = w.text(name);
        let a = w.text(&ids.references[0]);
        let b = w.text(&ids.references[1]);
        let mut body = vec![0; 20];
        body.extend((i as u32).to_le_bytes());
        rows.push(w.table(
            &[4, 8, 12, 16, 20, 24],
            body,
            &[(4, program), (8, name), (12, a), (16, b), (20, parent)],
        ));
    }
    let vector = w.pointers(&rows);
    let table = w.table(
        &[4, 8, 0, 12],
        vec![0; 12],
        &[(4, parent), (8, title), (12, vector)],
    );
    let envelope = w.table(&[4], vec![0; 4], &[(4, table)]);
    let root = w.table(&[7, 8], vec![0, 0, 0, 0x28, 0, 0, 0, 0], &[(8, envelope)]);
    let offset = w.reversed.len() + 4 - root;
    w.push(&(offset as u32).to_le_bytes());
    w.reversed.reverse();
    let mut snapshot = sysex::wire::frame_body(1, 0x28, w.reversed);
    snapshot.extend(working_frame(saved, slot, marker, values, edit, None)?);
    Ok(snapshot)
}

fn frame(saved: &[u8], slot: u8, edit: impl FnOnce(&mut Definition)) -> Result<Vec<u8>> {
    working_frame(saved, slot, None, &[], edit, None)
}

fn working_frame(
    saved: &[u8],
    slot: u8,
    marker: Option<u8>,
    values: &[([u32; 3], f32)],
    edit: impl FnOnce(&mut Definition),
    timing: Option<&TimingSample>,
) -> Result<Vec<u8>> {
    let (ids, codes) = Ids::read(saved)?;
    let hall = (codes == [6160654, 0])
        .then(|| NativeProgram::decode(saved))
        .transpose()?;
    let mut d = if let Some(p) = &hall {
        let side = |e: &Effect| Side {
            label: e.label.clone(),
            properties: e.properties.clone(),
            algorithm: None,
        };
        Definition {
            name: p.name.clone(),
            routing: p.routing.clone(),
            program: p.program.clone(),
            targets: p.targets.clone(),
            a: side(&p.effects[0]),
            b: side(&p.effects[1]),
        }
    } else {
        Definition::read(saved).or_else(|_| Definition::reference(saved, codes))?
    };
    edit(&mut d);
    let mut w = Writer::default();
    let meta = if let Some(p) = &hall {
        w.program_metadata(
            &d.name,
            &d.routing,
            p.effects.each_ref().map(|e| (e.label.as_str(), e.code)),
            &ids,
        )?
    } else {
        w.metadata(&d, &ids)?
    };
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
    if let Some(p) = hall {
        let fields = crate::h90::Buffer::algorithm(p.effects[0].payload.as_deref().unwrap())?;
        let keys = [
            "mmix", "dcay", "size", "ldcy", "hdcy", "pdly", "lolv", "mdlv", "hilv", "mod_",
        ];
        for (i, (key, knob)) in keys
            .into_iter()
            .zip([10, 9, 8, 1, 2, 7, 6, 4, 5, 3])
            .enumerate()
        {
            let address = [0, 6, i as u32];
            let object = format!("tjknobs-knob{knob}");
            let saved = fields[key].as_f64().unwrap() as f32;
            let value = values
                .iter()
                .find(|(a, _)| *a == address)
                .map_or(saved, |(_, v)| *v);
            let mapping = p.effects[0]
                .assignments
                .iter()
                .find(|a| a.target == object)
                .map(|a| {
                    let mut bytes = [0; 36];
                    bytes[..4].copy_from_slice(&a.kind.to_le_bytes());
                    bytes[4..].copy_from_slice(&a.data);
                    bytes
                });
            rows.push(control(
                &mut w,
                address,
                &object,
                Some(key),
                PropertyValue::Float(value),
                mapping.as_ref(),
            ));
        }
    }
    for (bank, side) in [&d.a, &d.b].into_iter().enumerate() {
        let Some(alg) = &side.algorithm else { continue };
        let props = alg.payload()?;
        let model = BOOK.code(alg.code).unwrap();
        let controls: &[u8] = match model.name {
            "Room" => &[10, 9, 8, 7, 1, 2, 6, 5, 4, 3],
            "Spring" => &[10, 9, 8, 7, 0, 3, 6, 5, 4, 0, 1, 2],
            "Rotary" => &[10, 9, 6, 8, 7, 5, 1, 2, 3, 4],
            _ => panic!("unknown synthetic effect"),
        };
        assert_eq!(model.controls.len(), controls.len());
        for (i, (field, &knob)) in model.controls.iter().zip(controls).enumerate() {
            if let Some(sample) = timing.filter(|v| v.at == [bank as u32, 6, i as u32]) {
                rows.push(sample.control(&mut w));
                continue;
            }
            let object = if knob == 0 {
                format!("{}-switch", field.key)
            } else {
                format!("tjknobs-knob{knob}")
            };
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
            let saved = props[field.key].as_f64().unwrap() as f32;
            let (key, v) = if let Some([tag, _]) = field.working_switch {
                (tag, PropertyValue::Integer(saved as u32))
            } else {
                let value = values
                    .iter()
                    .find(|(at, _)| *at == [bank as u32, 6, i as u32])
                    .map_or(saved, |(_, v)| *v);
                (field.key, PropertyValue::Float(value))
            };
            rows.push(control(
                &mut w,
                [bank as u32, 6, i as u32],
                &object,
                Some(key),
                v,
                mapping.as_ref(),
            ));
        }
    }
    rows.reverse();
    let controls = w.pointers(&rows);
    let t1 = w.targets(&d.targets[0], false)?;
    let t2 = w.targets(&d.targets[1], true)?;
    let inner = if let Some(marker) = marker {
        let mut body = vec![0; 20];
        body[3] = marker;
        w.table(
            &[8, 12, 16, 20, 7],
            body,
            &[(8, meta), (12, controls), (16, t1), (20, t2)],
        )
    } else {
        w.table(
            &[4, 8, 12, 16],
            vec![0; 16],
            &[(4, meta), (8, controls), (12, t1), (16, t2)],
        )
    };
    let mut body = vec![0; 8];
    body[4] = slot - 1;
    let payload = w.table(&[4, 8], body, &[(4, inner)]);
    let top = w.table(&[7, 8], vec![0, 0, 0, 0x15, 0, 0, 0, 0], &[(8, payload)]);
    let delta = w.reversed.len() + 4 - top;
    w.push(&(delta as u32).to_le_bytes());
    w.reversed.reverse();
    Ok(sysex::wire::frame_body(1, 0x15, w.reversed))
}

/// A synthetic unsynced timing widget. Supply each observed property
/// separately so the fixture assumes no scalar-to-position conversion.
#[derive(Clone, Copy)]
pub(in crate::h90) struct TimingSample {
    pub at: [u32; 3],
    pub value: f32,
    pub position: f32,
    pub display: &'static str,
    pub subdivision: u32,
}

impl TimingSample {
    fn field(&self, w: &mut Writer, k: i32) -> usize {
        match k {
            0 => prop(w, 0, 1, self.value.to_bits(), None),
            1 => prop(w, 1, 1, self.position.to_bits(), None),
            2 => prop(w, 2, 3, self.subdivision, None),
            3 => prop(w, 3, 2, 0, Some(self.display)),
            4 => prop(w, 4, 3, 0, None),
            _ => panic!("unknown synthetic timing property"),
        }
    }

    fn control(&self, w: &mut Writer) -> usize {
        let mut props = vec![
            prop(w, -65526, 2, 0, Some("timing-obj")),
            prop(w, -65536, 2, 0, Some("Time")),
            prop(w, -65535, 1, 1f32.to_bits(), None),
            prop(w, -65534, 1, 100f32.to_bits(), None),
            prop(w, -65533, 1, 0.01f32.to_bits(), None),
            prop(w, -65522, 1, 0, None),
            prop(w, -65521, 1, 1f32.to_bits(), None),
            prop(w, -65520, 3, 42, None),
        ];
        props.extend((0..=4).map(|k| self.field(w, k)));
        let all = w.pointers(&props);
        let mut body = vec![0; 16];
        body[0] = self.at[0] as u8;
        body[1] = self.at[1] as u8;
        body[4..8].copy_from_slice(&self.at[2].to_le_bytes());
        w.table(&[4, 5, 8, 12, 0], body, &[(12, all)])
    }

    pub(in crate::h90) fn snapshot(
        &self,
        original: &[u8],
        saved: &[u8],
        slot: u8,
        marker: Option<u8>,
        changes: &[([u32; 3], f32)],
    ) -> Result<Vec<u8>> {
        let mut bytes = original
            .split_inclusive(|b| *b == 0xf7)
            .next()
            .unwrap()
            .to_vec();
        bytes.extend(working_frame(
            saved,
            slot,
            marker,
            changes,
            |_| {},
            Some(self),
        )?);
        Ok(bytes)
    }

    pub(in crate::h90) fn events(&self, id: &str, slot: u8, keys: &[i32]) -> Vec<u8> {
        let mut w = Writer::default();
        let props = keys
            .iter()
            .map(|&k| self.field(&mut w, k))
            .collect::<Vec<_>>();
        notifications(w, id, slot, self.at, &props, false)
    }
}

// Construct notifications from synthetic typed controls. No wire capture.
/// Simulate two independent post-edit notifications, including one
/// unrelated program row. The readback comes from working_frame.
pub(in crate::h90) fn mix_events(id: &str, slot: u8, amount: u8) -> Vec<u8> {
    knob_events(id, slot, [0, 6, 0], "mmix", amount)
}
pub(in crate::h90) fn knob_events(
    id: &str,
    slot: u8,
    at: [u32; 3],
    key: &str,
    amount: u8,
) -> Vec<u8> {
    let n = f32::from(amount);
    let (_, _, _, position, display) = knob_display(key, n).unwrap();
    let mut w = Writer::default();
    let props = [
        prop(&mut w, 0, 1, n.to_bits(), None),
        prop(&mut w, 1, 1, position.to_bits(), None),
        prop(&mut w, 2, 2, 0, Some(&display)),
    ];
    notifications(w, id, slot, at, &props, true)
}

fn notifications(
    mut w: Writer,
    id: &str,
    slot: u8,
    at: [u32; 3],
    props: &[usize],
    with_program_row: bool,
) -> Vec<u8> {
    fn packet(mut w: Writer, kind: u8, payload: usize) -> Vec<u8> {
        let root = w.table(&[7, 8], vec![0, 0, 0, kind, 0, 0, 0, 0], &[(8, payload)]);
        let delta = w.reversed.len() + 4 - root;
        w.push(&(delta as u32).to_le_bytes());
        w.reversed.reverse();
        sysex::wire::frame_body(1, kind, w.reversed)
    }
    let fields = w.pointers(props);
    let mut body = vec![0u8; 12];
    body[0] = at[0] as u8;
    body[1] = at[1] as u8;
    body[4..8].copy_from_slice(&at[2].to_le_bytes());
    let row = w.table(&[4, 5, 8, 12], body, &[(12, fields)]);
    let vector = if with_program_row {
        let other = control(
            &mut w,
            [0, 0, 4],
            "routing_option-obj",
            None,
            PropertyValue::Integer(0),
            None,
        );
        w.pointers(&[other, row])
    } else {
        w.pointers(&[row])
    };
    let inner = w.table(&[4], vec![0; 4], &[(4, vector)]);
    let payload = w.table(&[4], vec![0; 4], &[(4, inner)]);
    let mut events = packet(w, 0x19, payload);
    let mut w = Writer::default();
    let program = w.text(id);
    let mut payload = vec![0; 8];
    payload[4] = slot - 1;
    let payload = w.table(&[4, 8], payload, &[(4, program)]);
    events.extend(packet(w, 0x34, payload));
    events
}

pub(in crate::h90) fn tempo_event(tempo: f32, field: u32) -> Vec<u8> {
    let mut w = Writer::default();
    let scalar = w.table(&[4], tempo.to_bits().to_le_bytes().to_vec(), &[]);
    let property = w.table(&[0, 7, 8], vec![0, 0, 0, 1, 0, 0, 0, 0], &[(8, scalar)]);
    let props = w.pointers(&[property]);
    let mut fields = vec![0; 12];
    fields[3] = 7;
    fields[4..8].copy_from_slice(&field.to_le_bytes());
    let row = w.table(&[0, 7, 8, 12], fields, &[(12, props)]);
    let rows = w.pointers(&[row]);
    let inner = w.table(&[4], vec![0; 4], &[(4, rows)]);
    let payload = w.table(&[4], vec![0; 4], &[(4, inner)]);
    let root = w.table(&[7, 8], vec![0, 0, 0, 0x19, 0, 0, 0, 0], &[(8, payload)]);
    let delta = w.reversed.len() + 4 - root;
    w.push(&(delta as u32).to_le_bytes());
    w.reversed.reverse();
    sysex::wire::frame_body(1, 0x19, w.reversed)
}

#[test]
fn empty_looper_notice_checks_every_row_against_independent_values() -> Result<()> {
    use sysex::recall::check_loop_status;
    let build = |address: u32, state: &str, tempo: f32, label: &str| {
        let mut w = Writer::default();
        let mut rows = Vec::new();
        for (group, index, key, word) in [
            (6u8, address, 0u32, Some(state)),
            (7, 9, 0, None),
            (9, 5, 2, Some(label)),
        ] {
            let value = if let Some(text) = word {
                let data = w.text(text);
                w.table(&[4], vec![0; 4], &[(4, data)])
            } else {
                w.table(&[4], tempo.to_bits().to_le_bytes().to_vec(), &[])
            };
            let mut data = vec![0; 8];
            data[3] = if word.is_some() { 2 } else { 1 };
            let p = if key == 0 {
                w.table(&[0, 7, 8], data, &[(8, value)])
            } else {
                data[4..].copy_from_slice(&key.to_le_bytes());
                data.extend_from_slice(&[0; 4]);
                w.table(&[8, 7, 12], data, &[(12, value)])
            };
            let fields = w.pointers(&[p]);
            let mut body = vec![0; 12];
            body[3] = group;
            body[4..8].copy_from_slice(&index.to_le_bytes());
            rows.push(w.table(&[0, 7, 8, 12], body, &[(12, fields)]));
        }
        let vector = w.pointers(&rows);
        let table = w.table(&[4], vec![0; 4], &[(4, vector)]);
        let payload = w.table(&[4], vec![0; 4], &[(4, table)]);
        let top = w.table(&[7, 8], vec![0, 0, 0, 0x19, 0, 0, 0, 0], &[(8, payload)]);
        let index = w.reversed.len() + 4 - top;
        w.push(&(index as u32).to_le_bytes());
        w.reversed.reverse();
        w.reversed
    };
    let bytes = build(7, "EMPTY", 112.5, "Empty");
    check_loop_status(&bytes, 112.5, "EMPTY", "Empty")?;
    assert!(check_loop_status(&bytes, 112.5, "ARMED", "Empty").is_err());
    for wrong in [
        build(6, "EMPTY", 112.5, "Empty"),
        build(7, "ARMED", 112.5, "Empty"),
        build(7, "EMPTY", 112.0, "Empty"),
        build(7, "EMPTY", 112.5, "Other"),
    ] {
        assert!(check_loop_status(&wrong, 112.5, "EMPTY", "Empty").is_err());
    }
    Ok(())
}

#[test]
fn selection_events_need_a_matching_independent_working_response() -> Result<()> {
    use crate::h90::Buffer;
    use sysex::recall::compare;
    let saved = program(false, None);
    let tempo = 112.5;
    let working = frame(&saved, 3, |d| {
        d.program.get_mut(&23).unwrap().scalar = PropertyValue::Float(tempo);
    })?;
    let mut budget = crate::MAX_INPUT_BYTES;
    let (_, mut body) = sysex::wire::decode(&working, &mut budget)?;
    let b = Buffer(&body);
    let tag = b.field_pos(b.follow(0)?, 0, 1)?.unwrap();
    body[tag] = 0x17;
    let full = sysex::wire::frame_body(1, 0x17, body);
    let delta = tempo_event(tempo, 9);
    let pair = [full.as_slice(), delta.as_slice()].concat();
    let checked = compare(&pair, &working, 3)?;
    assert_eq!(checked["working_body_match"], true);
    assert_eq!(checked["property_value_match"], true);
    assert_eq!(checked["physical_cause_verified"], false);
    let other = frame(&saved, 3, |d| {
        d.program.get_mut(&23).unwrap().scalar = PropertyValue::Float(tempo);
        d.routing = "parallel".into();
    })?;
    assert!(compare(&pair, &other, 3).is_err());
    assert!(compare(&pair, &working, 2).is_err());
    assert!(compare(&pair, &full, 3).is_err());
    let mut broken = full.clone();
    broken[5] ^= 1;
    for invalid in [
        vec![],
        full.clone(),
        delta.clone(),
        [delta.as_slice(), full.as_slice()].concat(),
        [full.as_slice(), &tempo_event(tempo + 1., 9)].concat(),
        [full.as_slice(), &tempo_event(tempo, 10)].concat(),
        [working.as_slice(), delta.as_slice()].concat(),
        [broken.as_slice(), delta.as_slice()].concat(),
        [pair.as_slice(), delta.as_slice()].concat(),
        pair[..pair.len() - 1].to_vec(),
    ] {
        assert!(compare(&invalid, &working, 3).is_err());
    }
    Ok(())
}

fn compared(saved: &[u8], reply: &[u8]) -> Result<Box<Performance>> {
    let p = parse_native(saved)?;
    let snapshot = sysex::inspect(reply)?;
    let Some(Comparison::Controls {
        performance,
        matched,
        differences,
        unresolved,
    }) = comparison::from_inputs(Some(&p), Some(&snapshot))
    else {
        anyhow::bail!("working program did not match")
    };
    let expected = comparison::recall_fields(&p)
        .context("missing synthetic layout")?
        .iter()
        .map(|(_, fields)| fields.len())
        .sum::<usize>();
    ensure!(
        matched == expected && differences.is_empty() && unresolved.is_empty(),
        "working controls changed or unresolved ({matched} of {expected} matched)"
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
