//! Inspect playlist (0x28), working (0x15) and saved (0x2f) replies.
//! A matching slot and title alone do not establish program identity.
pub(in crate::h90) mod live_knob;
pub(super) mod mix;
pub(super) mod recall;
pub(super) mod wire;
use super::{Buffer, Program, parse_native};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
pub use wire::ReplyBuffer;

#[derive(Default, Serialize)]
pub struct Report {
    pub response_types: Vec<String>,
    pub playlist: Option<Playlist>,
    pub working: Option<Working>,
    pub saved: Option<Program>,
}

#[derive(PartialEq, Serialize)]
pub struct Playlist {
    pub name: String,
    pub slots: Vec<Slot>,
}
#[derive(PartialEq, Serialize)]
pub struct Slot {
    pub slot: u32,
    pub name: String,
    #[serde(skip)]
    pub(crate) id: String,
}
#[derive(Serialize)]
pub struct Working {
    pub slot: u32,
    pub name: String,
    pub edit_marker: Option<u8>,
    pub preset_labels: BTreeMap<char, String>,
    pub controls: Vec<Control>,
    #[serde(skip)]
    pub(super) id: String,
    #[serde(skip)]
    pub(super) preset_ids: BTreeMap<char, String>,
    // Keep the archived report format stable. This private evidence
    // is evaluated only when paired with a saved program.
    #[serde(skip)]
    pub(super) tables: super::comparison::Tables,
}
/// Main value in a decoded working reply. Separate from the row address,
/// formatted display property and any controller mapping.
pub(super) const WORKING_VALUE: i32 = 0;

#[derive(Serialize, Clone, PartialEq)]
pub struct Control {
    pub address: [u32; 3],
    pub object: String,
    pub value: Value,
    pub label: Option<String>,
    pub key: Option<String>,
    pub display: Option<String>,
    pub has_mapping: bool,
    pub midi_cc: Option<MidiCc>,
}

#[derive(Serialize, Clone, PartialEq)]
pub struct MidiCc {
    pub number: u8,
    pub raw_endpoints: [f32; 2],
}

impl Buffer<'_> {
    // Omitted scalar fields have the FlatBuffers zero default. The edit
    // marker is deliberately read separately because absence is significant.
    fn scalar<const N: usize>(&self, table: usize, index: usize) -> Result<[u8; N]> {
        match self.field_pos(table, index, N)? {
            None => Ok([0; N]),
            Some(pos) => self.read(pos),
        }
    }
    pub(super) fn byte(&self, table: usize, index: usize) -> Result<u8> {
        Ok(self.scalar::<1>(table, index)?[0])
    }
    pub(super) fn uint(&self, table: usize, index: usize) -> Result<u32> {
        Ok(u32::from_le_bytes(self.scalar(table, index)?))
    }

    pub(super) fn tables(&self, table: usize, index: usize, max: usize) -> Result<Vec<usize>> {
        let vec = self.required(table, index)?;
        let count = self.number(vec)?;
        ensure!((1..=max).contains(&count), "unexpected H90 vector length");
        self.slice(vec + 4, count * 4)?;
        (0..count).map(|i| self.follow(vec + 4 + i * 4)).collect()
    }

    pub(super) fn payload(&self, kind: u8) -> Result<usize> {
        let root = self.follow(0)?;
        ensure!(self.byte(root, 0)? == kind, "H90 reply type mismatch");
        self.required(root, 1)
    }

    fn playlist(&self, payload: usize) -> Result<Playlist> {
        let table = self.required(payload, 0)?;
        let mut slots = Vec::new();
        let mut indices = BTreeSet::new();
        for row in self.tables(table, 3, 100)? {
            let index = self.uint(row, 5)?;
            ensure!(
                index < 100 && indices.insert(index),
                "invalid or duplicate H90 slot"
            );
            let id = self.text(row, 0)?;
            ensure!(!id.is_empty(), "missing H90 program identifier");
            slots.push(Slot {
                slot: index + 1,
                name: self.name(row)?,
                id,
            });
        }
        slots.sort_by_key(|row| row.slot);
        Ok(Playlist {
            name: self.name(table)?,
            slots,
        })
    }

    fn working(&self, payload: usize) -> Result<Working> {
        let index = self.uint(payload, 1)?;
        ensure!(index < 100, "invalid H90 working slot");
        let program = self.required(payload, 0)?;
        let edit_marker = self.field_pos(program, 4, 1)?.map(|pos| self.0[pos]);
        let meta = self.required(program, 0)?;
        let id = self.text(meta, 0)?;
        ensure!(!id.is_empty(), "missing working ID");
        let mut preset_labels = BTreeMap::new();
        let mut preset_ids = BTreeMap::new();
        for (i, side) in ['A', 'B'].into_iter().enumerate() {
            let preset = self.required(meta, 3 + i)?;
            let preset_id = self.text(preset, 0)?;
            ensure!(!preset_id.is_empty(), "missing preset ID");
            preset_ids.insert(side, preset_id);
            preset_labels.insert(side, self.name(preset)?);
        }
        let mut tables = super::comparison::Tables::read(self, program, meta);
        let mut addresses = BTreeSet::new();
        let mut controls = Vec::new();
        for table in self.tables(program, 1, 1024)? {
            let control = self.control(table, &mut tables)?;
            ensure!(
                addresses.insert(control.address),
                "duplicate H90 control address"
            );
            controls.push(control);
        }
        Ok(Working {
            slot: index + 1,
            name: self.name(meta)?,
            edit_marker,
            preset_ids,
            preset_labels,
            tables,
            controls,
            id,
        })
    }

    fn control(&self, table: usize, tables: &mut super::comparison::Tables) -> Result<Control> {
        let address = [
            self.byte(table, 0)?.into(),
            self.byte(table, 1)?.into(),
            self.uint(table, 2)?,
        ];
        let properties = self.tables(table, 3, 128)?;
        let mut object_mode = false;
        for &p in &properties {
            if self.uint(p, 0)? == 2 && self.byte(p, 1)? == 3 {
                ensure!(
                    address[0] <= 1 && address[1] == 6,
                    "unexpected H90 object group"
                );
                object_mode = true;
            }
        }
        let mut props = BTreeMap::new();
        for prop in properties {
            let key = i32::from_le_bytes(self.scalar(prop, 0)?);
            if !(matches!(key, WORKING_VALUE | 2 | -65536 | -65531 | -65526)
                || object_mode && matches!(key, 3 | 4)
                || key == 1 && address[0] <= 1 && address[1] == 6)
            {
                continue;
            }
            let value = self.required(prop, 2)?;
            let field = match self.byte(prop, 1)? {
                1 => {
                    let x = f32::from_le_bytes(self.scalar(value, 0)?);
                    ensure!(x.is_finite(), "nonfinite H90 value");
                    Value::from(x)
                }
                2 => Value::from(self.text(value, 0)?),
                3 => Value::from(i32::from_le_bytes(self.scalar(value, 0)?)),
                _ => anyhow::bail!("unsupported H90 control property"),
            };
            ensure!(
                props.insert(key, field).is_none(),
                "duplicate H90 control property"
            );
        }
        let text = |id| -> Result<Option<String>> {
            props
                .get(&id)
                .map(|v| {
                    Ok(v.as_str()
                        .context("wrong H90 property type")?
                        .trim()
                        .to_owned())
                })
                .transpose()
        };
        let object = text(-65526)?.context("missing H90 control object")?;
        if object_mode || (object.ends_with("-obj") && props.contains_key(&1)) {
            ensure!(
                object.ends_with("-obj") && props.get(&WORKING_VALUE).is_some_and(Value::is_f64),
                "invalid H90 object control"
            );
            let position = props
                .get(&1)
                .filter(|v| v.is_f64())
                .and_then(Value::as_f64)
                .filter(|v| (0.0..=1.0).contains(v))
                .context("invalid H90 object position")?;
            tables
                .object_modes
                .entry(address)
                .or_default()
                .insert(1, (position as f32).to_bits());
        }
        let display = if object_mode {
            let mode = props
                .get(&2)
                .and_then(Value::as_u64)
                .filter(|n| *n < 32)
                .context("invalid H90 object subdivision")?;
            let flag = props
                .get(&4)
                .and_then(Value::as_u64)
                .filter(|n| *n <= 1)
                .context("invalid H90 object mode flag")?;
            tables
                .object_modes
                .entry(address)
                .or_default()
                .extend([(2, mode as u32), (4, flag as u32)]);
            Some(text(3)?.context("missing H90 object display")?)
        } else {
            text(2)?
        };
        let mapping = self.field(table, 4)?;
        let midi_cc = if let Some(pos) = mapping {
            if self.number(pos)? == 1 {
                tables.mappings.insert(address, self.read(pos + 4)?);
                self.midi_record(pos + 4)?
            } else {
                let records = self.multiple_mappings(pos, address)?;
                tables.multiple_mappings.insert(address, records);
                None
            }
        } else {
            None
        };
        Ok(Control {
            address,
            object,
            display,
            key: text(-65531)?,
            label: text(-65536)?,
            value: props
                .remove(&WORKING_VALUE)
                .context("missing H90 control value")?,
            has_mapping: mapping.is_some(),
            midi_cc,
        })
    }

    // Keep every source in order for read-only comparison. Do not project
    // an individual MIDI CC out of a potentially compound controller.
    fn multiple_mappings(&self, pos: usize, address: [u32; 3]) -> Result<Vec<[u8; 36]>> {
        let count = self.number(pos)?;
        ensure!(
            (2..=4).contains(&count) && address[0] <= 1 && address[1] == 6,
            "unsupported H90 multiple mapping layout"
        );
        let mut records = Vec::with_capacity(count);
        let mut seen = BTreeSet::new();
        for index in 0..count {
            let start = pos + 4 + 36 * index;
            let kind = u32::from_le_bytes(self.read(start)?);
            let data = self.read(start + 4)?;
            super::builder::Assignment::validate_range(kind, &data)?;
            ensure!(
                seen.insert(self.read::<20>(start)?),
                "duplicate H90 working mapping source"
            );
            self.midi_record(start)?;
            records.push(self.read(start)?);
        }
        Ok(records)
    }

    pub(super) fn midi_record(&self, pos: usize) -> Result<Option<MidiCc>> {
        let data = self.slice(pos, 36)?;
        let cc = data[6];
        // Recognize only the observed MIDI-CC record. Other mapping types
        // remain present and opaque rather than being guessed from one byte.
        if cc >= 128
            || data[..20]
                != [
                    1, 0, 0, 0, 0, 0, cc, 0xb0, cc, 0, 0, 0, 0, 0, 0xff, 0xf0, 1, 2, 0, 0,
                ]
        {
            return Ok(None);
        }
        let read =
            |offset: usize| -> Result<f32> { Ok(f32::from_le_bytes(self.read(pos + offset)?)) };
        let raw_endpoints = [read(28)?, read(32)?];
        ensure!(
            read(20)? == 0.0
                && read(24)? == 127.0
                && raw_endpoints.iter().all(|x| (0.0..=1.0).contains(x)),
            "unsupported MIDI CC range"
        );
        Ok(Some(MidiCc {
            number: cc,
            raw_endpoints,
        }))
    }

    fn saved(&self, payload: usize) -> Result<(&[u8], Program, String)> {
        let start = self
            .field_pos(payload, 0, 4)?
            .context("missing H90 saved data")?;
        ensure!(start == payload + 4, "unsupported H90 saved wrapper");
        let native = &self.0[start..];
        let (program, id) = saved_native(native)?;
        Ok((native, program, id))
    }
}

fn saved_native(native: &[u8]) -> Result<(Program, String)> {
    let standalone = Buffer(native);
    ensure!(
        (standalone.follow(0)? == 16
            && standalone.slice(4, 12)? == [12, 0, 20, 0, 4, 0, 8, 0, 12, 0, 16, 0])
            || standalone.aligned_native_root()?,
        "unsupported H90 native layout"
    );
    let meta = standalone.required(16, 0)?;
    let id = standalone.text(meta, 0)?;
    ensure!(!id.is_empty(), "missing saved program ID");
    Ok((parse_native(native)?, id))
}

fn check_saved(slot: &Slot, id: &str, program: &Program) -> Result<()> {
    ensure!(
        id == slot.id && program.name == slot.name,
        "H90 saved identity mismatch at slot {}",
        slot.slot
    );
    Ok(())
}

const LIST: u8 = 0x28;
pub(super) const WORKING: u8 = 0x15;
const SAVED: u8 = 0x2f;

/// Return the native program bytes verbatim, including fields Rigzen has not decoded.
pub fn extract_saved(frame: &[u8]) -> Result<Vec<u8>> {
    Ok(saved_file(frame, None)?.to_vec())
}

fn saved_file(frame: &[u8], expected: Option<&Slot>) -> Result<Arc<[u8]>> {
    crate::check_size(frame)?;
    let mut budget = crate::MAX_INPUT_BYTES;
    let (kind, bytes) = wire::decode(frame, &mut budget)?;
    ensure!(kind == SAVED, "expected a single H90 saved response");
    let buf = Buffer(&bytes);
    let (native, program, id) = buf.saved(buf.payload(kind)?)?;
    if let Some(expected) = expected {
        check_saved(expected, &id, &program)?;
    }
    Ok(Arc::from(native))
}

impl Report {
    fn consume(&mut self, frame: &[u8], budget: &mut usize, expected: Option<u8>) -> Result<()> {
        let (kind, bytes) = wire::decode(frame, budget)?;
        ensure!(
            expected.is_none_or(|k| k == kind),
            "unexpected reply to H90 query"
        );
        let buf = Buffer(&bytes);
        let payload = buf.payload(kind)?;
        self.response_types.push(format!("{kind:02x}"));
        match kind {
            LIST => {
                ensure!(self.playlist.is_none(), "duplicate H90 list");
                self.playlist = Some(buf.playlist(payload)?);
            }
            WORKING => {
                ensure!(self.working.is_none(), "duplicate H90 working reply");
                self.working = Some(buf.working(payload)?);
            }
            SAVED => {
                ensure!(self.saved.is_none(), "duplicate H90 saved reply");
                self.saved = Some(buf.saved(payload)?.1);
            }
            _ => {} // Other editor replies are listed by type only.
        }
        Ok(())
    }

    fn verify(&self) -> Result<()> {
        let snapshot = self.playlist.is_some() || self.working.is_some();
        ensure!(
            snapshot != self.saved.is_some(),
            "supply one list, working reply, snapshot or saved reply"
        );
        if let (Some(list), Some(working)) = (&self.playlist, &self.working) {
            ensure!(
                list.slots.iter().any(|row| row.slot == working.slot
                    && row.id == working.id
                    && row.name == working.name),
                "H90 list and working program disagree"
            );
        }
        Ok(())
    }
}

/// Decode contiguous complete H90 frames, rejecting ambiguous captures.
pub fn inspect(bytes: &[u8]) -> Result<Report> {
    crate::check_size(bytes)?;
    let mut report = Report::default();
    let mut budget = crate::MAX_INPUT_BYTES;
    for (i, frame) in bytes.split_inclusive(|x| *x == 0xf7).enumerate() {
        ensure!(i < 4096, "too many H90 frames");
        report.consume(frame, &mut budget, None)?;
    }
    report.verify()?;
    Ok(report)
}

/// Exchange must start a fresh, bounded receive window for each query and
/// return exactly one complete frame or fail on timeout/disconnect. No retries.
/// Replies carry no transaction ID. Repeating the read detects intervening
/// changes but cannot prove freshness of an identical cached pair.
pub fn read_snapshot(exchange: impl FnMut(&[u8]) -> Result<Vec<u8>>) -> Result<Report> {
    let (report, ()) = read_stable(exchange, |_, _| Ok(()))?;
    Ok(report)
}

fn read_stable<F, T>(
    mut exchange: F,
    collect: impl FnOnce(&Playlist, &mut F) -> Result<T>,
) -> Result<(Report, T)>
where
    F: FnMut(&[u8]) -> Result<Vec<u8>>,
{
    let mut report = Report::default();
    let mut budget = crate::MAX_INPUT_BYTES;
    let list = exchange(wire::QUERY_LIST)?;
    report.consume(&list, &mut budget, Some(LIST))?;
    let working = exchange(wire::QUERY_CURRENT)?;
    report.consume(&working, &mut budget, Some(WORKING))?;
    report.verify()?;
    let result = collect(
        report.playlist.as_ref().context("missing playlist")?,
        &mut exchange,
    )?;
    ensure!(
        exchange(wire::QUERY_LIST)? == list,
        "H90 playlist changed during read"
    );
    ensure!(
        exchange(wire::QUERY_CURRENT)? == working,
        "H90 working program changed during read"
    );
    Ok((report, result))
}
/// Saved files indexed by displayed slot. Shared slots refer to the same bytes.
/// `report.working` is independent of these saved files.
pub struct Collection {
    pub report: Report,
    pub programs: BTreeMap<u32, Arc<[u8]>>,
}

fn validate_playlist(playlist: &Playlist) -> Result<()> {
    ensure!(playlist.slots.len() == 99, "expected 99 H90 positions");
    let mut titles = BTreeMap::new();
    for (i, row) in playlist.slots.iter().enumerate() {
        ensure!(row.slot as usize == i + 1, "missing H90 position");
        ensure!(
            wire::canonical_id(&row.id),
            "invalid H90 program identifier"
        );
        ensure!(
            titles.entry(&row.id).or_insert(&row.name) == &&row.name,
            "shared H90 program has conflicting titles"
        );
    }

    Ok(())
}

/// Verify every saved slot, including slots outside the requested selection.
/// Distinct names are not required. Every alias must contain identical bytes.
pub(crate) fn verified_program(
    playlist: &Playlist,
    files: &BTreeMap<String, Vec<u8>>,
    selected: u32,
) -> Result<(Program, Vec<u32>)> {
    validate_playlist(playlist)?;
    let mut seen = BTreeMap::new();
    let mut result = None;
    for slot in &playlist.slots {
        let bytes = files
            .get(&format!("{:02}.pgm90", slot.slot))
            .context("missing saved H90 file")?;
        if let Some(first) = seen.insert(&slot.id, bytes) {
            ensure!(
                bytes == first,
                "different files for shared H90 program at slot {}",
                slot.slot
            );
        }
        let (program, id) = saved_native(bytes)?;
        check_saved(slot, &id, &program)?;
        if slot.slot == selected {
            let aliases = playlist
                .slots
                .iter()
                .filter(|s| s.id == slot.id)
                .map(|s| s.slot)
                .collect();
            result = Some((program, aliases));
        }
    }
    result.context("selected H90 slot outside captured playlist")
}

/// Read each distinct saved program by native ID, without recalling anything.
/// No data is returned unless both the directory and working state are stable.
pub fn read_playlist(exchange: impl FnMut(&[u8]) -> Result<Vec<u8>>) -> Result<Collection> {
    let (report, programs) = read_stable(exchange, |playlist, exchange| {
        validate_playlist(playlist)?;
        let mut unique = BTreeMap::new();
        let mut programs = BTreeMap::new();
        let mut total = 0;
        for slot in &playlist.slots {
            let file = match unique.entry(&slot.id) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    let frame = exchange(&wire::saved_query(&slot.id))?;
                    entry.insert(saved_file(&frame, Some(slot))?)
                }
            };
            total += file.len();
            ensure!(
                total <= 32 * 1024 * 1024,
                "H90 playlist exceeds export limit"
            );
            programs.insert(slot.slot, Arc::clone(file));
        }
        Ok(programs)
    })?;
    Ok(Collection { report, programs })
}
