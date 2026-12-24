//! One reviewed, numeric working edit. Only the target's typed scalar,
//! linked position and display may change. Compare every property and
//! assignment, even when a zero value or text length moves later offsets.
use super::{Buffer, WORKING, wire};
use crate::{check_size, digest};
use anyhow::{Context, Result, ensure};
use flate2::{Compression, write::ZlibEncoder};
use std::{collections::BTreeMap, io::Write};

pub(in crate::h90) mod micropitch;
#[cfg(test)]
mod tests;
pub(in crate::h90) mod tremolo;

type Address = [u32; 3];
const EDIT: u8 = 0x18;
const PROPERTIES: u8 = 0x19;
const MARKED: u8 = 0x34;

#[derive(Clone, Debug)]
pub(in crate::h90) struct Row {
    pub address: Address,
    pub object: String,
    pub name: String,
    pub value: f32,
    pub min: f32,
    pub max: f32,
    pub resolution: Option<f32>,
    pub widget: u32,
    pub position: Option<f32>,
    pub display: Option<String>,
    pub choices: Vec<String>,
    pub float: bool,
    pub default: Option<f32>,
    pub tempo: bool,
    pub legacy_position: bool,
}

pub(in crate::h90) enum Entry {
    Value(f32),
    Display(String),
    Position(f32),
    Integer(u32),
}

// Coarse bounds cover the observed directory. The planner separately
// requires the specific widget, range and identity from this selection.
fn entry(address: Address, value: f32, mode: &str) -> Result<Entry> {
    ensure!(value.is_finite(), "nonfinite H90 working value");
    let text = value.to_string();
    let knob = matches!(address, [0..=1, 6, 0..=35]) && (-2410.0..=12000.).contains(&value);
    match (mode, address) {
        ("float", [0..=1, 4, 0 | 1]) if (-60.0..=12.).contains(&value) => Ok(Entry::Value(value)),
        ("float", _) if knob => Ok(Entry::Value(value)),
        ("display", _) if knob && text.len() <= 16 => Ok(Entry::Display(text)),
        ("position", _) if knob && (0.0..=1.).contains(&value) => Ok(Entry::Position(value)),
        ("bypass", [0..=1, 4, 2]) if value == 0. || value == 1. => Ok(Entry::Integer(value as u32)),
        ("choice", _) if knob && value.fract() == 0. && (0.0..=30.).contains(&value) => {
            Ok(Entry::Integer(value as u32))
        }
        _ => anyhow::bail!("unsupported H90 working address, mode or value"),
    }
}

// A scalar can be omitted at zero and a string can change length. Offsets
// consequently move. Reject unknown columns, overlaps and nonzero padding
// before comparing the typed fields of a variable-layout table.
fn layout(b: &Buffer<'_>, table: usize, widths: &[usize]) -> Result<()> {
    let vt = usize::try_from(table as i64 - i64::from(i32::from_le_bytes(b.read(table)?)))?;
    let header = usize::from(u16::from_le_bytes(b.read(vt)?));
    let size = usize::from(u16::from_le_bytes(b.read(vt + 2)?));
    ensure!(
        (4..=32).contains(&size)
            && header <= 4 + widths.len() * 2
            && (vt + header <= table || table + size <= vt),
        "unexpected H90 working table layout"
    );
    let mut used = 15u32;
    for (i, &width) in widths.iter().enumerate() {
        if let Some(pos) = b.field_pos(table, i, width)? {
            let mask = ((1u32 << width) - 1) << (pos - table);
            ensure!(mask & used == 0, "overlapping H90 working fields");
            used |= mask;
        }
    }
    ensure!(
        b.slice(table, size)?
            .iter()
            .enumerate()
            .all(|(i, &byte)| used & (1 << i) != 0 || byte == 0),
        "unknown data in H90 working table"
    );
    Ok(())
}

fn address(b: &Buffer<'_>, t: usize) -> Result<Address> {
    layout(b, t, &[1, 1, 4, 4, 4])?;
    Ok([b.byte(t, 0)?.into(), b.byte(t, 1)?.into(), b.uint(t, 2)?])
}

/// Reparse the compressed command and require a single matching property.
pub(in crate::h90) fn encode(at: Address, value: f32, mode: &str) -> Result<(Vec<u8>, String)> {
    let body = crate::h90::builder::live_knob_edit(at, entry(at, value, mode)?);
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&body)?;
    let frame = wire::frame_body(3, EDIT, encoder.finish()?);
    let (kind, bytes) = wire::decode(&frame, &mut 512)?;
    let b = Buffer(&bytes);
    let row = b.required(b.payload(EDIT)?, 0)?;
    let p = b.tables(row, 3, 1)?[0];
    let cell = b.required(p, 2)?;
    let scalar = b.uint(cell, 0)?;
    let key = (b.uint(p, 0)?, b.byte(p, 1)?);
    ensure!(
        kind == EDIT
            && bytes == body
            && address(&b, row)? == at
            && b.field(row, 4)?.is_none()
            && match entry(at, value, mode)? {
                Entry::Value(v) => key == (0, 1) && scalar == v.to_bits(),
                Entry::Position(v) => key == (1, 1) && scalar == v.to_bits(),
                Entry::Integer(v) => key == (0, 3) && scalar == v,
                Entry::Display(s) => key == (2, 2) && b.text(cell, 0)? == s,
            },
        "invalid H90 working command round trip"
    );
    Ok((frame, digest(&body)))
}

#[derive(Clone, Debug, PartialEq)]
enum Property {
    Float(u32),
    Integer(u32),
    Text(Option<String>),
}

impl Property {
    fn number(&self) -> Option<f32> {
        match self {
            Self::Float(v) => Some(f32::from_bits(*v)),
            Self::Integer(v) => Some((*v as i32) as f32),
            Self::Text(_) => None,
        }
    }

    fn text(&self) -> Option<&str> {
        match self {
            Self::Text(Some(s)) => Some(s.trim()),
            _ => None,
        }
    }
}

type Fields = BTreeMap<i32, Property>;

fn fields(b: &Buffer<'_>, row: usize) -> Result<Fields> {
    let mut out = Fields::new();
    for p in b.tables(row, 3, 128)? {
        layout(b, p, &[4, 1, 4])?;
        let key = b.uint(p, 0)? as i32;
        let cell = b.required(p, 2)?;
        layout(b, cell, &[4])?;
        let value = match b.byte(p, 1)? {
            1 => {
                let word = b.uint(cell, 0)?;
                ensure!(
                    f32::from_bits(word).is_finite(),
                    "nonfinite H90 live property"
                );
                Property::Float(word)
            }
            2 => Property::Text(if b.field(cell, 0)?.is_none() {
                None
            } else {
                Some(b.text(cell, 0)?)
            }),
            3 => Property::Integer(b.uint(cell, 0)?),
            _ => anyhow::bail!("unknown H90 working property type"),
        };
        ensure!(
            out.insert(key, value).is_none(),
            "duplicate H90 working property"
        );
    }
    Ok(out)
}

fn describe(at: Address, values: &Fields) -> Option<Row> {
    describe_sample(at, values, false)
}

// Some legacy Mix knobs report the next f32 above the declared maximum
// after reversing position 1.0. Read this only to diagnose a stopped
// reversal and check a correction. Never offer it as an editable value.
fn describe_sample(at: Address, values: &Fields, recovery: bool) -> Option<Row> {
    let string = |k| {
        values
            .get(&k)?
            .text()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let number = |k| match values.get(&k)? {
        Property::Float(bits) => Some(f32::from_bits(*bits)),
        _ => None,
    };
    let integer = |k| match values.get(&k)? {
        Property::Integer(n) => Some(*n),
        _ => None,
    };
    let object = string(-65526)?;
    let name = string(-65536)?;
    let min = number(-65535)?;
    let max = number(-65534)?;
    let widget = integer(-65520)?;
    let value = values.get(&0)?.number()?;
    let float = number(0).is_some();
    let overshoot = recovery
        && matches!(at, [0..=1, 6, 0])
        && widget == 31
        && float
        && name == "Mix"
        && object == "tjknobs-knob10"
        && (min, max) == (0., 100.)
        && value == max.next_up()
        && number(1) == Some(1.)
        && values.get(&2)?.text() == Some("100");
    if !overshoot && !(min < max && (min..=max).contains(&value)) {
        return None;
    }
    let position = number(1).filter(|v| (0.0..=1.0).contains(v));
    let linked = values.contains_key(&1);
    if linked && position.is_none() {
        return None;
    }
    let mut choices = Vec::new();
    let (display, tempo) = match (at, widget, float) {
        ([0..=1, 4, 0 | 1], 1, true)
            if !linked
                && min == -60.
                && max == 12.
                && crate::h90::comparison::performance::object(4, at[2])
                    == Some(object.as_str()) =>
        {
            (None, false)
        }
        ([0..=1, 4, 2], 45, false)
            if object == "alg-bypass-obj" && min == 0. && max == 1. && !linked =>
        {
            let status = match integer(0)? {
                0 => "Active",
                1 => "Bypass",
                _ => return None,
            };
            if !matches!(values.get(&2), Some(Property::Text(Some(s))) if s == "Bypass")
                || !matches!(values.get(&3), Some(Property::Text(Some(s))) if s == status)
            {
                return None;
            }
            (Some(status.to_owned()), false)
        }
        ([0..=1, 6, 0..=35], 1, true) if values.range(1..).next().is_none() => (None, false),
        ([0..=1, 6, 0..=35], 19, false)
            if values.range(1..).next().is_none()
                && min == 0.
                && max.fract() == 0.
                && max <= 30. =>
        {
            let Property::Text(Some(menu)) = values.get(&-65529)? else {
                return None;
            };
            for option in menu.split(',') {
                if option.is_empty()
                    || option.trim() != option
                    || option.chars().any(char::is_control)
                    || choices.iter().any(|v| v == option)
                {
                    return None;
                }
                choices.push(option.to_owned());
            }
            if choices.len() != max as usize + 1 {
                return None;
            }
            (None, false)
        }
        ([0..=1, 6, 0..=35], 31, true) if linked => (Some(string(2)?), false),
        ([0..=1, 6, 0..=35], 42, true) if linked => (
            Some(string(3)?),
            integer(4) != Some(0) || integer(2).is_none(),
        ),
        _ => return None,
    };
    // A position test needs the complete legacy shape and its declared
    // position bounds. Extra columns (including a dormant subdivision)
    // cannot silently enter that path even if the scalar happens to match.
    let legacy_position = widget == 31
        && values.keys().copied().eq([
            -65536, -65535, -65534, -65533, -65532, -65531, -65526, -65522, -65521, -65520, -65518,
            -65515, -65514, 0, 1, 2, 3,
        ])
        && number(-65532).is_some()
        && string(-65531).is_some()
        && number(-65522) == Some(0.)
        && number(-65521) == Some(1.)
        && integer(-65518) == Some(2)
        && values[&-65515].text() == Some("Effect")
        && integer(-65514) == Some(1)
        && values[&3].text() == Some(name.as_str());
    Some(Row {
        address: at,
        object,
        name,
        value,
        min,
        max,
        resolution: number(-65533),
        widget,
        position,
        display,
        choices,
        float,
        tempo,
        legacy_position,
        default: values
            .get(&-65532)
            .and_then(Property::number)
            .filter(|v| (min..=max).contains(v)),
    })
}

pub(in crate::h90) fn rows(body: &[u8]) -> Result<Vec<Row>> {
    readback_rows(body, false)
}

pub(in crate::h90) fn readback_rows(body: &[u8], recovery: bool) -> Result<Vec<Row>> {
    // Check that every other field can participate in comparison before
    // offering even one candidate. The hardware readback is too late.
    let snapshot = Snapshot::read(body)?;
    snapshot.metadata()?;
    for bank in 1..=2 {
        snapshot.targets(bank)?;
    }
    let mut result = Vec::new();
    for (at, row) in snapshot.controls()? {
        snapshot.mappings(row)?;
        let properties = fields(&snapshot.b, row)?;
        if matches!(at, [0..=1, 4 | 6, _])
            && let Some(choice) = describe_sample(at, &properties, recovery)
        {
            result.push(choice);
        }
    }
    Ok(result)
}

// The edit marker changes the header. The four child references, all
// controller records and the metadata suffix remain independently checked.
struct Snapshot<'a> {
    b: Buffer<'a>,
    program: usize,
    slot: u32,
    start: usize,
    offsets: [usize; 4],
}

impl<'a> Snapshot<'a> {
    fn read(bytes: &'a [u8]) -> Result<Self> {
        check_size(bytes)?;
        let b = Buffer(bytes);
        let payload = b.payload(WORKING)?;
        let slot = b.uint(payload, 1)?;
        let program = b.required(payload, 0)?;
        layout(&b, b.follow(0)?, &[1, 4])?;
        layout(&b, payload, &[4, 4])?;
        layout(&b, program, &[4, 4, 4, 4, 1])?;
        let (shape, len): (&[u16], usize) = if b.field_pos(program, 4, 1)?.is_some() {
            ensure!(b.byte(program, 4)? == 1, "unexpected H90 edit marker");
            (&[14, 24, 8, 12, 16, 20, 7], 24)
        } else {
            (&[12, 20, 4, 8, 12, 16], 20)
        };
        ensure!(
            slot < 99
                && b.has_shape(b.follow(0)?, &[8, 12, 7, 8])?
                && (b.has_shape(payload, &[8, 12, 4, 8])?
                    || b.has_shape(payload, &[8, 14, 4, 8])?)
                && b.has_shape(program, shape)?,
            "unsupported H90 working layout"
        );
        let start = program + len;
        let mut offsets = [0; 4];
        for (i, target) in offsets.iter_mut().enumerate() {
            *target = b
                .required(program, i)?
                .checked_sub(start)
                .context("unexpected H90 working offset")?;
        }
        Ok(Self {
            b,
            program,
            slot,
            start,
            offsets,
        })
    }

    fn metadata(&self) -> Result<&[u8]> {
        let meta = self.b.required(self.program, 0)?;
        self.b.routing_metadata(meta)?;
        let suffix = meta.checked_sub(26).context("short H90 metadata")?;
        ensure!(
            self.b.number(meta)? == 26 && suffix > self.start,
            "unrecognized H90 metadata location"
        );
        Ok(&self.b.0[suffix..])
    }

    fn controls(&self) -> Result<BTreeMap<Address, usize>> {
        let mut out = BTreeMap::new();
        for t in self.b.tables(self.program, 1, 1024)? {
            ensure!(
                out.insert(address(&self.b, t)?, t).is_none(),
                "duplicate H90 control"
            );
        }
        Ok(out)
    }

    fn targets(&self, bank: usize) -> Result<serde_json::Value> {
        let widths: &[usize] = if bank == 1 {
            &[4, 1, 1, 4]
        } else {
            &[4, 1, 1, 1, 1, 4]
        };
        for row in self.b.tables(self.program, bank + 1, 6)? {
            layout(&self.b, row, widths)?;
        }
        self.b.target_objects(self.program, bank, true)
    }

    fn mappings(&self, row: usize) -> Result<&[u8]> {
        let Some(pos) = self.b.field(row, 4)? else {
            return Ok(&[]);
        };
        let n = self.b.number(pos)?;
        ensure!((1..=4).contains(&n), "unsupported H90 assignment count");
        self.b.slice(pos + 4, n * 36)
    }
}

/// A reversal must restore every byte beyond the marker-bearing header.
pub(in crate::h90) fn same(a: &[u8], b: &[u8]) -> Result<()> {
    let a = Snapshot::read(a)?;
    let b = Snapshot::read(b)?;
    ensure!(
        a.slot == b.slot && a.offsets == b.offsets && a.b.0[a.start..] == b.b.0[b.start..],
        "H90 working data was not fully restored"
    );
    Ok(())
}

// A bipolar display can store a whole number or the result of separate
// f32 scale and offset operations. Re-entering the same position can
// recompute it with a single rounding. Identify the two exact paths here.
// A matching display or a small difference alone never proves restoration.
pub(in crate::h90) fn position_residue(position: Option<f32>, exact: f32) -> Option<f32> {
    let pos = position?;
    let scalar = (f64::from(pos) * 200. - 100.) as f32;
    let scaled = pos * 200.0;
    ((exact.fract() == 0. || exact == scaled - 100.0)
        && (-100.0..=100.).contains(&exact)
        && pos == ((f64::from(exact) + 100.) / 200.) as f32
        && exact != scalar)
        .then_some(scalar)
}

pub(in crate::h90) fn residue_pair(original: &Row, actual: &Row) -> bool {
    original.widget == 31
        && actual.widget == 31
        && original.address == actual.address
        && (original.min, original.max) == (actual.min, actual.max)
        // Some nonlinear Mix widgets recompute a nearby position after
        // decoding the scalar. These bounds only identify a failed
        // reversal for review. Restoration still requires byte equality.
        && original.position.zip(actual.position).is_some_and(|(a,b)|
            a.to_bits().abs_diff(b.to_bits())<=2)
        && original.display == actual.display
        && ((original.min == -100.
            && original.max == 100.
            && position_residue(original.position, original.value) == Some(actual.value))
            || original.value.to_bits().abs_diff(actual.value.to_bits()) == 1
            || (original.name=="Mix" && original.name==actual.name
                && original.object=="tjknobs-knob10" && original.object==actual.object
                && original.address[1..]==[6,0]
                && (original.min,original.max)==(0.,100.)
                && original.position==actual.position
                && original.value.fract()==0.
                && original.value.to_bits().abs_diff(actual.value.to_bits()) == 2))
}

fn gate_format(row: &Row, fields: &Fields) -> bool {
    let expected = if row.value == -100. {
        "Gate Thresh: Off"
    } else {
        "Gate Thresh: %.1f dB"
    };
    row.address[1..] == [6, 10]
        && row.object == "threshold-obj"
        && row.name == "Gate Thresh"
        && row.widget == 1
        && row.float
        && (row.min, row.max) == (-100., 0.)
        && matches!(fields.get(&-65530),Some(Property::Text(Some(text))) if text==expected)
}

fn check_target(at: Address, before: &mut Fields, after: &mut Fields, expected: f32) -> Result<()> {
    let old = describe_sample(at, before, true).context("unsupported H90 working control")?;
    let new = describe_sample(at, after, true).context("missing H90 working control after edit")?;
    ensure!(
        new.value.to_bits() == expected.to_bits()
            && (old.value != new.value || old.position != new.position)
            && old.float == new.float
            && !new.tempo
            && !old.tempo,
        "H90 working readback differs from requested value"
    );
    let dynamic: &[i32] = match old.widget {
        31 if old.float => &[0, 1, 2],
        1 if gate_format(&old, before) && gate_format(&new, after) => &[0, -65530],
        1 if old.float => &[0],
        19 if !old.float && !old.choices.is_empty() && old.choices == new.choices => &[0],
        // Both descriptions already matched the exact integer/status pair.
        // The notification itself reports only the changed integer.
        45 if at[1..] == [4, 2] => &[0, 3],
        _ => anyhow::bail!("unreviewed H90 live widget"),
    };
    if old.position.is_some() {
        ensure!(
            old.position != new.position || residue_pair(&new, &old),
            "H90 position did not respond to the value change"
        );
    }
    for key in dynamic {
        before
            .remove(key)
            .context("missing prior working property")?;
        after
            .remove(key)
            .context("missing updated working property")?;
    }
    Ok(())
}

pub(in crate::h90) fn changed(
    before: &[u8],
    after: &[u8],
    at: Address,
    expected: f32,
) -> Result<()> {
    let mut found = false;
    differences(before, after, |key, _, _| {
        ensure!(
            key == at,
            "unrelated H90 working property changed at {key:?}"
        );
        found = true;
        Ok(Delta::Normal(expected))
    })?;
    ensure!(found, "missing H90 working edit");
    Ok(())
}

// Preserve all typed fields, including the untrimmed display and the exact
// position bits. A scalar alone cannot prove a hand-restored control.
#[derive(Clone, Debug)]
pub(in crate::h90) struct Sample {
    pub row: Row,
    properties: Fields,
}

impl Sample {
    fn read(at: Address, properties: &Fields) -> Result<Self> {
        let row = describe(at, properties).context("unsupported manual H90 control")?;
        Ok(Self {
            row,
            properties: properties.clone(),
        })
    }

    /// A normalized position is distinct from the scalar and subdivision.
    /// Never extrapolate a position axis from a displayed time.
    pub(in crate::h90) fn position_shape(&self) -> bool {
        let fields = &self.properties;
        self.row.float
            && !self.row.tempo
            && self.row.position.is_some()
            && self.row.resolution.is_some_and(|r| r.is_finite() && r > 0.)
            && self
                .row
                .display
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty() && !s.chars().any(char::is_control))
            && fields.get(&-65522) == Some(&Property::Float(0f32.to_bits()))
            && fields.get(&-65521) == Some(&Property::Float(1f32.to_bits()))
            && match self.row.widget {
                31 => {
                    fields.range(0..).map(|(&k, _)| k).eq(0..=2)
                        || (fields.range(0..).map(|(&k, _)| k).eq(0..=3)
                            && fields.get(&3).and_then(Property::text)
                                == Some(self.row.name.as_str()))
                }
                42 => {
                    fields.range(0..).map(|(&k, _)| k).eq(0..=4)
                        && self.time_subdivision().is_some()
                }
                _ => false,
            }
    }

    /// For an object grid compare the original typed metadata, including
    /// both titles, the entire ordered list and its untrimmed display.
    pub(in crate::h90) fn object_grid_metadata(
        &self,
        grid: &crate::h90::profile::ObjectGrid,
        label: &str,
    ) -> bool {
        let p = &self.properties;
        let raw = |key| match p.get(&key) {
            Some(Property::Text(Some(s))) => Some(s.as_str()),
            _ => None,
        };
        self.position_shape()
            && p.len() == 19
            && raw(-65536) == Some(label)
            && raw(3) == Some(label)
            && raw(-65526).and_then(|s| s.strip_suffix("-obj")) == Some(grid.key)
            && raw(-65531) == Some(grid.key)
            && raw(-65530) == Some("%s %+3.0f%%")
            && raw(-65529) == Some(grid.labels)
            && raw(-65515) == Some(grid.section)
            && raw(2).is_some_and(|display| grid.labels.split(',').any(|s| s == display))
            && p.get(&-65520) == Some(&Property::Integer(31))
            && [-65518, -65514]
                .iter()
                .all(|k| p.get(k) == Some(&Property::Integer(3)))
            && [-65535, -65532]
                .iter()
                .all(|k| p.get(k) == Some(&Property::Float(0)))
            && p.get(&-65534) == Some(&Property::Float(f32::from(grid.maximum).to_bits()))
            && p.get(&-65533) == Some(&Property::Float((1. / f32::from(grid.ticks)).to_bits()))
    }

    pub(in crate::h90) fn time_subdivision(&self) -> Option<u32> {
        match (
            self.row.widget,
            self.properties.get(&2)?,
            self.properties.get(&4)?,
        ) {
            (42, Property::Integer(index @ 0..=31), Property::Integer(0)) => Some(*index),
            _ => None,
        }
    }

    pub(in crate::h90) fn matches(&self, other: &Self) -> bool {
        self.row.address == other.row.address && self.properties == other.properties
    }

    pub(in crate::h90) fn original(body: &[u8], address: Address) -> Result<Self> {
        let s = Snapshot::read(body)?;
        let at = *s
            .controls()?
            .get(&address)
            .context("missing original H90 control")?;
        Self::read(address, &fields(&s.b, at)?)
    }

    pub(in crate::h90) fn matches_original(&self, body: &[u8]) -> Result<bool> {
        Ok(self.matches(&Self::original(body, self.row.address)?))
    }
}

/// A read-only refresh has no requested step or event packet. Require a
/// real scalar change for each observed edit, then enforce the same exact
/// property, assignment, routing and layout checks as a reviewed write.
pub(in crate::h90) fn manual_changes(before: &[u8], after: &[u8]) -> Result<Vec<(Sample, Sample)>> {
    save_changes(before, after, None)
}

/// Only the proven TremoloVerb depth movement can also change the two
/// exact knob labels. An ordinary manual refresh never opts in.
pub(in crate::h90) fn save_changes(
    before: &[u8],
    after: &[u8],
    depth: Option<&[Sample; 2]>,
) -> Result<Vec<(Sample, Sample)>> {
    let mut changes = Vec::new();
    differences(before, after, |key, old, new| {
        let prior = Sample::read(key, old)?;
        let next = Sample::read(key, new)?;
        let value = next.row.value;
        ensure!(
            prior.row.value != value,
            "H90 position or display changed without its value"
        );
        if next.row.widget == 31 {
            // A rounding correction at an identical position belongs to
            // the reviewed reversal path, never a new manual observation.
            ensure!(
                prior.row.position != next.row.position,
                "H90 manual position did not change with its value"
            );
            ensure!(
                matches!(new.get(&2), Some(Property::Text(Some(s))) if !s.chars().any(char::is_control)),
                "invalid H90 manual display"
            );
        }
        let mode = if depth.is_some_and(|d| d[0].matches(&prior) && d[1].matches(&next)) {
            Delta::TremoloDepth
        } else {
            Delta::Normal(value)
        };
        changes.push((prior, next));
        Ok(mode)
    })?;
    ensure!(
        !changes.is_empty() || before == after,
        "unexplained H90 working data change"
    );
    Ok(changes)
}

/// A timed position exercise is the only path allowed to observe widget
/// 42 as a change. Keep direct edits, manual refresh and the interrupted
/// pre-delay replay independent of this check.
pub(in crate::h90) fn position_change(
    before: &[u8],
    after: &[u8],
    address: Address,
) -> Result<(Sample, Sample)> {
    let pair = position_observation(before, after, address)?;
    ensure!(
        pair.0.row.widget != 42 || pair.0.row.display != pair.1.row.display,
        "H90 timing position did not change the display"
    );
    Ok(pair)
}

/// Some time steps are smaller than the display resolution. This observed
/// pair can identify an outstanding movement, never prove a new edit point.
pub(in crate::h90) fn position_observation(
    before: &[u8],
    after: &[u8],
    address: Address,
) -> Result<(Sample, Sample)> {
    if Sample::original(before, address)?.row.widget != 42 {
        let mut changes = manual_changes(before, after)?;
        ensure!(changes.len() == 1, "expected one H90 position change");
        return changes.pop().context("missing H90 position change");
    }
    let mut result = None;
    differences(before, after, |at, old, new| {
        ensure!(
            at == address && result.is_none(),
            "unrelated H90 timing change"
        );
        result = Some((Sample::read(at, old)?, Sample::read(at, new)?));
        Ok(Delta::TimePosition)
    })?;
    result.context("missing H90 timing position change")
}

fn time_position(at: Address, old: &mut Fields, new: &mut Fields) -> Result<()> {
    let start = Sample::read(at, old)?;
    let stop = Sample::read(at, new)?;
    ensure!(
        start.time_subdivision().is_some()
            && start.time_subdivision() == stop.time_subdivision()
            && start.position_shape()
            && stop.position_shape()
            && start.row.value != stop.row.value
            && start.row.position != stop.row.position
            // Row labels are trimmed. Without a display notification the
            // original untrimmed property must also be identical.
            && (start.row.display != stop.row.display || old.get(&3) == new.get(&3)),
        "H90 time, position, display or dormant subdivision did not match"
    );
    for k in [0, 1, 3] {
        old.remove(&k)
            .context("missing original H90 timing field")?;
        new.remove(&k).context("missing changed H90 timing field")?;
    }
    Ok(())
}

fn stopped_timing_pair(start: &Sample, stop: &Sample) -> Result<()> {
    let mut expected = start.clone();
    expected
        .properties
        .insert(0, Property::Float(stop.row.value.to_bits()));
    ensure!(
        start.position_shape()
            && start.time_subdivision().is_some()
            && stop.position_shape()
            && start.row.value.is_normal()
            && stop.row.value.is_normal()
            && stop.row.value == start.row.value.next_down()
            && expected.matches(stop),
        "expected exactly one lower H90 timing scalar at the unchanged position and display"
    );
    Ok(())
}

/// Evidence for a discard only. Compare both typed values and the complete
/// working layout outside the marker and the one stopped scalar.
pub(in crate::h90) fn stopped_timing_scalar(
    before: &[u8],
    after: &[u8],
    at: Address,
) -> Result<()> {
    stopped_timing_pair(
        &Sample::original(before, at)?,
        &Sample::original(after, at)?,
    )?;
    // Locate the typed scalar cell instead of allowing a byte difference
    // anywhere else in this program, including unparsed fields or padding.
    let original = Snapshot::read(before)?;
    let observed = Snapshot::read(after)?;
    let scalar = |s: &Snapshot<'_>| -> Result<usize> {
        let control = *s
            .controls()?
            .get(&at)
            .context("missing H90 timing control")?;
        ensure!(s.mappings(control)?.is_empty(), "mapped H90 timing control");
        for p in s.b.tables(control, 3, 128)? {
            if s.b.uint(p, 0)? == 0 {
                let cell = s.b.required(p, 2)?;
                return s
                    .b
                    .field_pos(cell, 0, 4)?
                    .context("missing H90 timing scalar");
            }
        }
        anyhow::bail!("missing H90 timing scalar")
    };
    let a = scalar(&original)?;
    let b = scalar(&observed)?;
    ensure!(
        original.slot == observed.slot
            && original.offsets == observed.offsets
            && a >= original.start
            && b >= observed.start
            && before[original.start..a] == after[observed.start..b]
            && before[a + 4..] == after[b + 4..],
        "other H90 working data changed during the stopped position exercise"
    );
    Ok(())
}

enum Delta {
    Normal(f32),
    TimePosition,
    MicroPitchLabel(f32),
    TremoloDepth,
    InterruptedDelay,
}

const PRE_DELAY: Address = [1, 6, 5];

// A direct change to an unsynced control also changed the dormant
// subdivision. This one failed exercise may only be discarded by a
// return to its starting program. No ordinary write accepts this delta.
fn stopped_delay_fields(at: Address, old: &mut Fields, new: &mut Fields) -> Result<()> {
    let start = describe(at, old).context("missing original H90 pre-delay")?;
    let observed = describe(at, new).context("missing stopped H90 pre-delay")?;
    ensure!(
        at == PRE_DELAY
            && start.object == "pdly-obj"
            && start.name == "Pre Delay"
            && start.widget == 42
            && start.resolution == Some(1.)
            && (start.min, start.max) == (1., 999.)
            && start.value == start.max
            && start.position == Some(1.)
            && !start.tempo
            && !observed.tempo
            && observed.value == start.max - 1.
            && observed.position.is_some_and(|p| p > 0. && p < 1.)
            && old.get(&2) == Some(&Property::Integer(0))
            && new.get(&2) == Some(&Property::Integer(22))
            && old.get(&3) == Some(&Property::Text(Some("999 ms".into())))
            && new.get(&3) == Some(&Property::Text(Some("998 ms".into()))),
        "not the interrupted H90 pre-delay transition"
    );
    for k in 0..=3 {
        old.remove(&k)
            .context("missing original H90 delay property")?;
        new.remove(&k)
            .context("missing changed H90 delay property")?;
    }
    Ok(())
}

pub(in crate::h90) fn interrupted_delay(before: &[u8], after: &[u8], events: &[u8]) -> Result<()> {
    let mut found = false;
    differences(before, after, |at, _, _| {
        ensure!(
            at == PRE_DELAY,
            "unrelated change in interrupted H90 exercise"
        );
        found = true;
        Ok(Delta::InterruptedDelay)
    })?;
    ensure!(found, "missing H90 pre-delay delta");
    feedback_checked(events, after, PRE_DELAY, 998., Feedback::Delay)
}

fn differences(
    before: &[u8],
    after: &[u8],
    expected: impl FnMut(Address, &Fields, &Fields) -> Result<Delta>,
) -> Result<()> {
    let a = Snapshot::read(before)?;
    let b = Snapshot::read(after)?;
    ensure!(
        a.slot == b.slot && a.metadata()? == b.metadata()?,
        "H90 program, effect or routing changed during edit"
    );
    compare_controls(&a, &b, expected)
}

/// Verify a newly recalled copy against the accepted working sound. The
/// caller independently binds both selections and the new saved identities.
/// Neither a different slot nor an edit marker may mask a changed property.
pub(in crate::h90) fn same_controls(before: &[u8], after: &[u8]) -> Result<()> {
    let a = Snapshot::read(before)?;
    let b = Snapshot::read(after)?;
    let route = |s: &Snapshot<'_>| s.b.routing_metadata(s.b.required(s.program, 0)?);
    ensure!(route(&a)? == route(&b)?, "H90 routing changed on recall");
    compare_controls(&a, &b, |key, _, _| {
        anyhow::bail!("H90 working properties changed on recall at {key:?}")
    })
}

/// Inspect a failed copy, never validate it. The caller binds each program
/// identity independently, as for same_controls. Only typed knob values can
/// differ. In particular, a linked subdivision is distinct from its display.
pub(in crate::h90) fn recall_differences(
    before: &[u8],
    after: &[u8],
) -> Result<Vec<serde_json::Value>> {
    let report = recall_changes(before, after)?;
    ensure!(!report.is_empty(), "no H90 knob differences on recall");
    Ok(report)
}

/// A later observation of a failed save may reproduce the audition exactly.
pub(in crate::h90) fn recall_changes(
    before: &[u8],
    after: &[u8],
) -> Result<Vec<serde_json::Value>> {
    let a = Snapshot::read(before)?;
    let b = Snapshot::read(after)?;
    let route = |s: &Snapshot<'_>| s.b.routing_metadata(s.b.required(s.program, 0)?);
    ensure!(route(&a)? == route(&b)?, "H90 routing changed on recall");
    let mut report = Vec::new();
    visit_differences(&a, &b, |at, old, new| {
        report.push(recall_knob(at, &old, &new)?);
        Ok(())
    })?;
    Ok(report)
}

fn recall_knob(at: Address, old: &Fields, new: &Fields) -> Result<serde_json::Value> {
    use serde_json::json;

    ensure!(
        matches!(at, [0..=1, 6, 0..=35]) && old.keys().eq(new.keys()),
        "unexpected H90 recall property set at {at:?}"
    );
    let original = describe(at, old).context("unknown original H90 knob")?;
    let recalled = describe(at, new).context("unknown recalled H90 knob")?;
    ensure!(
        original.widget == recalled.widget
            && old.iter().all(|(&key, value)| {
                if (original.widget, key) == (31, 3) {
                    // Some legacy controls repeat their exact name after the display.
                    value.text() == Some(original.name.as_str()) && new[&key] == *value
                } else if key < 0 || (key == 4 && original.widget == 42) {
                    new[&key] == *value
                } else {
                    matches!(
                        (original.widget, key),
                        (1 | 19, 0) | (31, 0..=2) | (42, 0..=3)
                    )
                }
            }),
        "unexpected H90 recall metadata at {at:?}"
    );
    let mut row = json!({"address":at,"control":original.name,"object":original.object});
    if original.widget == 42 {
        for fields in [old, new] {
            ensure!(
                matches!(fields.get(&2), Some(Property::Integer(0..=31)))
                    && matches!(fields.get(&4), Some(Property::Integer(0 | 1))),
                "unknown H90 linked knob mode"
            );
        }
        row["tempo_sync"] = original.tempo.into();
    }
    let mut changes = Vec::new();
    for (&property, prior) in old.range(0..=3) {
        let observed = &new[&property];
        if prior == observed {
            continue;
        }
        let (before, after) = match (prior, observed) {
            (Property::Integer(a), Property::Integer(b)) => (json!(*a as i32), json!(*b as i32)),
            (Property::Float(a), Property::Float(b)) => {
                // fields() already rejects nonfinite values on both reads.
                (json!(f32::from_bits(*a)), json!(f32::from_bits(*b)))
            }
            (Property::Text(Some(a)), Property::Text(Some(b)))
                if !a.chars().chain(b.chars()).any(char::is_control) =>
            {
                (json!(a), json!(b))
            }
            _ => anyhow::bail!("unexpected H90 recall property type at {at:?}"),
        };
        changes.push(json!({"property":property,"before":before,"after":after}));
    }
    ensure!(!changes.is_empty(), "missing H90 knob property delta");
    row["changes"] = changes.into();
    Ok(row)
}

fn compare_controls(
    a: &Snapshot<'_>,
    b: &Snapshot<'_>,
    mut expected: impl FnMut(Address, &Fields, &Fields) -> Result<Delta>,
) -> Result<()> {
    visit_differences(a, b, |key, mut old, mut new| {
        match expected(key, &old, &new)? {
            Delta::TimePosition => time_position(key, &mut old, &mut new)?,
            Delta::Normal(value) => check_target(key, &mut old, &mut new, value)?,
            Delta::MicroPitchLabel(value) => {
                micropitch::check_labels(key, &mut old, &mut new, value)?
            }
            Delta::TremoloDepth => tremolo::check(key, &mut old, &mut new)?,
            Delta::InterruptedDelay => stopped_delay_fields(key, &mut old, &mut new)?,
        }
        ensure!(
            old == new,
            "unrelated H90 working property changed at {key:?}"
        );
        Ok(())
    })
}

fn visit_differences(
    a: &Snapshot<'_>,
    b: &Snapshot<'_>,
    mut visit: impl FnMut(Address, Fields, Fields) -> Result<()>,
) -> Result<()> {
    for i in 1..=2 {
        ensure!(
            a.targets(i)? == b.targets(i)?,
            "H90 controller targets changed during edit"
        );
    }
    let previous = a.controls()?;
    let current = b.controls()?;
    ensure!(
        previous.keys().eq(current.keys()),
        "H90 working control list changed"
    );
    for (key, row) in previous {
        let other = current[&key];
        let prior = a.mappings(row)?;
        ensure!(
            prior == b.mappings(other)?,
            "H90 controller assignment changed during edit"
        );
        let old = fields(&a.b, row)?;
        let new = fields(&b.b, other)?;
        if old != new {
            ensure!(prior.is_empty(), "H90 target has a controller mapping");
            visit(key, old, new)?;
        }
    }
    Ok(())
}

/// Confirm the exact edited address and all reported values against the
/// independent read. The second notification must name this program and slot.
pub(in crate::h90) fn feedback(
    events: &[u8],
    after: &[u8],
    at: Address,
    expected: f32,
) -> Result<()> {
    feedback_checked(events, after, at, expected, Feedback::Scalar)
}

/// A sub-display movement has two changed properties. The complete typed
/// snapshots must agree on the original nonempty display and subdivision.
pub(in crate::h90) fn rounded_time_feedback(
    events: &[u8],
    after: &[u8],
    sample: &Sample,
) -> Result<()> {
    feedback_checked(
        events,
        after,
        sample.row.address,
        sample.row.value,
        Feedback::RoundedTime,
    )
}

/// A position probe discovers a scalar and display together. Require an
/// independent notification of all three properties, including on replay.
pub(in crate::h90) fn position_feedback(
    events: &[u8],
    after: &[u8],
    sample: &Sample,
) -> Result<()> {
    feedback_checked(
        events,
        after,
        sample.row.address,
        sample.row.value,
        if sample.row.widget == 42 {
            Feedback::TimePosition
        } else {
            Feedback::Position
        },
    )
}

#[derive(Clone, Copy)]
enum Feedback {
    Scalar,
    Position,
    TimePosition,
    RoundedTime,
    Delay,
    Shape(Address),
    TremoloDepth,
}

fn feedback_checked(
    events: &[u8],
    after: &[u8],
    at: Address,
    expected: f32,
    expected_fields: Feedback,
) -> Result<()> {
    check_size(events)?;
    let observed = Snapshot::read(after)?;
    let controls = observed.controls()?;
    let mut frames = events.split_inclusive(|b| *b == 0xf7);
    let mut budget = crate::MAX_INPUT_BYTES;
    let (kind, delta) = wire::decode(
        frames.next().context("missing H90 edit feedback")?,
        &mut budget,
    )?;
    let (tag, marker) = wire::decode(
        frames.next().context("missing H90 marker feedback")?,
        &mut budget,
    )?;
    ensure!(
        kind == PROPERTIES && tag == MARKED && frames.next().is_none(),
        "unexpected H90 edit feedback sequence"
    );
    let b = Buffer(&marker);
    let msg = b.payload(MARKED)?;
    layout(&b, b.follow(0)?, &[1, 4])?;
    layout(&b, msg, &[4, 4])?;
    let meta = observed.b.required(observed.program, 0)?;
    ensure!(
        b.text(msg, 0)? == observed.b.text(meta, 0)? && b.uint(msg, 1)? == observed.slot,
        "H90 notification for a different program"
    );
    let b = Buffer(&delta);
    let envelope = b.payload(PROPERTIES)?;
    let list = b.required(envelope, 0)?;
    layout(&b, b.follow(0)?, &[1, 4])?;
    layout(&b, envelope, &[4])?;
    layout(&b, list, &[4])?;
    let mut seen = std::collections::BTreeSet::new();
    for t in b.tables(list, 0, 1024)? {
        let key = address(&b, t)?;
        ensure!(
            seen.insert(key) && b.field(t, 4)?.is_none(),
            "duplicate H90 notification or assignment payload"
        );
        let target = *controls
            .get(&key)
            .context("unknown H90 notification address")?;
        let notify = fields(&b, t)?;
        let actual = fields(&observed.b, target)?;
        match expected_fields {
            Feedback::TremoloDepth => ensure!(
                key == at && notify.keys().copied().eq([-65536, 0, 1, 2, 3]),
                "wrong H90 depth label or position feedback"
            ),
            Feedback::Shape(rate) => micropitch::notification(key, at, rate, &notify)?,
            Feedback::Position if key == at => ensure!(
                notify.keys().copied().eq(0..=2),
                "incomplete or extra H90 property notification"
            ),
            // Only the scalar, position and display are reported for a
            // time movement with an unchanged dormant subdivision. The
            // complete before/after check independently pins that field.
            Feedback::TimePosition => ensure!(
                key == at && notify.keys().copied().eq([0, 1, 3]),
                "incomplete or extra H90 timing position notification"
            ),
            Feedback::RoundedTime => ensure!(
                key == at && notify.keys().copied().eq([0, 1]),
                "expected only changed H90 timing scalar and position"
            ),
            Feedback::Delay => ensure!(
                key == at && notify.keys().copied().eq(0..=3),
                "incomplete or extra H90 property notification"
            ),
            _ => (),
        }
        ensure!(
            notify.iter().all(|(k, v)| actual.get(k) == Some(v)),
            "H90 feedback and working readback disagree"
        );
        if key == at {
            let row = describe_sample(key, &actual, true).context("unknown H90 target readback")?;
            ensure!(
                notify.contains_key(&0) && row.value.to_bits() == expected.to_bits(),
                "missing or incorrect H90 target notification"
            );
        } else if !matches!(expected_fields, Feedback::Shape(_)) {
            ensure!(
                !matches!(key[1], 4 | 6),
                "unexpected additional H90 effect feedback"
            );
        }
    }
    ensure!(seen.contains(&at), "missing H90 target notification");
    if let Feedback::Shape(rate) = expected_fields {
        ensure!(seen.contains(&rate), "missing H90 MicroPitch rate label");
    }
    Ok(())
}
