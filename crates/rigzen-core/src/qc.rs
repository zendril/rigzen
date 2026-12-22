//! Offline QC snapshots from decoded JSON envelopes or raw BinaryPreset messages.
mod assets;
pub mod catalog;
pub use assets::AssetLibrary;
use source::install::tone::catalog_mic;
pub use source::repository::Catalog;
mod coverage;
pub(crate) mod edit;
mod evidence;
pub mod meter;
pub(crate) mod models;
mod observations;
mod patch;
mod performance;
mod preset;
pub(crate) mod profile;
pub(crate) mod source;
pub mod sweep;
pub use preset::MidiMessage;
pub mod wire;

use anyhow::{Context, Result, ensure};
use preset::{Block, Flag, Preset, Split};
use prost::Message;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const SCENES: [char; 8] = ['A', 'B', 'C', 'D', 'E', 'F', 'G', 'H'];

#[derive(Deserialize)]
struct Export {
    active_scene: Option<usize>,
    firmware: String,
    preset: Preset,
}

#[derive(Serialize)]
pub struct Parameter {
    #[serde(flatten)]
    pub range: catalog::Range,
    pub display: Vec<Option<f64>>,
}

#[derive(Serialize)]
pub struct Snapshot {
    catalog_revision: u8,
    #[serde(skip)]
    pub(crate) native: Option<Vec<u8>>,
    pub name: String,
    pub firmware: Option<String>,
    pub active_scene: Option<char>,
    pub default_scene: char,
    pub scenes: BTreeMap<char, String>,
    routes: Vec<Route>,
    pub models: BTreeMap<String, u32>,
    pub model_names: BTreeMap<String, &'static str>,
    pub parameters: BTreeMap<String, Parameter>,
    pub midi: BTreeMap<String, Vec<MidiMessage>>,
    pub static_controls: BTreeMap<String, Vec<Value>>,
    pub scene_controls: BTreeMap<String, [Value; 8]>,
    // Derived only while decoding. Keep the archived report projection
    // unchanged so existing manifests and reviews remain verifiable.
    #[serde(skip)]
    bypass_modes: BTreeMap<String, bool>,
    #[serde(skip)]
    performance: performance::Performance,
}

// Only the inspection includes supplemental evidence. The capture report
// has its own versioned projection and must remain reproducible.
pub(crate) fn inspect<S: serde::Serializer>(
    snapshot: &Option<Snapshot>,
    s: S,
) -> std::result::Result<S::Ok, S::Error> {
    #[derive(Serialize)]
    struct Inspection<'a> {
        #[serde(flatten)]
        snapshot: &'a Snapshot,
        performance: &'a performance::Performance,
        bypass_modes: &'a BTreeMap<String, bool>,
    }
    snapshot
        .as_ref()
        .map(|snapshot| Inspection {
            snapshot,
            performance: &snapshot.performance,
            bypass_modes: &snapshot.bypass_modes,
        })
        .serialize(s)
}

#[derive(Serialize)]
struct Route {
    row: usize,
    input_port: u32,
    output_port: u32,
    split_control_points: Vec<Split>,
}

#[derive(Serialize)]
pub struct Comparison<'a> {
    pub preset: &'a str,
    pub from: char,
    pub to: char,
    pub controls_checked: usize,
    pub changes: Vec<Change<'a>>,
    pub coverage: ComparisonCoverage<'a>,
}

#[derive(Serialize)]
pub struct ComparisonCoverage<'a> {
    pub schema_1_omissions: Vec<&'a str>,
    pub unresolved: Vec<&'a str>,
}

#[derive(Serialize)]
pub struct Change<'a> {
    pub address: &'a str,
    pub kind: &'static str,
    pub recipe_covered: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before_state: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after_state: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before_label: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after_label: Option<&'a str>,
    pub before: &'a Value,
    pub after: &'a Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before_display: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after_display: Option<f64>,
}

fn scene(index: usize) -> Result<char> {
    SCENES
        .get(index)
        .copied()
        .context("QC scene index outside 0–7")
}

fn index(letter: &str) -> Result<usize> {
    let bytes = letter.as_bytes();
    ensure!(
        bytes.len() == 1 && (b'A'..=b'H').contains(&bytes[0].to_ascii_uppercase()),
        "expected one scene letter A–H"
    );
    Ok(usize::from(bytes[0].to_ascii_uppercase() - b'A'))
}

impl Snapshot {
    /// A report without a revision must match the entire original projection.
    /// Never accept an arbitrary subset of the catalog or trust saved ranges.
    pub(crate) fn original_report(&self, mut current: Value) -> Value {
        let map = current.as_object_mut().expect("serialized snapshot");
        map.remove("catalog_revision");
        map.get_mut("model_names")
            .unwrap()
            .as_object_mut()
            .unwrap()
            .retain(|key, _| catalog::original_model_name(self.models[key]).is_some());
        map.get_mut("parameters")
            .unwrap()
            .as_object_mut()
            .unwrap()
            .retain(|key, _| {
                let (block, index) = key
                    .rsplit_once(".param[")
                    .expect("generated parameter address");
                let index = index
                    .trim_end_matches(']')
                    .parse()
                    .expect("generated parameter index");
                catalog::original_range(self.models[block], index).is_some()
            });
        current
    }

    pub(crate) fn compare(&self, from: &str, to: &str) -> Result<Comparison<'_>> {
        let (a, b) = (index(from)?, index(to)?);
        let changes = self
            .scene_controls
            .iter()
            .filter(|(_, values)| values[a] != values[b])
            .map(|(address, values)| {
                let param = self.parameters.get(address);
                let info = self.describe(address, values, true);
                Change {
                    address,
                    kind: info.kind,
                    recipe_covered: info.recipe_covered,
                    before_state: info.state(&values[a]),
                    after_state: info.state(&values[b]),
                    before_label: info.label(&values[a]),
                    after_label: info.label(&values[b]),
                    before: &values[a],
                    after: &values[b],
                    name: info.name,
                    unit: param.map(|p| p.range.unit),
                    before_display: param.and_then(|p| p.display[a]),
                    after_display: param.and_then(|p| p.display[b]),
                }
            })
            .collect::<Vec<_>>();
        let coverage = ComparisonCoverage {
            schema_1_omissions: changes
                .iter()
                .filter(|c| !c.recipe_covered)
                .map(|c| c.address)
                .collect(),
            unresolved: changes
                .iter()
                .filter(|c| c.kind == "unresolved")
                .map(|c| c.address)
                .collect(),
        };
        Ok(Comparison {
            coverage,
            preset: &self.name,
            from: SCENES[a],
            to: SCENES[b],
            controls_checked: self.scene_controls.len(),
            changes,
        })
    }

    fn add_block(&mut self, address: String, block: Block) -> Result<()> {
        if block.hash == 0 {
            return Ok(());
        }
        if let Some(name) = catalog::model_name(block.hash) {
            self.model_names.insert(address.clone(), name);
        }
        self.performance.block(&address, &block)?;
        for (i, param) in block.params.into_iter().enumerate() {
            let key = format!("{address}.param[{i}]");
            self.performance.parameter(&key, &param)?;
            ensure!(param.param_values.len() <= 8, "too many values for {key}");
            let raw: Vec<Value> = param
                .param_values
                .into_iter()
                .map(|v| v.into_raw())
                .collect::<Result<_>>()
                .with_context(|| format!("invalid {key}"))?;
            if let Some(range) = catalog::range(block.hash, i) {
                let display = raw
                    .iter()
                    .map(|v| {
                        v.get("float_value")?
                            .as_f64()
                            .and_then(|f| range.display(f))
                    })
                    .collect();
                self.parameters
                    .insert(key.clone(), Parameter { range, display });
            }
            if param.scene_mode {
                self.scene_controls.insert(
                    key.clone(),
                    raw.try_into()
                        .ok()
                        .with_context(|| format!("expected eight scene values for {key}"))?,
                );
            } else {
                self.static_controls.insert(key, raw);
            }
        }
        self.models.insert(address, block.hash);
        Ok(())
    }

    fn add_bypass(&mut self, address: String, flags: [Flag; 8]) {
        self.scene_controls.insert(
            format!("{address}.bypass"),
            flags.map(|f| Value::Bool(f.bypass)),
        );
    }
}

/// Detect an exported JSON object or a raw, unframed BinaryPreset.
pub fn parse(bytes: &[u8]) -> Result<Snapshot> {
    crate::check_size(bytes)?;
    if bytes.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
        return parse_binary(bytes);
    }
    let Export {
        active_scene,
        firmware,
        preset,
    } = serde_json::from_slice(bytes)?;
    snapshot(preset, Some(firmware), active_scene)
}

pub fn parse_binary(bytes: &[u8]) -> Result<Snapshot> {
    let mut parsed = snapshot(decode_binary(bytes)?, None, None)?;
    parsed.native = Some(bytes.to_vec());
    Ok(parsed)
}

// Selection readback needs the wire identity before interpreting controls.
// A bad control value must still prevent a route or an audio measurement.
fn decode_binary(bytes: &[u8]) -> Result<Preset> {
    crate::check_size(bytes)?;
    // Limit expansion of repeated protobuf fields, e.g. many empty chain messages.
    ensure!(
        bytes.len() <= 256 * 1024,
        "binary QC snapshot exceeds 256 KiB"
    );
    Preset::decode(bytes).context("invalid QC BinaryPreset")
}

fn snapshot(p: Preset, firmware: Option<String>, active_scene: Option<usize>) -> Result<Snapshot> {
    ensure!(
        p.chains.len() == 4 && p.bypass.len() == 4,
        "expected four QC rows and matching bypass rows"
    );
    ensure!(p.scene_labels.len() == 8, "expected eight scene labels");
    ensure!(!p.name.is_empty(), "missing QC preset name");
    let mut out = Snapshot {
        catalog_revision: 2,
        performance: performance::Performance::from_preset(&p)?,
        native: None,
        name: p.name,
        firmware,
        active_scene: active_scene.map(scene).transpose()?,
        default_scene: scene(p.default_scene.context("missing QC default scene")? as usize)?,
        scenes: SCENES.into_iter().zip(p.scene_labels).collect(),
        routes: vec![],
        models: BTreeMap::new(),
        model_names: BTreeMap::new(),
        static_controls: BTreeMap::new(),
        parameters: BTreeMap::new(),
        midi: BTreeMap::from([
            ("midi_messages".into(), p.midi_messages),
            ("midi_messages_general".into(), p.midi_messages_general),
            (
                "midi_messages_general_v2".into(),
                p.midi_messages_general_v2,
            ),
        ]),
        scene_controls: BTreeMap::new(),
        bypass_modes: BTreeMap::new(),
    };
    for (r, (chain, bypass)) in p.chains.into_iter().zip(p.bypass).enumerate() {
        let row = r + 1;
        ensure!(
            chain.models.len() == 8 && bypass.columns.len() == 8,
            "incomplete grid row {row}"
        );
        out.routes.push(Route {
            row,
            input_port: chain.in_portid,
            output_port: chain.out_portid,
            split_control_points: chain.split_control_points,
        });
        for (c, (block, flags)) in chain.models.into_iter().zip(bypass.columns).enumerate() {
            if block.hash != 0 {
                let addr = format!("R{row}C{}", c + 1);
                if let Some(mode) = flags.scene_mode {
                    out.bypass_modes.insert(format!("{addr}.bypass"), mode);
                }
                out.add_bypass(
                    addr.clone(),
                    flags
                        .scenes
                        .try_into()
                        .ok()
                        .with_context(|| format!("missing bypass data for {addr}"))?,
                );
                out.add_block(addr, block)?;
            }
        }
        for (field, blocks) in [
            ("input_control", chain.input_control),
            ("splitter", chain.splitter),
            ("combined_splitter", chain.combined_splitter),
            ("mixer", chain.mixer),
            ("output_control", chain.output_control),
        ] {
            for (i, block) in blocks.into_iter().enumerate() {
                out.add_block(format!("R{row}.{field}[{i}]"), block)?;
            }
        }
        for (field, flags) in [("split", chain.split_bypass), ("mix", chain.mix_bypass)] {
            if !flags.is_empty() {
                let values = flags
                    .try_into()
                    .ok()
                    .with_context(|| format!("incomplete {field} bypass on row {row}"))?;
                out.add_bypass(format!("R{row}.{field}"), values);
            }
        }
    }
    Ok(out)
}

pub(crate) fn demo() -> Snapshot {
    let mut rows = vec![json!({"in_portid":0,"out_portid":0,"models":vec![json!({});8]}); 4];
    rows[0]["in_portid"] = json!(1);
    rows[0]["out_portid"] = json!(19);
    rows[0]["models"][0] = json!({"hash":16005,"params":[{"scene_mode":true,
        "param_values":([0.50,0.56,0.50,0.50,0.50,0.50,0.50,0.50].map(|v|json!({"float_value":v})))}]});
    let mut bypass = vec![json!({"colBypass":vec![json!({});8]}); 4];
    bypass[0]["colBypass"][0] = json!({"sceneBypass":vec![json!({});8]});
    let example = json!({"active_scene":0,"firmware":"synthetic","preset":{
        "name":"Soundcheck","default_scene":0,"scene_labels":["Rhythm","Lead","C","D","E","F","G","H"],
        "chains":rows,"bypass":bypass}});
    parse(example.to_string().as_bytes()).expect("built-in demo is valid")
}
