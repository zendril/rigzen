//! Read H90 program tables. Decode selected routing and assignment evidence separately.
mod assignments;
mod builder;
pub mod comparison;
pub mod edit;
pub mod effects;
pub mod factory;
mod general;
pub mod install;
pub(crate) mod models;
mod patch;
pub(crate) mod profile;
pub(crate) mod source;
pub use source::tone;
pub mod sysex;

use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{
    Serialize,
    de::{MapAccess, Visitor},
};
use serde_json::{Map, Value};
use std::{collections::BTreeMap, fmt};

#[derive(Serialize)]
pub struct Program {
    #[serde(skip)]
    pub(crate) native: Vec<u8>,
    // Loose files can lack identities. Keep them inspectable but never use
    // their labels as a substitute for matching native IDs.
    #[serde(skip)]
    id: Option<String>,
    #[serde(skip)]
    preset_ids: BTreeMap<char, String>,
    pub name: String,
    pub preset_labels: BTreeMap<char, String>,
    pub algorithm_data: BTreeMap<char, Map<String, Value>>,
}

// Keep archived Program projections unchanged. Only inspect and file
// comparison add the evidence derived from the program's native tables.
pub(crate) fn inspect<S: serde::Serializer>(
    program: &Option<Program>,
    s: S,
) -> std::result::Result<S::Ok, S::Error> {
    #[derive(Serialize)]
    struct Inspection<'a> {
        #[serde(flatten)]
        program: &'a Program,
        performance: Value,
    }
    program
        .as_ref()
        .map(|program| Inspection {
            program,
            performance: assignments::performance(program),
        })
        .serialize(s)
}

struct Buffer<'a>(&'a [u8]);

impl Buffer<'_> {
    fn slice(&self, pos: usize, len: usize) -> Result<&[u8]> {
        self.0
            .get(pos..)
            .and_then(|rest| rest.get(..len))
            .context("H90 offset out of bounds")
    }

    fn read<const N: usize>(&self, pos: usize) -> Result<[u8; N]> {
        Ok(self.slice(pos, N)?.try_into()?)
    }

    fn number(&self, pos: usize) -> Result<usize> {
        Ok(u32::from_le_bytes(self.read(pos)?) as usize)
    }

    fn follow(&self, pos: usize) -> Result<usize> {
        let delta = self.number(pos)?;
        ensure!(
            delta >= 4 && delta.is_multiple_of(4),
            "invalid relative offset"
        );
        let target = pos.checked_add(delta).context("offset overflow")?;
        self.slice(target, 4)?;
        Ok(target)
    }

    fn field_pos(&self, table: usize, index: usize, width: usize) -> Result<Option<usize>> {
        // Shared vtables can appear on either side of the object.
        let distance = i32::from_le_bytes(self.read(table)?);
        let vt = usize::try_from(table as i64 - i64::from(distance))?;
        self.slice(vt, 4)?;
        let size = u16::from_le_bytes(self.read(vt)?) as usize;
        let object = u16::from_le_bytes(self.read(vt + 2)?) as usize;
        ensure!(
            size >= 4 && size.is_multiple_of(2) && object >= 4,
            "invalid H90 table"
        );
        self.slice(vt, size)?;
        self.slice(table, object)?;
        let slot = 4 + index * 2;
        if slot >= size {
            return Ok(None);
        }
        let offset = u16::from_le_bytes(self.read(vt + slot)?) as usize;
        if offset == 0 {
            return Ok(None);
        }
        ensure!(
            offset >= 4 && offset.is_multiple_of(width) && offset + width <= object,
            "invalid H90 field"
        );
        Ok(Some(table + offset))
    }

    fn field(&self, table: usize, index: usize) -> Result<Option<usize>> {
        self.field_pos(table, index, 4)?
            .map(|p| self.follow(p))
            .transpose()
    }

    fn required(&self, table: usize, index: usize) -> Result<usize> {
        self.field(table, index)?.context("missing H90 field")
    }

    fn name(&self, table: usize) -> Result<String> {
        self.text(table, 1)
    }

    fn text(&self, table: usize, index: usize) -> Result<String> {
        let pos = self.required(table, index)?;
        let len = self.number(pos)?;
        ensure!(len <= 1024, "excessive H90 label length");
        let data = self.slice(pos + 4, len)?;
        ensure!(
            self.slice(pos + 4 + len, 1)? == [0],
            "unterminated H90 label"
        );
        Ok(std::str::from_utf8(data)?.to_owned())
    }

    fn algorithm_bytes(&self, pos: usize) -> Result<Vec<u8>> {
        let data = self.slice(pos + 4, self.number(pos)?)?;
        // Unlike a string, this vector includes the final NUL in its length.
        let encoded = data
            .strip_suffix(&[0])
            .context("unterminated H90 payload")?;
        Ok(STANDARD.decode(encoded)?)
    }

    fn algorithm(raw: &[u8]) -> Result<Map<String, Value>> {
        let mut decoder = serde_json::Deserializer::from_slice(raw);
        let fields = serde::Deserializer::deserialize_map(&mut decoder, UniqueFields)?;
        decoder.end()?;
        ensure!(
            fields.get("algorithm_name").is_some_and(Value::is_string),
            "missing algorithm name"
        );
        Ok(fields)
    }
}

// A repeated control name is ambiguous. Do not silently keep the last value.
struct UniqueFields;
impl<'de> Visitor<'de> for UniqueFields {
    type Value = Map<String, Value>;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an algorithm object")
    }
    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
        let mut fields = Map::new();
        while let Some((k, v)) = map.next_entry::<String, Value>()? {
            if fields.insert(k, v).is_some() {
                return Err(serde::de::Error::custom("duplicate algorithm field"));
            }
        }
        Ok(fields)
    }
}

pub fn parse(bytes: &[u8]) -> Result<Program> {
    let program = parse_native(bytes)?;
    ensure!(
        !program.algorithm_data.is_empty(),
        "no H90 algorithm payloads"
    );
    Ok(program)
}

// Saved program replies can include native empty placeholders.
fn parse_native(bytes: &[u8]) -> Result<Program> {
    parse_with(bytes, |b, pos| b.algorithm_bytes(pos))
}

fn parse_with(
    bytes: &[u8],
    payload: impl Fn(&Buffer<'_>, usize) -> Result<Vec<u8>>,
) -> Result<Program> {
    crate::check_size(bytes)?;
    let buf = Buffer(bytes);
    let root = buf.follow(0)?;
    let meta = buf.required(root, 0)?;
    let mut program = Program {
        native: bytes.to_vec(),
        id: buf.text(meta, 0).ok().filter(|s| !s.trim().is_empty()),
        preset_ids: BTreeMap::new(),
        name: buf.name(meta)?,
        preset_labels: BTreeMap::new(),
        algorithm_data: BTreeMap::new(),
    };
    for (index, side) in ['A', 'B'].into_iter().enumerate() {
        let preset = buf.required(meta, 3 + index)?;
        if let Ok(id) = buf.text(preset, 0)
            && !id.trim().is_empty()
        {
            program.preset_ids.insert(side, id);
        }
        let label = buf.name(preset)?;
        program.preset_labels.insert(side, label);
        let block = buf.required(root, 2 + index)?;
        if let Some(pos) = buf.field(block, 0)? {
            program
                .algorithm_data
                .insert(side, Buffer::algorithm(&payload(&buf, pos)?)?);
        }
    }
    Ok(program)
}
