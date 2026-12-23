//! Small backwards encoder for the verified saved-program table shapes.
//! Slots are distances from the end. No original file or template is used.
use super::source::{Algorithm, Definition, Mapping, Properties, PropertyValue, Side, Targets};
use crate::digest;
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::collections::BTreeMap;
mod audit;
#[cfg(test)]
pub(super) mod factory_tests;
mod native;
pub(super) use native::{Assignment, Effect, NativeProgram, Object};
#[cfg(test)]
mod working_tests;
pub(super) use audit::evidence as encoding_evidence;
#[cfg(test)]
pub(super) use audit::with_lf;
#[cfg(test)]
pub(super) use working_tests::{
    TimingSample, knob_events, mix_events, performance_example, tempo_event, working_example,
    working_recall, working_values,
};

impl Assignment {
    pub(super) fn from_mapping(mapping: &Mapping) -> Result<Self> {
        let (signature, high, start, end) = mapping.record()?;
        let mut data = [0; 32];
        data[..16].copy_from_slice(&signature);
        for (offset, value) in [(16, 0_f32), (20, high), (24, start), (28, end)] {
            data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        Ok(Self {
            target: format!("tjknobs-knob{}", mapping.knob),
            kind: 1,
            data,
        })
    }
}

/// One bounded display property on a reviewed effect knob. Neither address
/// nor raw knob position can be supplied by the caller.
pub(super) fn knob_edit(input: super::models::WorkingInput, number: u8) -> Result<Vec<u8>> {
    ensure!(
        input.accepts(f64::from(number)),
        "unsupported H90 knob entry"
    );
    Ok(live_knob_edit(
        input.address(),
        super::sysex::live_knob::Entry::Display(number.to_string()),
    ))
}

/// A single typed property on the working effect, using the same envelope
/// and reverse table writer as the standalone display editor.
pub(super) fn live_knob_edit(
    [bank, group, index]: [u32; 3],
    entry: super::sysex::live_knob::Entry,
) -> Vec<u8> {
    use super::sysex::live_knob::Entry;
    let mut w = Writer::default();
    let property = match entry {
        Entry::Display(s) => {
            let text = w.text(&s);
            let value = w.table(&[4], vec![0; 4], &[(4, text)]);
            let mut body = vec![0; 12];
            body[3] = 2;
            body[4..8].copy_from_slice(&2i32.to_le_bytes());
            w.table(&[8, 7, 12], body, &[(12, value)])
        }
        Entry::Value(v) => w.property(0, 1, v.to_bits()),
        Entry::Position(v) => w.property(1, 1, v.to_bits()),
        Entry::Integer(value) => w.property(0, 3, value),
    };
    let properties = w.pointers(&[property]);
    let link = if index == 0 { 8 } else { 12 };
    let mut body = vec![0; link];
    body[2] = bank as u8;
    body[3] = group as u8;
    if index != 0 {
        body[4..8].copy_from_slice(&index.to_le_bytes());
    }
    let row = w.table(
        &[
            if bank == 0 { 0 } else { 6 },
            7,
            if index == 0 { 0 } else { 8 },
            link as u16,
        ],
        body,
        &[(link, properties)],
    );
    let envelope = w.table(&[4], vec![0; 4], &[(4, row)]);
    let root = w.table(&[7, 8], vec![0, 0, 0, 0x18, 0, 0, 0, 0], &[(8, envelope)]);
    let offset = w.reversed.len() + 4 - root;
    w.push(&(offset as u32).to_le_bytes());
    w.reversed.reverse();
    w.reversed
}

/// Persist the current working program under its existing displayed name.
/// Slot one has a default-valued index. Its save layout is unconfirmed.
pub(super) fn active_save(slot: u8, name: &str) -> Result<Vec<u8>> {
    ensure!(
        (2..=99).contains(&slot)
            && !name.is_empty()
            && name.len() <= 128
            && name.trim() == name
            && name.bytes().all(|b| b == b' ' || b.is_ascii_graphic()),
        "H90 active saves need a unique slot 2 through 99 and an unchanged printable ASCII name"
    );
    let mut w = Writer::default();
    let title = w.text(name);
    let mut fields = vec![0; 4];
    fields.extend(u32::from(slot - 1).to_le_bytes());
    let request = w.table(&[4, 8], fields, &[(4, title)]);
    let root = w.table(&[7, 8], vec![0, 0, 0, 0x31, 0, 0, 0, 0], &[(8, request)]);
    let offset = w.reversed.len() + 4 - root;
    w.push(&(offset as u32).to_le_bytes());
    w.reversed.reverse();
    Ok(w.reversed)
}

#[derive(Default)]
struct Writer {
    reversed: Vec<u8>,
    headers: BTreeMap<Vec<u16>, usize>,
}
impl Writer {
    fn pad(&mut self, len: usize) {
        let extra = (self.reversed.len() + len).next_multiple_of(4) - self.reversed.len() - len;
        self.reversed.resize(self.reversed.len() + extra, 0);
    }

    fn push(&mut self, bytes: &[u8]) -> usize {
        self.reversed.extend(bytes.iter().rev());
        self.reversed.len()
    }

    fn text(&mut self, s: &str) -> usize {
        self.pad(5 + s.len());
        self.reversed.push(0);
        self.push(s.as_bytes());
        self.push(&(s.len() as u32).to_le_bytes())
    }

    fn payload(&mut self, a: &Algorithm, layout: Option<&audit::Layout>) -> Result<usize> {
        let raw = match layout {
            Some(style) => style.render(a)?,
            None => serde_json::to_vec(&a.payload()?)?,
        };
        Ok(self.algorithm_json(&raw))
    }

    fn algorithm_json(&mut self, raw: &[u8]) -> usize {
        let data = STANDARD.encode(raw);
        self.pad(5 + data.len());
        self.reversed.push(0);
        self.push(data.as_bytes());
        self.push(&((data.len() + 1) as u32).to_le_bytes())
    }

    fn pointers(&mut self, targets: &[usize]) -> usize {
        self.pad(0);
        for &target in targets.iter().rev() {
            self.push(&((self.reversed.len() + 4 - target) as u32).to_le_bytes());
        }
        self.push(&(targets.len() as u32).to_le_bytes())
    }

    // Byte offsets include the leading signed table displacement. Vtables
    // are shared, including when their address lies after the table itself.
    fn table(&mut self, slots: &[u16], mut body: Vec<u8>, links: &[(usize, usize)]) -> usize {
        let end = self.reversed.len();
        self.pad(0);
        let start = self.reversed.len() + 4 + body.len();
        let mut header = vec![(4 + slots.len() * 2) as u16, (start - end) as u16];
        header.extend(slots);
        let prior = self.headers.get(&header).copied();
        let vt = prior.unwrap_or(start + 2 * header.len());
        for &(pos, target) in links {
            let distance = (start - pos - target) as u32;
            body[pos - 4..pos].copy_from_slice(&distance.to_le_bytes());
        }
        self.push(&body);
        self.push(&(vt as i32 - start as i32).to_le_bytes());
        if prior.is_none() {
            for word in header.iter().rev() {
                self.push(&word.to_le_bytes());
            }
            self.headers.insert(header, vt);
        }
        start
    }

    fn property_list(&mut self, props: &Properties) -> Result<usize> {
        let mut rows = vec![];
        for (&id, p) in props {
            let (kind, bits) = match p.scalar {
                PropertyValue::Float(f) => {
                    ensure!(f.is_finite(), "invalid H90 property");
                    (1, f.to_bits())
                }
                PropertyValue::Integer(i) => (3, i),
            };
            rows.push(self.property(id, kind, bits));
        }
        Ok(self.pointers(&rows))
    }

    fn property(&mut self, id: u32, kind: u8, bits: u32) -> usize {
        let value = if bits == 0 {
            self.table(&[], vec![], &[])
        } else {
            self.table(&[4], bits.to_le_bytes().to_vec(), &[])
        };
        let mut body = vec![0; if id == 0 { 8 } else { 12 }];
        body[3] = kind;
        if id > 0 {
            body[4..8].copy_from_slice(&id.to_le_bytes());
        }
        let offset = body.len();
        self.table(
            &[if id == 0 { 0 } else { 8 }, 7, offset as u16],
            body,
            &[(offset, value)],
        )
    }

    fn targets(&mut self, targets: &Targets, second: bool) -> Result<usize> {
        let mut rows = vec![];
        for (&index, t) in targets {
            ensure!(
                t.object.len() <= 64 && t.bank > 0 && t.side_index <= 1,
                "invalid H90 target"
            );
            let name = self.text(&t.object);
            let mut body = vec![0; if index == 0 { 8 } else { 12 }];
            let offset = body.len();
            let key = if index == 0 {
                0
            } else {
                body[4..8].copy_from_slice(&index.to_le_bytes());
                8
            };
            let (bank, side) = if t.side_index == 0 {
                body[3] = t.bank;
                (7, 0)
            } else {
                body[2] = t.bank;
                body[3] = t.side_index;
                (6, 7)
            };
            let slots = if second {
                vec![key, 0, 0, bank, side, offset as u16]
            } else {
                vec![key, bank, side, offset as u16]
            };
            rows.push(self.table(&slots, body, &[(offset, name)]));
        }
        Ok(self.pointers(&rows))
    }

    fn general(&mut self, program: &Properties, targets: &[Targets; 2]) -> Result<usize> {
        let controls = self.property_list(program)?;
        let first = self.targets(&targets[0], false)?;
        let second = self.targets(&targets[1], true)?;
        Ok(self.table(
            &[4, 8, 12],
            vec![0; 12],
            &[(4, controls), (8, first), (12, second)],
        ))
    }

    fn mapping(&mut self, m: &Mapping) -> Result<usize> {
        let row = Assignment::from_mapping(m)?;
        let name = self.text(&row.target);
        let mut body = vec![0; 4];
        body.extend(row.kind.to_le_bytes());
        body.extend(row.data);
        Ok(self.table(&[4, 8, 12], body, &[(4, name)]))
    }

    fn side(&mut self, s: &Side, layout: Option<&audit::Layout>) -> Result<usize> {
        let payload = s
            .algorithm
            .as_ref()
            .map(|a| self.payload(a, layout))
            .transpose()?;
        let props = self.property_list(&s.properties)?;
        if let Some(a) = &s.algorithm {
            let mut rows = vec![];
            for item in &a.assignments {
                rows.push(self.mapping(item)?);
            }
            let vector = self.pointers(&rows);
            Ok(self.table(
                &[4, 8, 0, 0, 12],
                vec![0; 12],
                &[
                    (4, payload.context("missing payload")?),
                    (8, props),
                    (12, vector),
                ],
            ))
        } else {
            Ok(self.table(&[0, 4], vec![0; 4], &[(4, props)]))
        }
    }

    fn side_metadata(&mut self, (label, code): (&str, u32), index: usize, ids: &Ids) -> usize {
        let id = self.text(&ids.sides[index]);
        let name = self.text(label);
        let reference = self.text(&ids.references[index]);
        let program = self.text(&ids.program);
        let scope = self.text(&ids.scope);
        if code != 0 {
            let mut body = vec![0; 24];
            body[8..12].copy_from_slice(&code.to_le_bytes());
            self.table(
                &[4, 8, 12, 16, 20, 0, 24],
                body,
                &[
                    (4, id),
                    (8, name),
                    (16, reference),
                    (20, program),
                    (24, scope),
                ],
            )
        } else {
            self.table(
                &[4, 8, 0, 12, 16, 0, 20],
                vec![0; 20],
                &[
                    (4, id),
                    (8, name),
                    (12, reference),
                    (16, program),
                    (20, scope),
                ],
            )
        }
    }

    fn metadata(&mut self, d: &Definition, ids: &Ids) -> Result<usize> {
        let effects =
            [&d.a, &d.b].map(|s| (s.label.as_str(), s.algorithm.as_ref().map_or(0, |a| a.code)));
        self.program_metadata(&d.name, &d.routing, effects, ids)
    }

    fn program_metadata(
        &mut self,
        title: &str,
        routing: &str,
        effects: [(&str, u32); 2],
        ids: &Ids,
    ) -> Result<usize> {
        let id = self.text(&ids.program);
        let name = self.text(title);
        let a = self.side_metadata(effects[0], 0, ids);
        let b = self.side_metadata(effects[1], 1, ids);
        let scope = self.text(&ids.scope);
        match routing {
            "series" => Ok(self.table(
                &[4, 8, 0, 12, 16, 0, 0, 0, 0, 0, 20],
                vec![0; 20],
                &[(4, id), (8, name), (12, a), (16, b), (20, scope)],
            )),
            "parallel" => {
                let mut body = vec![0; 24];
                body[3] = 1;
                Ok(self.table(
                    &[8, 12, 0, 16, 20, 7, 0, 0, 0, 0, 24],
                    body,
                    &[(8, id), (12, name), (16, a), (20, b), (24, scope)],
                ))
            }
            _ => anyhow::bail!("unsupported H90 routing"),
        }
    }
}

// Deliberately private. Identity values never enter the source or a report.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Ids {
    pub program: String,
    pub sides: [String; 2],
    pub scope: String,
    pub references: [String; 2],
}

pub(super) fn build(d: &Definition) -> Result<Vec<u8>> {
    build_with(d, &placeholders(d)?)
}

fn placeholders(d: &Definition) -> Result<Ids> {
    let fingerprint = digest(&serde_json::to_vec(d)?);
    Ok(offline_ids(&fingerprint))
}

pub(super) fn offline_ids(fingerprint: &str) -> Ids {
    let placeholder = |key: &str| {
        let h = digest(format!("rigzen/offline/{fingerprint}/{key}").as_bytes());
        format!(
            "{}-{}-8{}-a{}-{}",
            &h[..8],
            &h[8..12],
            &h[13..16],
            &h[17..20],
            &h[20..32]
        )
    };
    Ids {
        program: placeholder("program"),
        sides: [placeholder("a"), placeholder("b")],
        scope: placeholder("scope"),
        references: [placeholder("a/reference"), placeholder("b/reference")],
    }
}

pub(super) fn build_with(d: &Definition, ids: &Ids) -> Result<Vec<u8>> {
    build_layout(d, ids, None)
}

fn build_layout(d: &Definition, ids: &Ids, layout: Option<&[audit::Layout; 2]>) -> Result<Vec<u8>> {
    let mut writer = Writer::default();
    let meta = writer.metadata(d, ids)?;
    let general = writer.general(&d.program, &d.targets)?;
    let a = writer.side(&d.a, layout.map(|v| &v[0]))?;
    let b = writer.side(&d.b, layout.map(|v| &v[1]))?;
    finish(writer, meta, general, a, b)
}

// Canonical INIT shape. The caller binds the target's Thru reference,
// program and owner. Neither side may carry a saved effect identity.
pub(super) fn empty(ids: &Ids) -> Result<Vec<u8>> {
    let mut writer = Writer::default();
    let blank = Side {
        label: "Default".into(),
        properties: BTreeMap::new(),
        algorithm: None,
    };
    let d = Definition {
        name: "INIT Program".into(),
        routing: "series".into(),
        program: BTreeMap::new(),
        targets: Default::default(),
        a: blank.clone(),
        b: blank,
    };
    let meta = writer.metadata(&d, ids)?;
    let general = writer.table(&[], vec![], &[]);
    let a = writer.table(&[], vec![], &[]);
    let b = writer.table(&[], vec![], &[]);
    finish(writer, meta, general, a, b)
}

/// The regular import can share its wrapper vtable with the program's
/// general settings. INIT has no such settings. Use the same backwards
/// table writer to emit a separate vtable without altering the program.
pub(super) fn init_import(list: &str, slot: u8, native: &[u8]) -> Result<Vec<u8>> {
    let mut w = Writer::default();
    let list = w.text(list);
    let root = super::Buffer(native).follow(0)?;
    ensure!(
        root >= 4 && root < native.len() && native.len().is_multiple_of(4),
        "invalid INIT root"
    );
    let program = w.push(&native[4..]) + 4 - root;
    let mut body = vec![0; 12];
    body[4..8].copy_from_slice(
        &u32::from(slot.checked_sub(1).context("invalid H90 position")?).to_le_bytes(),
    );
    let payload = w.table(&[4, 8, 12], body, &[(4, list), (12, program)]);
    let envelope = w.table(&[7, 8], vec![0, 0, 0, 0x41, 0, 0, 0, 0], &[(8, payload)]);
    let offset = w.reversed.len() + 4 - envelope;
    w.push(&(offset as u32).to_le_bytes());
    w.reversed.reverse();
    Ok(w.reversed)
}

/// Build only the slot-change notification used by the simulated receiver.
/// No reserved identities or sample packets are embedded in the format.
pub(super) fn slot_change(
    previous: &str,
    list: &str,
    slot: u8,
    ids: &Ids,
    name: &str,
) -> Result<Vec<u8>> {
    ensure!((1..=99).contains(&slot), "invalid H90 slot");
    let mut w = Writer::default();
    let program = w.text(&ids.program);
    let title = w.text(name);
    let a = w.text(&ids.references[0]);
    let b = w.text(&ids.references[1]);
    let playlist = w.text(list);
    let mut fields = vec![4, 8, 12, 16, 20];
    let mut body = vec![0; 20];
    if slot > 1 {
        fields.push(24);
        body.extend(u32::from(slot - 1).to_le_bytes());
    }
    let row = w.table(
        &fields,
        body,
        &[(4, program), (8, title), (12, a), (16, b), (20, playlist)],
    );
    let prior = w.text(previous);
    let payload = w.table(&[4, 8], vec![0; 8], &[(4, prior), (8, row)]);
    let root = w.table(&[7, 8], vec![0, 0, 0, 0x3e, 0, 0, 0, 0], &[(8, payload)]);
    let offset = w.reversed.len() + 4 - root;
    w.push(&(offset as u32).to_le_bytes());
    w.reversed.reverse();
    Ok(w.reversed)
}

fn finish(mut writer: Writer, meta: usize, general: usize, a: usize, b: usize) -> Result<Vec<u8>> {
    let root = writer.table(
        &[4, 8, 12, 16],
        vec![0; 16],
        &[(4, meta), (8, general), (12, a), (16, b)],
    );
    let offset = writer.reversed.len() + 4 - root;
    writer.push(&(offset as u32).to_le_bytes());
    writer.reversed.reverse();
    Ok(writer.reversed)
}

#[cfg(test)]
pub(super) fn target_example(
    firmware: &str,
    serial: &str,
    scope: &str,
    effects: &[(u8, &str, String)],
) -> Result<(Vec<u8>, Vec<u8>)> {
    use super::sysex::wire;
    use flate2::{Compression, write::ZlibEncoder};
    use std::io::Write;
    let finish = |mut w: Writer, child: usize, kind: u8| {
        let outer = w.table(&[4], vec![0; 4], &[(4, child)]);
        let root = w.table(&[7, 8], vec![0, 0, 0, kind, 0, 0, 0, 0], &[(8, outer)]);
        let offset = w.reversed.len() + 4 - root;
        w.push(&(offset as u32).to_le_bytes());
        w.reversed.reverse();
        w.reversed
    };
    let mut w = Writer::default();
    let id = w.text(scope);
    let title = w.text("Example");
    let mut s = vec![0; 16];
    s[3] = 4;
    let row = w.table(&[8, 7, 12, 16], s, &[(8, id), (16, title)]);
    let rows = w.pointers(&[row]);
    let serial = w.text(serial);
    let version = w.text(firmware);
    let meta = w.text("Synthetic");
    let profile = w.table(
        &[4, 8, 12, 16, 20, 24, 28],
        vec![0; 28],
        &[
            (4, serial),
            (8, version),
            (12, meta),
            (16, meta),
            (20, rows),
        ],
    );
    let identity = wire::frame_body(1, 4, finish(w, profile, 4));
    let mut w = Writer::default();
    let mut items = vec![];
    for (group, label, id) in effects {
        let reference = w.text(id);
        let name = w.text(label);
        let preset = if *group == 10 {
            String::new()
        } else {
            format!(
                "00000000-0000-4000-8000-{}",
                &digest(label.as_bytes())[..12]
            )
        };
        let default = w.text(&preset);
        let mut data = vec![0; 16];
        data[3] = *group;
        items.push(w.table(
            &[8, 12, 7, 16],
            data,
            &[(8, reference), (12, name), (16, default)],
        ));
    }
    // The two catalog wrappers reuse a single-field vtable present in
    // the full catalog. Keep that alignment in the small test fixture.
    w.table(&[4], vec![0; 4], &[]);
    let rows = w.pointers(&items);
    let catalog = w.table(&[4], vec![0; 4], &[(4, rows)]);
    let mut z = ZlibEncoder::new(Vec::new(), Compression::default());
    z.write_all(&finish(w, catalog, 0x21))?;
    Ok((identity, wire::frame_body(3, 0x21, z.finish()?)))
}
