//! Human source projection. Each setting has one owner and an unambiguous
//! name. Do not store a second raw copy of a scene or of an editable value.
use super::*;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Preset {
    name: String,
    default_scene: char,
    scenes: BTreeMap<char, Scene>,
    blocks: BTreeMap<String, Unit>,
    stomps: Stomps,
    midi: Midi,
    rows: [Lane; 4],
    volume: f32,
    pan: f32,
    tempo: Option<u32>,
    scene_tempo: Vec<u32>,
    tempo_program: Unit,
    layout_codes: [u32; 2],
    recompile_codes: [u32; 2],
    side_chain_follow_exists: bool,
    migration_flag: bool,
    firmware: Firmware,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Lane {
    input_port: u32,
    output_port: u32,
    split_points: Vec<Split>,
    split_bypass: Vec<bool>,
    mix_bypass: Vec<bool>,
    input: Unit,
    output: Unit,
    #[serde(skip_serializing_if = "Option::is_none")]
    splitter: Option<Unit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    combined_splitter: Option<Unit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mixer: Option<Unit>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Unit {
    id: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bypass: Option<Value>,
    controls: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    expressions: BTreeMap<String, Expression>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    bypass_expression: Vec<Expression>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    expression_bypass_info: Vec<BypassInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    notify: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sidechain_sink: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sidechain_source: Option<bool>,
}

pub(super) fn setting_key(id: u32, i: usize) -> String {
    let Some(c) = crate::qc::models::control(id, i) else {
        return format!("native [{i}]");
    };
    let duplicate = crate::qc::models::fields(id)
        .is_some_and(|items| items.iter().filter(|p| p.name == c.name).count() > 1);
    let mut key = if duplicate {
        format!("{} [{i}]", c.name)
    } else {
        c.name.into()
    };
    if let Some(r) = c.range().filter(|r| {
        !matches!(
            r.unit,
            "knob" | "pan" | "balance" | "position" | "bipolar" | "ratio"
        )
    }) {
        key.push_str(&format!(" ({})", r.unit));
    }
    key
}
fn show<T: Serialize>(v: States<T>) -> Result<Value> {
    Ok(match v {
        States::Shared(x) => serde_json::to_value(x)?,
        States::Scenes(t) => serde_json::to_value(t)?,
    })
}
fn states<T: serde::de::DeserializeOwned>(v: Value) -> Result<States<T>> {
    if v.as_object().is_some_and(|m| {
        m.keys()
            .any(|s| s.len() == 1 && matches!(s.as_bytes()[0], b'A'..=b'H'))
    }) {
        let all: BTreeMap<char, T> = serde_json::from_value(v)?;
        ensure!(
            all.keys().copied().eq(SCENES),
            "scene controls require A through H"
        );
        Ok(States::Scenes(all))
    } else {
        Ok(States::Shared(serde_json::from_value(v)?))
    }
}
impl Unit {
    fn take(m: Model) -> Result<Self> {
        let mut controls = BTreeMap::new();
        let mut expressions = BTreeMap::new();
        for p in m.parameters {
            let key = setting_key(m.id, p.index);
            if let Some(expression) = p.expression {
                expressions.insert(key.clone(), expression);
            }
            ensure!(
                controls.insert(key, show(p.values)?).is_none(),
                "ambiguous QC control name"
            );
        }
        Ok(Self {
            id: m.id,
            model: m.name,
            bypass: None,
            controls,
            expressions,
            bypass_expression: m.bypass_expression,
            expression_bypass_info: m.expression_bypass_info,
            notify: m.notify,
            sidechain_sink: m.sidechain_sink,
            sidechain_source: m.sidechain_source,
        })
    }
    fn expand(mut self) -> Result<Model> {
        ensure!(self.bypass.is_none(), "unexpected lane bypass field");
        ensure!(
            (1..=128).contains(&self.controls.len()),
            "invalid QC control count"
        );
        let id = self.id;
        let mut parameters = Vec::new();
        for index in 0..self.controls.len() {
            let key = setting_key(id, index);
            let value = self
                .controls
                .remove(&key)
                .with_context(|| format!("missing QC control {key} on model {id}"))?;
            let (name, unit) = control_info(id, index);
            let values = states(value).with_context(|| format!("model {id}, control {key}"))?;
            parameters.push(Control {
                index,
                name,
                unit: unit.into(),
                values,
                expression: self.expressions.remove(&key),
            });
        }
        ensure!(
            self.controls.is_empty() && self.expressions.is_empty(),
            "unknown QC control or expression"
        );
        Ok(Model {
            id,
            name: self.model,
            parameters,
            bypass_expression: self.bypass_expression,
            expression_bypass_info: self.expression_bypass_info,
            notify: self.notify,
            sidechain_sink: self.sidechain_sink,
            sidechain_source: self.sidechain_source,
        })
    }
}

impl Preset {
    pub(crate) fn take(d: Definition) -> Result<Self> {
        let mut blocks = BTreeMap::new();
        let mut rows = Vec::new();
        for (i, row) in d.rows.into_iter().enumerate() {
            for (j, cell) in row.cells.into_iter().enumerate() {
                if let Some(cell) = cell {
                    let mut unit = Unit::take(cell.model)?;
                    unit.bypass = Some(show(cell.bypass)?);
                    blocks.insert(format!("R{}C{}", i + 1, j + 1), unit);
                }
            }
            rows.push(Lane {
                input_port: row.input_port,
                output_port: row.output_port,
                split_points: row.split_points,
                split_bypass: row.split_bypass,
                mix_bypass: row.mix_bypass,
                input: Unit::take(row.input)?,
                output: Unit::take(row.output)?,
                splitter: row.splitter.map(Unit::take).transpose()?,
                combined_splitter: row.combined_splitter.map(Unit::take).transpose()?,
                mixer: row.mixer.map(Unit::take).transpose()?,
            });
        }
        Ok(Self {
            name: d.name,
            default_scene: d.default_scene,
            scenes: d.scenes,
            blocks,
            stomps: d.stomps,
            midi: d.midi,
            rows: rows
                .try_into()
                .map_err(|_| anyhow::anyhow!("expected four QC rows"))?,
            volume: d.volume,
            pan: d.pan,
            tempo: d.tempo,
            scene_tempo: d.scene_tempo,
            tempo_program: Unit::take(d.tempo_program)?,
            layout_codes: d.layout_codes,
            recompile_codes: d.recompile_codes,
            side_chain_follow_exists: d.side_chain_follow_exists,
            migration_flag: d.migration_flag,
            firmware: d.firmware,
        })
    }
    pub(crate) fn expand(mut self) -> Result<Definition> {
        let mut rows = Vec::new();
        for (i, row) in self.rows.into_iter().enumerate() {
            let mut cells = std::array::from_fn(|_| None);
            for (j, cell) in cells.iter_mut().enumerate() {
                let addr = format!("R{}C{}", i + 1, j + 1);
                if let Some(mut block) = self.blocks.remove(&addr) {
                    let bypass = states(block.bypass.take().context("missing grid bypass")?)?;
                    *cell = Some(Cell {
                        bypass,
                        model: block.expand().context(addr)?,
                    });
                }
            }
            rows.push(Row {
                input_port: row.input_port,
                output_port: row.output_port,
                split_points: row.split_points,
                split_bypass: row.split_bypass,
                mix_bypass: row.mix_bypass,
                cells,
                input: row.input.expand()?,
                output: row.output.expand()?,
                splitter: row.splitter.map(Unit::expand).transpose()?,
                combined_splitter: row.combined_splitter.map(Unit::expand).transpose()?,
                mixer: row.mixer.map(Unit::expand).transpose()?,
            });
        }
        ensure!(
            self.blocks.is_empty(),
            "QC addresses must be R1C1 through R4C8"
        );
        ensure!(
            !self.name.trim().is_empty()
                && self.name.len() <= 128
                && !self.name.chars().any(char::is_control),
            "invalid QC name"
        );
        ensure!(
            self.scenes
                .values()
                .all(|s| s.label.len() <= 32 && !s.label.chars().any(char::is_control)),
            "invalid QC scene label"
        );
        Ok(Definition {
            name: self.name,
            default_scene: self.default_scene,
            scenes: self.scenes,
            stomps: self.stomps,
            midi: self.midi,
            rows: rows
                .try_into()
                .map_err(|_| anyhow::anyhow!("expected four QC rows"))?,
            volume: self.volume,
            pan: self.pan,
            tempo: self.tempo,
            scene_tempo: self.scene_tempo,
            tempo_program: self.tempo_program.expand()?,
            layout_codes: self.layout_codes,
            recompile_codes: self.recompile_codes,
            side_chain_follow_exists: self.side_chain_follow_exists,
            migration_flag: self.migration_flag,
            firmware: self.firmware,
        })
    }
}

impl Definition {
    /// Checksum of fields without a supported edit. It contains no
    /// identifiers, original file digest or cached native data.
    pub(crate) fn author_guard(&self, paired: bool) -> Result<Value> {
        let mut d = self.clone();
        d.name.clear();
        for s in d.scenes.values_mut() {
            s.label.clear();
        }
        d.visit_states(|_, _, _, _, value| {
            *value = false;
            Ok(())
        })?;
        if paired {
            d.midi.on_load.clear();
        }
        d.protected()
    }
}
