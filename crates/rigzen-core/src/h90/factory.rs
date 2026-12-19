//! Read the H90 program library without changing the active playlist. Library
//! ordinals are local to this directory. They are never recall positions.
//! The library includes both factory and user sounds. A reference program
//! provides example settings, not evidence of an algorithm's defaults.
use super::{
    Buffer, Program, builder::Ids, install::DeviceProfile, models::BOOK, parse_with, sysex::wire,
};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const MAX_ROWS: usize = 8192;
const MAX_EXAMPLES: usize = 8;
const MAX_BYTES: usize = 32 * 1024 * 1024;

/// The effect directory's display order. A saved side may use a different
/// order or omit some objects, so bind to an object by name.
#[derive(Clone, PartialEq, Eq, serde::Serialize)]
pub struct ControlGroup {
    pub name: String,
    pub objects: Vec<String>,
}

impl ControlGroup {
    pub(super) fn decode(b: &Buffer<'_>, row: usize) -> Result<Vec<Self>> {
        let Some(groups) = b.field(row, 4)? else {
            return Ok(Vec::new());
        };
        ensure!(
            b.has_shape(groups, &[6, 8, 4])?,
            "invalid H90 control groups"
        );
        let mut labels = BTreeSet::new();
        let mut keys = BTreeSet::new();
        let mut result = Vec::new();
        for group in b.tables(groups, 0, 32)? {
            ensure!(
                b.has_shape(group, &[8, 12, 4, 8])?,
                "invalid H90 control group"
            );
            let name = b.text(group, 0)?;
            ensure!(
                !name.trim().is_empty()
                    && !name.chars().any(char::is_control)
                    && labels.insert(name.clone()),
                "ambiguous H90 control group"
            );
            let mut objects = Vec::new();
            for (i, item) in b.tables(group, 1, 32)?.into_iter().enumerate() {
                ensure!(
                    (b.has_shape(item, &[6, 8, 4])? || b.has_shape(item, &[8, 12, 8, 7])?)
                        && usize::from(b.byte(item, 1)?) == i,
                    "invalid H90 control order"
                );
                let key = b.text(item, 0)?;
                ensure!(
                    key.ends_with("-obj")
                        && key.len() > 4
                        && !key.chars().any(char::is_control)
                        && keys.insert(key.clone()),
                    "ambiguous H90 control object"
                );
                objects.push(key);
            }
            result.push(Self { name, objects });
        }
        Ok(result)
    }
}

struct Row {
    id: String,
    title: String,
    names: [String; 2],
}

/// Private capture data. Use `summary` for the non-identifying report.
pub struct Library {
    pub count: Vec<u8>,
    pub directory: Vec<u8>,
    pub programs: BTreeMap<u32, Vec<u8>>,
    profile: DeviceProfile,
    examples: usize,
    rows: BTreeMap<u32, Row>,
}

// These are the observed empty count request and full directory request.
// No pagination, arbitrary kind, or user-supplied program identifier.
fn count_request() -> Vec<u8> {
    wire::frame_body(
        1,
        0x61,
        vec![
            12, 0, 0, 0, 8, 0, 12, 0, 7, 0, 8, 0, 8, 0, 0, 0, 0, 0, 0, 0x61, 8, 0, 0, 0, 4, 0, 4,
            0, 4, 0, 0, 0,
        ],
    )
}

fn directory_request(count: u32) -> Vec<u8> {
    let mut body = vec![
        12, 0, 0, 0, 8, 0, 12, 0, 7, 0, 8, 0, 8, 0, 0, 0, 0, 0, 0, 0x65, 12, 0, 0, 0, 8, 0, 8, 0,
        0, 0, 4, 0, 8, 0, 0, 0,
    ];
    body.extend(count.to_le_bytes());
    wire::frame_body(1, 0x65, body)
}

fn reply(frame: &[u8], expected: u8, mode: u8) -> Result<Vec<u8>> {
    let (kind, body) = wire::decode(frame, &mut (2 * 1024 * 1024))?;
    ensure!(
        kind == expected && frame[4] == mode,
        "unexpected H90 library reply"
    );
    let b = Buffer(&body);
    let root = b.follow(0)?;
    ensure!(
        b.byte(root, 0)? == expected
            && (b.has_shape(root, &[8, 12, 7, 8])? || b.has_shape(root, &[8, 14, 7, 8])?),
        "invalid H90 library envelope"
    );
    Ok(body)
}

fn count_rows(frame: &[u8]) -> Result<u32> {
    let body = reply(frame, 0x62, 1)?;
    let b = Buffer(&body);
    let payload = b.payload(0x62)?;
    ensure!(
        b.has_shape(payload, &[8, 12, 4, 8])? || b.has_shape(payload, &[6, 8, 4])?,
        "unknown H90 library count layout"
    );
    let count = b.uint(payload, 0)?;
    ensure!(
        (1..=MAX_ROWS as u32).contains(&count),
        "invalid H90 library size"
    );
    Ok(count)
}

// The library also contains programs with a two-byte alignment gap behind
// the native root. The saved playlist reader separately checks the exact
// padding and vtable positions for that firmware representation.
fn native_file(frame: &[u8]) -> Result<Vec<u8>> {
    let body = reply(frame, 0x2f, 3)?;
    let b = Buffer(&body);
    let payload = b.payload(0x2f)?;
    ensure!(
        b.has_shape(payload, &[6, 8, 4])?,
        "invalid H90 library wrapper"
    );
    Ok(body[payload + 4..].to_vec())
}

fn directory_rows(
    profile: &DeviceProfile,
    count: u32,
    directory: &[u8],
) -> Result<BTreeMap<u32, Row>> {
    let body = reply(directory, 0x66, 3)?;
    let b = Buffer(&body);
    let payload = b.payload(0x66)?;
    ensure!(
        b.has_shape(payload, &[6, 8, 4])?,
        "unknown H90 library directory"
    );
    let rows = b.tables(payload, 0, MAX_ROWS)?;
    ensure!(rows.len() == count as usize, "H90 library count changed");
    let mut seen = BTreeSet::new();
    let mut result = BTreeMap::new();
    for (i, pos) in rows.into_iter().enumerate() {
        ensure!(
            b.has_shape(pos, &[12, 20, 4, 8, 12, 16])?,
            "unknown H90 library row"
        );
        let id = b.text(pos, 0)?;
        let title = b.name(pos)?;
        ensure!(
            wire::canonical_id(&id)
                && id != "00000000-0000-0000-0000-000000000000"
                && seen.insert(id.clone())
                && !title.trim().is_empty()
                && !title.chars().any(char::is_control),
            "invalid or ambiguous H90 library record"
        );
        let effect = |i| -> Result<String> {
            Ok(profile
                .effect_name(&b.text(pos, i)?)
                .context("unknown effect in H90 library")?
                .to_owned())
        };
        result.insert(
            u32::try_from(i + 1)?,
            Row {
                id,
                title,
                names: [effect(2)?, effect(3)?],
            },
        );
    }
    Ok(result)
}

fn legacy_payload(b: &Buffer<'_>, pos: usize) -> Result<Vec<u8>> {
    let encoded = b.slice(pos + 4, b.number(pos)?)?;
    // Earlier library entries count only the base64, while ordinary
    // saved exports count a trailing NUL as part of the vector.
    Ok(STANDARD.decode(encoded.strip_suffix(&[0]).unwrap_or(encoded))?)
}

pub(in crate::h90) fn algorithm_bytes(raw: &[u8], side: char) -> Result<Option<Vec<u8>>> {
    crate::check_size(raw)?;
    let b = Buffer(raw);
    let index = match side {
        'A' => 2,
        'B' => 3,
        _ => anyhow::bail!("invalid H90 side"),
    };
    let block = b.required(b.follow(0)?, index)?;
    b.field(block, 0)?
        .map(|pos| legacy_payload(&b, pos))
        .transpose()
}

pub(in crate::h90) fn program(raw: &[u8]) -> Result<Program> {
    let b = Buffer(raw);
    let root = b.follow(0)?;
    ensure!(
        (matches!(root, 4 | 16) && b.has_shape(root, &[12, 20, 4, 8, 12, 16])?)
            || (root == 16 && b.has_shape(root, &[12, 22, 4, 8, 12, 16])?),
        "unsupported native H90 library layout"
    );
    parse_with(raw, legacy_payload)
}

impl Row {
    fn effects(&self) -> impl Iterator<Item = &str> {
        self.names
            .iter()
            .enumerate()
            .filter(|(i, name)| **name != BOOK.thru.name && (*i == 0 || **name != self.names[0]))
            .map(|(_, name)| name.as_str())
    }

    fn check(&self, profile: &DeviceProfile, raw: &[u8]) -> Result<()> {
        let program = program(raw)?;
        let (ids, _) = Ids::read(raw)?;
        ensure!(
            self.id == ids.program && self.title == program.name,
            "H90 library program identity mismatch"
        );
        // Some newer effects have no legacy algorithm code or JSON body.
        // The catalog reference, not a zero code, identifies Thru.
        for (name, reference) in self.names.iter().zip(&ids.references) {
            ensure!(
                profile.effect_reference(name) == Some(reference.as_str()),
                "H90 library effect mismatch"
            );
        }
        Ok(())
    }
}

// Prefer pairs that satisfy two pending effects. Break ties by the first
// directory row and count a repeated effect in a program only once.
fn choose(rows: &BTreeMap<u32, Row>, examples: usize) -> BTreeSet<u32> {
    let mut picked = BTreeSet::new();
    let mut covered = BTreeMap::<&str, usize>::new();
    for goal in 1..=examples {
        loop {
            let mut best = None;
            let mut score = 0;
            for (&ordinal, row) in rows {
                if picked.contains(&ordinal) {
                    continue;
                }
                let gain = row
                    .effects()
                    .filter(|name| covered.get(name).copied().unwrap_or(0) < goal)
                    .count();
                if gain > score {
                    best = Some(ordinal);
                    score = gain;
                    if gain == 2 {
                        break;
                    }
                }
            }
            let Some(ordinal) = best else { break };
            picked.insert(ordinal);
            for name in rows[&ordinal].effects() {
                *covered.entry(name).or_default() += 1;
            }
        }
    }
    picked
}

impl Library {
    /// Reconstruct the selection from verified directory data. Missing,
    /// unexpected or substituted files fail before any examples are used.
    pub fn replay(
        profile: &DeviceProfile,
        examples_per_algorithm: usize,
        count: Vec<u8>,
        directory: Vec<u8>,
        programs: BTreeMap<u32, Vec<u8>>,
    ) -> Result<Self> {
        ensure!(
            examples_per_algorithm <= MAX_EXAMPLES,
            "too many H90 library examples"
        );
        let rows = directory_rows(profile, count_rows(&count)?, &directory)?;
        let picked = choose(&rows, examples_per_algorithm);
        ensure!(
            programs.keys().eq(picked.iter()),
            "unexpected H90 library file set"
        );
        let mut remaining = MAX_BYTES;
        for (&ordinal, bytes) in &programs {
            remaining = remaining
                .checked_sub(bytes.len())
                .context("H90 library exceeds export limit")?;
            rows[&ordinal]
                .check(profile, bytes)
                .with_context(|| format!("H90 library record {ordinal}"))?;
        }
        Ok(Self {
            count,
            directory,
            programs,
            profile: profile.clone(),
            examples: examples_per_algorithm,
            rows,
        })
    }

    pub fn profile(&self) -> &DeviceProfile {
        &self.profile
    }

    pub fn program_effects(&self, ordinal: u32) -> Result<[&str; 2]> {
        let row = self
            .rows
            .get(&ordinal)
            .context("unknown H90 library record")?;
        let bytes = self
            .programs
            .get(&ordinal)
            .context("missing H90 library example")?;
        row.check(&self.profile, bytes)?;
        Ok([&row.names[0], &row.names[1]])
    }

    pub fn summary(&self) -> Value {
        let mut coverage = BTreeMap::new();
        for name in self.profile.algorithm_names() {
            if name != BOOK.thru.name {
                coverage.insert(name, [0usize; 2]);
            }
        }
        for (ordinal, row) in &self.rows {
            for name in row.effects() {
                if let Some(counts) = coverage.get_mut(name) {
                    counts[0] += 1;
                    counts[1] += usize::from(self.programs.contains_key(ordinal));
                }
            }
        }
        let mut missing = vec![];
        let mut covered = 0;
        let mut examples = BTreeMap::new();
        for (name, [available, captured]) in coverage {
            if available == 0 {
                missing.push(name);
            }
            if captured > 0 {
                covered += 1;
            }
            examples.insert(name, json!({"available":available,"captured":captured}));
        }
        json!({"format":"rigzen.h90-library","version":1,
            "algorithms":self.profile.algorithm_count(),"directory_programs":self.rows.len(),
            "examples_per_algorithm":self.examples,"programs":self.programs.len(),
            "algorithms_available":examples.len()-missing.len(),"algorithms_covered":covered,
            "missing_algorithms":missing,"examples":examples,
            "defaults_verified":false,"save_verified":false,"device_write_allowed":false})
    }
}

/// Query only program counts, the full directory, and selected saved
/// programs by ID. No recall, playlist change, save or automatic retry.
pub fn read_library(
    profile: &DeviceProfile,
    examples_per_algorithm: usize,
    mut exchange: impl FnMut(&[u8]) -> Result<Vec<u8>>,
) -> Result<Library> {
    ensure!(
        examples_per_algorithm <= MAX_EXAMPLES,
        "too many H90 library examples"
    );
    let count = exchange(&count_request())?;
    let n = count_rows(&count)?;
    let request = directory_request(n);
    let directory = exchange(&request)?;
    let rows = directory_rows(profile, n, &directory)?;
    let mut programs = BTreeMap::new();
    let mut remaining = MAX_BYTES;
    for ordinal in choose(&rows, examples_per_algorithm) {
        let row = &rows[&ordinal];
        let raw = (|| -> Result<_> {
            let reply = exchange(&wire::saved_query(&row.id))?;
            let raw = native_file(&reply)?;
            row.check(profile, &raw)?;
            Ok(raw)
        })()
        .with_context(|| format!("H90 library record {ordinal}"))?;
        remaining = remaining
            .checked_sub(raw.len())
            .context("H90 library exceeds export limit")?;
        programs.insert(ordinal, raw);
    }
    ensure!(
        count == exchange(&count_request())? && directory == exchange(&request)?,
        "H90 program library changed during read"
    );
    Ok(Library {
        count,
        directory,
        programs,
        profile: profile.clone(),
        examples: examples_per_algorithm,
        rows,
    })
}
