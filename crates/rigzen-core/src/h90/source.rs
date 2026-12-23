//! A standalone saved program expressed as data, with controller targets
//! addressed by table and side. Never retain UUIDs or encoded payloads.
use super::{Buffer, Program, assignments::performance, builder, parse};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) mod author;
mod capabilities;
mod example;
pub(crate) use example::room as example_room;
mod performance;
#[cfg(test)]
pub(crate) mod tests;
pub mod tone;
pub(crate) mod variation;

type Settings = BTreeMap<String, Scalar>;
pub(super) type Properties = BTreeMap<u32, Property>;
pub(super) type Targets = BTreeMap<u32, Target>;

#[derive(Serialize, Deserialize, PartialEq, Clone)]
#[serde(deny_unknown_fields)]
pub(crate) struct Definition {
    pub name: String,
    pub(super) routing: String,
    pub(super) program: Properties,
    pub(super) targets: [Targets; 2],
    pub(super) a: Side,
    pub(super) b: Side,
}

#[derive(Serialize, Deserialize, PartialEq, Clone)]
pub(super) struct Property {
    name: String,
    #[serde(flatten)]
    pub scalar: PropertyValue,
}
#[derive(Serialize, Deserialize, PartialEq, Clone, Copy)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub(super) enum PropertyValue {
    Float(f32),
    Integer(u32),
}

#[derive(Serialize, Deserialize, PartialEq, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct Target {
    pub bank: u8,
    pub side_index: u8,
    pub object: String,
}

#[derive(Serialize, Deserialize, PartialEq, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct Side {
    pub label: String,
    pub properties: Properties,
    pub algorithm: Option<Algorithm>,
}

#[derive(Serialize, Deserialize, PartialEq, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct Algorithm {
    pub code: u32,
    name: String,
    version: String,
    product: String,
    preset_name: String,
    controls: Settings,
    auxiliary: Settings,
    pub assignments: Vec<Mapping>,
}

// Preserve integer zero, false and normalized floats as distinct scalars.
#[derive(Serialize, Deserialize, PartialEq, Clone)]
#[serde(untagged)]
enum Scalar {
    Boolean(bool),
    Integer(i32),
    // Algorithm JSON can carry more precision than the binary endpoints.
    Float(f64),
    Text(String),
}
impl Scalar {
    fn normalized(&self) -> Result<f32> {
        let value = match self {
            Self::Integer(i) => f64::from(*i),
            Self::Float(f) => *f,
            _ => bail!("expected H90 endpoint"),
        };
        ensure!((0.0..=1.0).contains(&value), "invalid H90 endpoint");
        Ok(value as f32)
    }
}

#[derive(Serialize, Deserialize, PartialEq, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct Mapping {
    pub knob: u8,
    control: String,
    kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    hot_switch: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_code: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cc: Option<u8>,
    start: Scalar,
    end: Scalar,
}

impl Mapping {
    pub fn record(&self) -> Result<([u8; 16], f32, f32, f32)> {
        let (signature, high) = match self.kind.as_str() {
            "hot_switch" => {
                ensure!(
                    self.hot_switch == Some(2) && self.start.normalized()? == 0.,
                    "unsupported HotSwitch"
                );
                ([0, 0, 3, 0, 3, 0, 0, 0, 255, 255, 255, 255, 0, 5, 0, 0], 1.)
            }
            "expression" => {
                let code = self.source_code.context("missing expression source")?;
                ensure!(code <= 1, "unsupported expression source");
                (
                    [0, 0, 3, 0, code, 0, 0, 0, 255, 255, 255, 255, 0, 2, 0, 0],
                    1.,
                )
            }
            "midi_cc" => {
                let cc = self.cc.context("missing CC")?;
                ensure!(cc < 128, "invalid CC");
                (
                    [0, 0, cc, 176, cc, 0, 0, 0, 0, 0, 255, 240, 1, 2, 0, 0],
                    127.,
                )
            }
            _ => bail!("unsupported H90 assignment"),
        };
        Ok((
            signature,
            high,
            self.start.normalized()?,
            self.end.normalized()?,
        ))
    }
}

// A stored "global" selector survives a round trip. The device-wide
// value behind that selector is outside the saved program.
pub(super) fn kill_dry_sources(
    program: &Properties,
    a: &Properties,
    b: &Properties,
) -> BTreeMap<&'static str, Option<bool>> {
    let field = super::models::BOOK
        .settings
        .iter()
        .find(|s| s.key == "kill_dry");
    let global = field.and_then(|s| s.encode(&json!("global")).ok());
    let inherited = |p: &Properties, is_program| {
        let property = p.get(&field?.index(is_program)?)?;
        Some(property.scalar == global?)
    };
    BTreeMap::from([
        ("program", inherited(program, true)),
        ("a", inherited(a, false)),
        ("b", inherited(b, false)),
    ])
}

impl Definition {
    pub(crate) fn kill_dry_sources(&self) -> BTreeMap<&'static str, Option<bool>> {
        kill_dry_sources(&self.program, &self.a.properties, &self.b.properties)
    }
}

fn text(v: &Value) -> Result<String> {
    Ok(v.as_str()
        .filter(|v| !v.is_empty() && v.len() <= 128 && !v.chars().any(char::is_control))
        .context("missing or unsupported H90 text")?
        .into())
}

fn metadata_id(buf: &Buffer<'_>, table: usize, index: usize) -> Result<String> {
    let s = buf.text(table, index)?;
    ensure!(
        s.len() == 36
            && s.bytes()
                .enumerate()
                .all(|(i, c)| if matches!(i, 8 | 13 | 18 | 23) {
                    c == b'-'
                } else {
                    c.is_ascii_hexdigit()
                }),
        "unrecognized H90 reference shape"
    );
    Ok(s)
}

impl Algorithm {
    // Native assignments and embedded algorithm values must be generated
    // from one set of parameters, including inverted expression ranges.
    pub fn payload(&self) -> Result<Value> {
        let mut values = json!({"algorithm_name":self.name,"version":self.version,
            "preset_name":self.preset_name,"product_id":self.product});
        let map = values.as_object_mut().unwrap();
        let mut add = |k: String, x: &Scalar| -> Result<()> {
            ensure!(map.insert(k, json!(x)).is_none(), "duplicate H90 setting");
            Ok(())
        };
        for (key, value) in self.controls.iter().chain(&self.auxiliary) {
            ensure!(
                key.len() <= 64
                    && !key.is_empty()
                    && key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'),
                "unrecognized H90 control name"
            );
            if let Scalar::Text(name) = value {
                ensure!(
                    super::models::BOOK
                        .code(self.code)
                        .is_some_and(|m| m.control_references.contains(&key.as_str()))
                        && self.controls.contains_key(name),
                    "unsupported textual H90 setting"
                );
            }
            add(key.clone(), value)?;
        }
        for m in &self.assignments {
            ensure!(
                self.controls.contains_key(&m.control),
                "missing H90 assignment target"
            );
            match m.kind.as_str() {
                "hot_switch" => add(format!("{}_hot_switch", m.control), &m.end)?,
                "expression" => {
                    add(format!("{}_start_exp", m.control), &m.start)?;
                    add(format!("{}_end_exp", m.control), &m.end)?;
                }
                "midi_cc" => {}
                _ => bail!("unrecognized H90 assignment"),
            }
        }
        Ok(values)
    }

    fn read(p: &Program, side: char, block: usize, code: u32, perf: &Value) -> Result<Self> {
        let mut alg = p.algorithm_data[&side].clone();
        let mut take = |k: &str| text(&alg.remove(k).context("missing algorithm field")?);
        let name = take("algorithm_name")?;
        let product = take("product_id")?;
        let preset_name = take("preset_name")?;
        let version = take("version")?;
        let model = super::models::BOOK
            .code(code)
            .filter(|m| m.name == name && m.product == product && m.version == version)
            .context("unknown H90 algorithm code")?;
        let mut controls = Settings::new();
        for spec in &model.controls {
            let key = spec.key;
            let raw = alg.remove(key).context("missing H90 effect control")?;
            ensure!(
                raw.as_f64().is_some_and(|v| super::effects::valid(spec, v)),
                "invalid H90 control"
            );
            controls.insert(key.into(), serde_json::from_value(raw)?);
        }
        let buf = Buffer(&p.native);
        let mut assignments = Vec::new();
        for t in buf.tables(block, 4, 64)? {
            let tag = buf.text(t, 0)?;
            let knob = tag
                .strip_prefix("tjknobs-knob")
                .context("unknown knob tag")?
                .parse::<u8>()?;
            let rec = perf["assignments"]
                .as_object()
                .unwrap()
                .values()
                .find(|v| {
                    v["target"].as_str().is_some_and(|k| k.starts_with(side))
                        && v["knob"] == knob
                        && v["status"] == "observed"
                })
                .context("unsupported H90 mapping")?;
            let target = text(&rec["target"])?;
            let control = target
                .split_once('.')
                .context("invalid H90 mapping")?
                .1
                .to_owned();
            let kind = text(&rec["kind"])?;
            let mut endpoint = |i: usize, field: Option<String>| -> Result<Scalar> {
                let value = match field {
                    Some(key) => alg.remove(&key).context("missing algorithm endpoint")?,
                    None => rec["raw_endpoints"][i].clone(),
                };
                Ok(serde_json::from_value(value)?)
            };
            let start = endpoint(
                0,
                (kind == "expression").then(|| format!("{control}_start_exp")),
            )?;
            let end = endpoint(
                1,
                match kind.as_str() {
                    "expression" => Some(format!("{control}_end_exp")),
                    "hot_switch" => Some(format!("{control}_hot_switch")),
                    _ => None,
                },
            )?;
            assignments.push(Mapping {
                knob,
                control,
                kind,
                start,
                end,
                hot_switch: serde_json::from_value(rec["hot_switch"].clone())?,
                source_code: serde_json::from_value(rec["source_code"].clone())?,
                cc: serde_json::from_value(rec["cc"].clone())?,
            });
        }
        let auxiliary = serde_json::from_value(Value::Object(alg))?;
        let result = Self {
            code,
            name,
            version,
            preset_name,
            product,
            controls,
            auxiliary,
            assignments,
        };
        result.payload()?;
        Ok(result)
    }
}

impl Definition {
    pub(super) fn covers_trial_side(&self, proposed: &Self, side: usize) -> bool {
        let observed = [&self.a, &self.b][side];
        let wanted = [&proposed.a, &proposed.b][side];
        match (&observed.algorithm, &wanted.algorithm) {
            (None, None) => true,
            (Some(saved), Some(next)) if saved.code == next.code => {
                next.assignments.iter().all(|a| {
                    saved.assignments.iter().any(|b| {
                        a.knob == b.knob
                            && a.kind == b.kind
                            && a.control == b.control
                            && a.source_code == b.source_code
                            && a.hot_switch == b.hot_switch
                            && a.cc == b.cc
                    })
                })
            }
            _ => false,
        }
    }

    pub fn read(data: &[u8]) -> Result<Self> {
        let program = parse(data)?;
        let perf = performance(&program);
        Self::decode(&program, &perf)
    }

    // Private reference inspection accepts a composition of registered
    // sides. Keep this separate from the saved and working readers, which
    // require the exact layout. Nothing here extends the live registry.
    pub(super) fn reference(data: &[u8], codes: [u32; 2]) -> Result<Self> {
        let program = parse(data)?;
        let book = &super::models::BOOK;
        ensure!(
            book.program_codes(&program) == Some(codes),
            "H90 reference identity mismatch"
        );
        let perf = super::assignments::performance_with(&program, |side| {
            book.code(codes[usize::from(side == 'B')])
        });
        let source = Self::decode(&program, &perf)?;
        source.verify_composition()?;
        Ok(source)
    }

    // Can only inspect a program just built with synthetic references.
    // No bytes, definition, layout or permission leave this check.
    fn verify_composition(&self) -> Result<()> {
        self.validate()?;
        let data = builder::build(self)?;
        let program = parse(&data)?;
        let perf = super::assignments::performance_with(&program, |side| {
            let bank = match side {
                'A' => &self.a,
                'B' => &self.b,
                _ => return None,
            };
            super::models::BOOK.code(bank.algorithm.as_ref()?.code)
        });
        ensure!(
            Self::decode(&program, &perf)? == *self,
            "H90 draft differs after native round trip"
        );
        Ok(())
    }

    fn decode(program: &Program, perf: &Value) -> Result<Self> {
        let data = &program.native;
        let buf = Buffer(data);
        let root = buf.follow(0)?;
        ensure!(
            buf.has_shape(root, &[12, 20, 4, 8, 12, 16])?,
            "unknown H90 program envelope"
        );
        let meta = buf.required(root, 0)?;
        ensure!(
            perf["unresolved"] == json!([]),
            "unresolved H90 source fields: {}",
            perf["unresolved"]
        );
        let rows = |key: &str| perf["general"][key]["rows"].clone();
        let parent = metadata_id(&buf, meta, 0)?;
        let scope = metadata_id(&buf, meta, 10)?;
        let side = |i: usize, letter: char| -> Result<Side> {
            let m = buf.required(meta, 3 + i)?;
            let b = buf.required(root, 2 + i)?;
            metadata_id(&buf, m, 0)?;
            metadata_id(&buf, m, 3)?;
            ensure!(
                metadata_id(&buf, m, 4)? == parent && metadata_id(&buf, m, 6)? == scope,
                "inconsistent H90 parent references"
            );
            let algorithm = if program.algorithm_data.contains_key(&letter) {
                ensure!(
                    buf.has_shape(m, &[18, 28, 4, 8, 12, 16, 20, 0, 24])?,
                    "unsupported H90 algorithm metadata"
                );
                Some(Algorithm::read(program, letter, b, buf.uint(m, 2)?, perf)?)
            } else {
                ensure!(
                    letter == 'B'
                        && buf.has_shape(m, &[18, 24, 4, 8, 0, 12, 16, 0, 20])?
                        && buf.has_shape(b, &[8, 8, 0, 4])?,
                    "unsupported empty effect metadata"
                );
                None
            };
            Ok(Side {
                label: program.preset_labels[&letter].clone(),
                algorithm,
                properties: serde_json::from_value(rows(&letter.to_string()))?,
            })
        };
        let result = Self {
            name: program.name.clone(),
            routing: text(&perf["routing"]["value"])?,
            program: serde_json::from_value(rows("program"))?,
            a: side(0, 'A')?,
            b: side(1, 'B')?,
            targets: [
                serde_json::from_value(rows("targets_1"))?,
                serde_json::from_value(rows("targets_2"))?,
            ],
        };
        result.validate()?;
        Ok(result)
    }

    fn validate(&self) -> Result<()> {
        for label in [&self.name, &self.a.label, &self.b.label] {
            ensure!(
                !label.trim().is_empty()
                    && label.len() <= 128
                    && !label.chars().any(char::is_control),
                "invalid H90 label"
            );
        }
        ensure!(
            self.program.len() == 25 && self.targets.iter().all(|v| v.len() == 6),
            "incomplete H90 program tables"
        );
        for s in [&self.a, &self.b] {
            ensure!(s.properties.len() == 7, "incomplete H90 side properties");
            if let Some(alg) = &s.algorithm {
                let spec = super::models::BOOK
                    .code(alg.code)
                    .context("unknown H90 effect code")?;
                ensure!(
                    (1..=spec.mappings.len()).contains(&alg.assignments.len())
                        && alg.controls.len() == spec.controls.len()
                        && alg.auxiliary.len() <= 64,
                    "invalid H90 control counts"
                );
            }
        }
        Ok(())
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        self.validate()?;
        let data = builder::build(self)?;
        let again = Self::read(&data)?;
        ensure!(self == &again, "H90 source and generated program disagree");
        Ok(data)
    }

    // Callers validate requested changes against the control domain.
    // Quantize edited algorithm controls like the native file editor.
    pub(crate) fn set_controls(&mut self, changes: &BTreeMap<&str, f64>) -> Result<()> {
        for (&address, &value) in changes {
            let (owner, key) = address.split_once('.').context("invalid H90 address")?;
            let side = match owner {
                "A" => &mut self.a,
                "B" => &mut self.b,
                _ => bail!("invalid H90 side"),
            };
            let field = side
                .algorithm
                .as_mut()
                .and_then(|a| a.controls.get_mut(key))
                .context("unknown H90 source control")?;
            *field = match field {
                Scalar::Integer(_) if value.fract() == 0. => Scalar::Integer(value as i32),
                Scalar::Integer(_) | Scalar::Float(_) => Scalar::Float(f64::from(value as f32)),
                _ => bail!("expected a numeric H90 control"),
            };
        }
        Ok(())
    }

    pub fn dependencies(&self) -> Value {
        let algorithms = [&self.a, &self.b]
            .into_iter()
            .filter_map(|s| s.algorithm.as_ref())
            .map(|a| (&a.product, &a.version))
            .collect::<BTreeSet<_>>();
        json!({"algorithm_versions":algorithms})
    }
}
