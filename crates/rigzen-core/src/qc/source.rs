//! Typed, independent QC sources. Only this offline path encodes the
//! identity-free projection. It is not a device import or a backup.
use super::{
    SCENES, catalog, edit,
    observations::{Observation, choice, read_only},
    parse_binary,
    preset::{self, BypassInfo, Expression, Flag, MidiMessage, Split, Stomp},
};
use anyhow::{Context, Result, bail, ensure};
use prost::Message;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) mod arrange;
pub(crate) mod author;
mod example;
pub(crate) use example::example_preset;
pub(crate) mod install;
mod layout;
mod requirements;
pub(crate) use super::assets::Kind as AssetKind;
pub(crate) use requirements::asset_loader;
pub(crate) mod repository;
mod states;
mod stomps;
#[cfg(test)]
pub(crate) mod tests;
pub(crate) mod variation;

fn grid_address(owner: &str) -> Result<(usize, usize)> {
    let [b'R', r @ b'1'..=b'4', b'C', c @ b'1'..=b'8'] = *owner.as_bytes() else {
        bail!("expected a QC grid address such as R1C2");
    };
    Ok((usize::from(r - b'1'), usize::from(c - b'1')))
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Definition {
    pub name: String,
    pub default_scene: char,
    pub scenes: BTreeMap<char, Scene>,
    volume: f32,
    pan: f32,
    tempo: Option<u32>,
    scene_tempo: Vec<u32>,
    rows: [Row; 4],
    pub midi: Midi,
    stomps: Stomps,
    tempo_program: Model,
    layout_codes: [u32; 2],
    recompile_codes: [u32; 2],
    side_chain_follow_exists: bool,
    migration_flag: bool,
    pub firmware: Firmware,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Firmware {
    created: String,
    modified: String,
    oldest_compatible: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Scene {
    label: String,
    color: u32,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Midi {
    pub on_load: BTreeMap<usize, MidiMessage>,
    pub general: BTreeMap<usize, MidiMessage>,
    pub general_v2: BTreeMap<usize, MidiMessage>,
}

impl Midi {
    /// A populated record with program number zero is still a message.
    pub(crate) fn is_empty(&self) -> bool {
        self.on_load.is_empty() && self.general.is_empty() && self.general_v2.is_empty()
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stomps {
    assignments: Vec<Stomp>,
    labels: BTreeMap<u32, String>,
    single_labels: BTreeMap<u32, String>,
    momentary: BTreeMap<u32, bool>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    input_port: u32,
    output_port: u32,
    cells: [Option<Cell>; 8],
    split_points: Vec<Split>,
    input: Model,
    output: Model,
    splitter: Option<Model>,
    combined_splitter: Option<Model>,
    mixer: Option<Model>,
    split_bypass: Vec<bool>,
    mix_bypass: Vec<bool>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cell {
    bypass: States<bool>,
    model: Model,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Model {
    id: u32,
    name: Option<String>,
    parameters: Vec<Control>,
    bypass_expression: Vec<Expression>,
    expression_bypass_info: Vec<BypassInfo>,
    notify: Option<bool>,
    sidechain_sink: Option<bool>,
    sidechain_source: Option<bool>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Control {
    index: usize,
    name: Option<String>,
    unit: String,
    values: States<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expression: Option<Expression>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum States<T> {
    Shared(T),
    Scenes(BTreeMap<char, T>),
}

impl<T: PartialEq + Clone> States<T> {
    fn from_values(scene: bool, values: Vec<T>) -> Result<Self> {
        ensure!(values.len() == 8, "expected eight native values");
        if scene {
            Ok(Self::Scenes(SCENES.into_iter().zip(values).collect()))
        } else {
            ensure!(
                values.windows(2).all(|p| p[0] == p[1]),
                "nonuniform shared table"
            );
            Ok(Self::Shared(values.into_iter().next().unwrap()))
        }
    }
    fn expand(&self) -> Result<(bool, Vec<T>)> {
        match self {
            Self::Shared(v) => Ok((false, vec![v.clone(); 8])),
            Self::Scenes(map) => {
                ensure!(
                    map.keys().copied().eq(SCENES),
                    "expected scenes A through H"
                );
                Ok((true, map.values().cloned().collect()))
            }
        }
    }
}

fn single<T>(v: Vec<T>) -> Result<T> {
    ensure!(v.len() == 1, "expected exactly one record");
    Ok(v.into_iter().next().unwrap())
}

fn control_info(model: u32, i: usize) -> (Option<String>, &'static str) {
    if let Some(r) = catalog::range(model, i) {
        return (Some(r.name.into()), r.unit);
    }
    use Observation::*;
    match read_only(model, i) {
        Some(Switch(n)) => (Some(n.into()), "switch"),
        Some(Selector(n, _)) => (Some(n.into()), "selector"),
        Some(Mic) => (Some("IR SELECTOR".into()), "mic_selector"),
        Some(Raw(n, _)) => (Some(n.into()), "native"),
        None => (None, "native"),
    }
}

fn parameter_out(id: u32, index: usize, value: preset::ParamValue) -> Result<Value> {
    let raw = value.into_raw()?;
    let float = || {
        raw.get("float_value")
            .and_then(Value::as_f64)
            .context("expected native QC float")
    };
    if let Some(range) = catalog::range(id, index) {
        let f = float()?;
        let d = range.display(f).context("invalid normalized control")?;
        ensure!(
            range.normalize(d).map(|x| x as f32) == Some(f as f32),
            "lossy display conversion"
        );
        return Ok(json!(d));
    }
    use Observation::*;
    Ok(match read_only(id, index) {
        Some(Switch(_)) => match float()? {
            0. => Value::Bool(false),
            1. => Value::Bool(true),
            _ => bail!("unverified switch state"),
        },
        Some(Selector(_, labels)) => {
            json!(choice(&raw, labels).context("unverified selector step")?)
        }
        Some(Mic) => json!(super::patch::mic(&raw).context("invalid mic selector")?),
        _ => {
            ensure!(
                raw.get("string_value").is_none_or(|s| s == ""),
                "opaque QC text needs an explicit asset definition"
            );
            raw
        }
    })
}

fn parameter_in(id: u32, index: usize, v: &Value) -> Result<preset::ParamValue> {
    use Observation::*;
    let raw = if let Some(range) = catalog::range(id, index) {
        let value = v.as_f64().context("expected display value")?;
        json!({"float_value":range.normalize(value).context("control outside its display range")? as f32})
    } else {
        match read_only(id, index) {
            Some(Switch(_)) => {
                json!({"float_value":if v.as_bool().context("expected switch state")? {1.0}else{0.0}})
            }
            Some(Selector(_, labels)) => {
                let step = labels
                    .iter()
                    .position(|s| v == *s)
                    .context("invalid selector label")?;
                json!({"float_value":step as f32/(labels.len()-1) as f32})
            }
            Some(Mic) => {
                let raw = json!({"string_value":v});
                super::patch::mic(&raw).context("invalid mic selector")?;
                raw
            }
            _ => {
                ensure!(
                    v.is_object() && v.get("string_value").is_none_or(|s| s == ""),
                    "expected typed native QC value"
                );
                v.clone()
            }
        }
    };
    Ok(serde_json::from_value(raw)?)
}

fn plain_expression() -> Expression {
    Expression {
        expression: Some(0),
        expression_min: Some(0.),
        expression_max: Some(1.),
    }
}

impl Model {
    fn read(b: preset::Block) -> Result<Self> {
        let id = b.hash;
        ensure!(id != 0, "empty QC model");
        let mut parameters = vec![];
        for (i, p) in b.params.into_iter().enumerate() {
            ensure!(
                p.is_led.is_none()
                    && p.dynamic_steps.is_empty()
                    && p.dynamic_icons.is_empty()
                    && p.dynamic_metadata.is_empty(),
                "unsupported dynamic QC metadata"
            );
            let (name, unit) = control_info(id, i);
            let raw = p
                .param_values
                .into_iter()
                .map(|v| parameter_out(id, i, v))
                .collect::<Result<Vec<_>>>()
                .with_context(|| format!("model {id} parameter {i}"))?;
            let values = States::from_values(p.scene_mode, raw)?;
            let e = Expression {
                expression: p.expression,
                expression_min: p.expression_min,
                expression_max: p.expression_max,
            };
            parameters.push(Control {
                index: i,
                name,
                unit: unit.into(),
                values,
                expression: (e != plain_expression()).then_some(e),
            });
        }
        Ok(Self {
            id,
            name: catalog::model_name(id).map(str::to_owned),
            parameters,
            bypass_expression: b.bypass_expression,
            expression_bypass_info: b.expression_bypass_info,
            notify: b.notify_flag,
            sidechain_sink: b.sidechain_sink_flag,
            sidechain_source: b.sidechain_source_flag,
        })
    }

    fn encode(&self) -> Result<preset::Block> {
        let id = self.id;
        ensure!(
            id != 0 && self.name.as_deref() == catalog::model_name(id),
            "QC model mismatch"
        );
        ensure!(
            (1..=128).contains(&self.parameters.len()),
            "invalid QC parameter count"
        );
        let mut params = vec![];
        for (i, c) in self.parameters.iter().enumerate() {
            let (name, unit) = control_info(id, i);
            ensure!(
                c.index == i && c.name == name && c.unit == unit,
                "model {id} parameter {i} address or scale mismatch"
            );
            let (scene_mode, values) = c.values.expand()?;
            let e = c.expression.clone().unwrap_or_else(plain_expression);
            let param_values = values
                .iter()
                .map(|v| parameter_in(id, i, v))
                .collect::<Result<_>>()
                .with_context(|| format!("model {id} parameter {i}"))?;
            params.push(preset::Param {
                expression: e.expression,
                expression_min: e.expression_min,
                expression_max: e.expression_max,
                scene_mode,
                param_values,
                ..Default::default()
            });
        }
        Ok(preset::Block {
            hash: id,
            params,
            bypass_expression: self.bypass_expression.clone(),
            expression_bypass_info: self.expression_bypass_info.clone(),
            notify_flag: self.notify,
            sidechain_sink_flag: self.sidechain_sink,
            sidechain_source_flag: self.sidechain_source,
        })
    }
}

fn flags(flags: &[bool]) -> Vec<Flag> {
    flags.iter().map(|&bypass| Flag { bypass }).collect()
}
fn bools(flags: Vec<Flag>) -> Vec<bool> {
    flags.into_iter().map(|f| f.bypass).collect()
}

impl Row {
    fn read(chain: preset::Chain, row: preset::BypassRow) -> Result<Self> {
        let mut cells = Vec::new();
        for (b, column) in chain.models.into_iter().zip(row.columns) {
            if b.hash == 0 {
                cells.push(None);
            } else {
                let bypass = States::from_values(
                    column.scene_mode.context("missing bypass assignment")?,
                    bools(column.scenes),
                )?;
                cells.push(Some(Cell {
                    bypass,
                    model: Model::read(b)?,
                }));
            }
        }
        let optional = |v: Vec<preset::Block>| -> Result<Option<Model>> {
            if v.is_empty() {
                Ok(None)
            } else {
                Ok(Some(Model::read(single(v)?)?))
            }
        };
        Ok(Self {
            input_port: chain.in_portid,
            output_port: chain.out_portid,
            cells: cells.try_into().ok().context("expected eight QC columns")?,
            split_points: chain.split_control_points,
            input: Model::read(single(chain.input_control)?)?,
            output: Model::read(single(chain.output_control)?)?,
            splitter: optional(chain.splitter)?,
            combined_splitter: optional(chain.combined_splitter)?,
            mixer: optional(chain.mixer)?,
            split_bypass: bools(chain.split_bypass),
            mix_bypass: bools(chain.mix_bypass),
        })
    }

    fn encode(&self) -> Result<(preset::Chain, preset::BypassRow)> {
        let mut models = vec![];
        let mut columns = vec![];
        for cell in &self.cells {
            if let Some(c) = cell {
                let (scene, values) = c.bypass.expand()?;
                models.push(c.model.encode()?);
                columns.push(preset::Bypass {
                    scene_mode: Some(scene),
                    scenes: flags(&values),
                });
            } else {
                models.push(preset::Block {
                    notify_flag: Some(false),
                    sidechain_sink_flag: Some(false),
                    sidechain_source_flag: Some(false),
                    ..Default::default()
                });
                columns.push(preset::Bypass {
                    scene_mode: None,
                    scenes: flags(&[false; 8]),
                });
            }
        }
        let optional = |v: &Option<Model>| v.iter().map(Model::encode).collect::<Result<Vec<_>>>();
        Ok((
            preset::Chain {
                in_portid: self.input_port,
                out_portid: self.output_port,
                models,
                input_control: vec![self.input.encode()?],
                output_control: vec![self.output.encode()?],
                split_control_points: self.split_points.clone(),
                splitter: optional(&self.splitter)?,
                combined_splitter: optional(&self.combined_splitter)?,
                mixer: optional(&self.mixer)?,
                split_bypass: flags(&self.split_bypass),
                mix_bypass: flags(&self.mix_bypass),
            },
            preset::BypassRow { columns },
        ))
    }
}

// Traverse only indexed, catalog-backed controls. The source protection
// boundary must not depend on a unit string supplied in the JSON file.
impl Definition {
    pub(crate) fn visit_controls(
        &mut self,
        mut visit: impl FnMut(&str, Option<char>, catalog::Range, &mut Value) -> Result<()>,
    ) -> Result<()> {
        let mut model = |owner: String, m: &mut Model| -> Result<()> {
            for (i, c) in m.parameters.iter_mut().enumerate() {
                let Some(range) = catalog::range(m.id, i) else {
                    continue;
                };
                let key = format!("{owner}.param[{i}]");
                match &mut c.values {
                    States::Shared(v) => visit(&key, None, range, v)?,
                    States::Scenes(scenes) => {
                        for (&letter, v) in scenes {
                            visit(&key, Some(letter), range, v)?;
                        }
                    }
                }
            }
            Ok(())
        };
        for (i, row) in self.rows.iter_mut().enumerate() {
            let id = i + 1;
            for (j, cell) in row.cells.iter_mut().enumerate() {
                if let Some(cell) = cell {
                    model(format!("R{id}C{}", j + 1), &mut cell.model)?;
                }
            }
            for (k, m) in [
                ("input_control", Some(&mut row.input)),
                ("output_control", Some(&mut row.output)),
                ("splitter", row.splitter.as_mut()),
                ("combined_splitter", row.combined_splitter.as_mut()),
                ("mixer", row.mixer.as_mut()),
            ] {
                if let Some(m) = m {
                    model(format!("R{id}.{k}[0]"), m)?;
                }
            }
        }
        Ok(())
    }

    pub fn protected(&self) -> Result<Value> {
        let mut snapshot = self.clone();
        snapshot.visit_controls(|_, _, _, v| {
            *v = Value::Null;
            Ok(())
        })?;
        Ok(serde_json::to_value(snapshot)?)
    }

    pub fn check_readback(&self, fresh: &mut Self) -> Result<Vec<Value>> {
        ensure!(
            self.protected()? == fresh.protected()?,
            "protected QC setting changed on rebuild"
        );
        let mut requested = BTreeMap::new();
        self.clone().visit_controls(|key, scene, _, value| {
            requested.insert(
                (key.to_string(), scene),
                value.as_f64().context("expected numeric QC control")?,
            );
            Ok(())
        })?;
        let mut rounding = vec![];
        fresh.visit_controls(|key,scene,range,value|{
            let wanted=requested.remove(&(key.to_string(),scene)).context("unexpected QC control")?;
            let actual=value.as_f64().context("missing QC readback")?;
            let normalized=|x|range.normalize(x).map(|n|n as f32).context("QC value outside range");
            ensure!(normalized(wanted)?==normalized(actual)?,"QC readback mismatch at {key}");
            if wanted!=actual {
                rounding.push(json!({"address":key,"scene":scene,"unit":range.unit,"requested":wanted,"reconstructed":actual}));
            }
            Ok(())
        })?;
        ensure!(requested.is_empty(), "incomplete QC readback");
        Ok(rounding)
    }
}

fn sparse(v: Vec<MidiMessage>, count: usize) -> Result<BTreeMap<usize, MidiMessage>> {
    ensure!(v.len() == count, "incomplete MIDI table");
    Ok(v.into_iter()
        .enumerate()
        .filter(|(_, msg)| *msg != MidiMessage::default())
        .collect())
}

fn full(map: &BTreeMap<usize, MidiMessage>, count: usize) -> Result<Vec<MidiMessage>> {
    let mut table = vec![MidiMessage::default(); count];
    for (&i, msg) in map {
        ensure!(
            i < count && *msg != MidiMessage::default(),
            "invalid sparse MIDI entry"
        );
        table[i] = *msg;
    }
    Ok(table)
}

impl Definition {
    pub fn read(data: &[u8]) -> Result<Self> {
        let snapshot = parse_binary(data)?;
        let p = preset::Preset::decode(data)?;
        ensure!(p.scene_colors.len() == 8, "incomplete scene colors");
        ensure!(
            p.legacy_stomp_mode_stomp_data.is_empty()
                && snapshot.performance.stomps["issues"] == json!([]),
            "unsupported stomp data"
        );
        let scenes = SCENES
            .into_iter()
            .zip(
                p.scene_labels
                    .into_iter()
                    .zip(p.scene_colors)
                    .map(|(label, color)| Scene { label, color }),
            )
            .collect();
        let rows = p
            .chains
            .into_iter()
            .zip(p.bypass)
            .enumerate()
            .map(|(i, (c, r))| Row::read(c, r).with_context(|| format!("QC row {}", i + 1)))
            .collect::<Result<Vec<_>>>()?;
        let definition = Self {
            name: p.name,
            default_scene: snapshot.default_scene,
            scenes,
            volume: p.volume.context("missing preset volume")?,
            pan: p.pan.context("missing preset pan")?,
            tempo: p.tempo,
            scene_tempo: p.scene_tempo,
            rows: rows.try_into().ok().context("expected four rows")?,
            midi: Midi {
                on_load: sparse(p.midi_messages, 12)?,
                general: sparse(p.midi_messages_general, 10)?,
                general_v2: sparse(p.midi_messages_general_v2, 120)?,
            },
            stomps: Stomps {
                assignments: p.stomp_mode_assignments,
                labels: p.stomp_labels,
                single_labels: p.single_stomp_labels,
                momentary: p.stomp_is_momentary,
            },
            tempo_program: Model::read(single(p.tempo_program_data)?)?,
            layout_codes: [single(p.layout_code_1)?, single(p.layout_code_2)?],
            recompile_codes: [single(p.recompile_code_1)?, single(p.recompile_code_2)?],
            side_chain_follow_exists: p
                .side_chain_follow_exists
                .context("missing side-chain state")?,
            migration_flag: p.migration_flag.context("missing migration flag")?,
            firmware: Firmware {
                created: single(p.created_version)?,
                modified: single(p.modified_version)?,
                oldest_compatible: single(p.oldest_compatible_version)?,
            },
        };
        compare_supported(data, &definition.encode()?)?;
        Ok(definition)
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        ensure!(
            self.scenes.keys().copied().eq(SCENES),
            "expected all eight QC scenes"
        );
        let default = SCENES
            .iter()
            .position(|x| *x == self.default_scene)
            .context("invalid QC default scene")?;
        let mut chains = vec![];
        let mut bypass = vec![];
        for row in &self.rows {
            let (chain, mask) = row.encode()?;
            chains.push(chain);
            bypass.push(mask);
        }
        let preset = preset::Preset {
            name: self.name.clone(),
            default_scene: Some(default as u32),
            chains,
            bypass,
            scene_labels: self.scenes.values().map(|s| s.label.clone()).collect(),
            scene_colors: self.scenes.values().map(|s| s.color).collect(),
            volume: Some(self.volume),
            pan: Some(self.pan),
            tempo: self.tempo,
            scene_tempo: self.scene_tempo.clone(),
            midi_messages: full(&self.midi.on_load, 12)?,
            midi_messages_general: full(&self.midi.general, 10)?,
            midi_messages_general_v2: full(&self.midi.general_v2, 120)?,
            stomp_mode_assignments: self.stomps.assignments.clone(),
            stomp_labels: self.stomps.labels.clone(),
            single_stomp_labels: self.stomps.single_labels.clone(),
            stomp_is_momentary: self.stomps.momentary.clone(),
            tempo_program_data: vec![self.tempo_program.encode()?],
            layout_code_1: vec![self.layout_codes[0]],
            layout_code_2: vec![self.layout_codes[1]],
            recompile_code_1: vec![self.recompile_codes[0]],
            recompile_code_2: vec![self.recompile_codes[1]],
            created_version: vec![self.firmware.created.clone()],
            modified_version: vec![self.firmware.modified.clone()],
            oldest_compatible_version: vec![self.firmware.oldest_compatible.clone()],
            side_chain_follow_exists: Some(self.side_chain_follow_exists),
            migration_flag: Some(self.migration_flag),
            legacy_stomp_mode_stomp_data: vec![],
        };
        let bytes = preset.encode_to_vec();
        let q = parse_binary(&bytes)?;
        ensure!(
            q.performance.stomps["issues"] == json!([]),
            "inconsistent QC stomp references"
        );
        Ok(bytes)
    }

    pub fn dependencies(&self) -> Result<Value> {
        let rig = crate::Rig::inspect(Some(&self.encode()?), None)?;
        let q = rig.qc.as_ref().unwrap();
        let models = q.models.values().copied().collect::<BTreeSet<_>>();
        let patch = rig.qc_patch(None)?;
        let assets = patch["dependencies"]["mic_selectors"]
            .as_object()
            .unwrap()
            .values()
            .filter_map(Value::as_array)
            .flatten()
            .filter_map(Value::as_str)
            .collect::<BTreeSet<_>>();
        Ok(
            json!({"firmware":self.firmware,"models":models,"tempo_model":self.tempo_program.id,"mic_selectors":assets}),
        )
    }
}

// Native messages may spell PC zero explicitly or omit a default zero.
// Canonicalize only known scalar fields. Keep the outer table position and
// reject duplicate fields, extensions and integers that do not fit u32.
pub(super) fn midi_record(bytes: &[u8]) -> Result<Vec<u8>> {
    use prost::encoding::{WireType, decode_varint};
    let mut seen = BTreeSet::new();
    for field in edit::fields(bytes, 0..bytes.len())? {
        ensure!(
            (1..=5).contains(&field.tag)
                && field.wire == WireType::Varint
                && seen.insert(field.tag),
            "unknown or ambiguous MIDI field"
        );
        u32::try_from(decode_varint(&mut &bytes[field.body])?).context("MIDI field exceeds u32")?;
    }
    Ok(MidiMessage::decode(bytes)?.encode_to_vec())
}

pub(super) fn personal_metadata(tag: u32) -> bool {
    matches!(tag, 3 | 4 | 8 | 9 | 12 | 25 | 26)
}

// Requiring exact agreement at each non-personal field catches unknown
// protobuf extensions, duplicate fields, lost flags and dropped empty cells.
// Personal metadata never enters the definition, even as a digest.
fn compare_supported(original: &[u8], output: &[u8]) -> Result<()> {
    fn content(data: &[u8]) -> Result<Vec<(u32, prost::encoding::WireType, Vec<u8>)>> {
        let mut fields = vec![];
        for f in edit::fields(data, 0..data.len())? {
            if personal_metadata(f.tag) {
                continue;
            }
            let body = &data[f.body];
            let bytes = if matches!(f.tag, 16 | 17 | 33) {
                midi_record(body)?
            } else if f.tag == 35 {
                // Map entries can omit a zero key or a false value. Keep
                // one entry per switch, even when both fields are omitted.
                let (key, flag) = match body {
                    [8, key, 16, flag] | [16, flag, 8, key] => (*key, *flag),
                    [8, key] => (*key, 0),
                    [16, flag] => (0, *flag),
                    [] => (0, 0),
                    _ => bail!("unrecognized momentary switch entry"),
                };
                ensure!(key < 8 && flag <= 1, "invalid momentary switch");
                vec![key, flag]
            } else {
                body.to_vec()
            };
            fields.push((f.tag, f.wire, bytes));
        }
        fields.sort_by_key(|x| (x.0, if x.0 == 35 { x.2[0] } else { 0 }));
        Ok(fields)
    }
    let before = content(original)?;
    let after = content(output)?;
    ensure!(before.len() == after.len(), "unrepresented QC field count");
    for (i, (a, b)) in before.iter().zip(after.iter()).enumerate() {
        ensure!(
            a == b,
            "unrepresented QC data at field {} (record {i})",
            a.0
        );
    }
    Ok(())
}
