//! A portable QC sound is an ordered placement and a small set of overrides.
//! The compiler binds it to independently observed insertion defaults. No
//! arbitrary wire operations or destinations can come from a definition.
use super::{action::Action, *};
use crate::digest;
use crate::qc::{
    models::{self, Domain, Role},
    source::{Cell, author::setting_key, grid_address, variation},
};

mod level;
mod mics;
pub use mics::MicMap;
mod reconcile;
mod simulation;
#[cfg(test)]
mod tests;
pub use super::working::tone_session::{Placement, Session, Start, Update};
pub use simulation::Simulation;

pub const EXAMPLE: &str = include_str!("tone/example.yaml");

type Controls = BTreeMap<String, Value>;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Block {
    id: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    controls: Controls,
    #[serde(skip_serializing_if = "Option::is_none")]
    bypass: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    latch: Option<char>,
}

/// Parsed only via `parse`. There are deliberately no commands, native
/// templates, captures, device identities or MIDI routes in this format.
#[derive(Clone, Serialize)]
#[serde(transparent)]
pub struct Tone(Document, #[serde(skip)] MicMap);

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    format: String,
    version: u8,
    name: String,
    blocks: BTreeMap<String, Block>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    lanes: BTreeMap<String, Controls>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    scenes: BTreeMap<char, String>,
}

fn supports(c: &models::Control, scene: bool) -> bool {
    c.build && c.condition.is_none() && (c.range().is_some() || c.switch_edit(scene))
}

// Prefer short musical numbers in previews, but only when re-entering
// that exact decimal generates the identical native f32. Never use an
// epsilon to decide whether to send a change.
fn display(id: u32, index: usize, value: &Value) -> Value {
    let Some(r) = models::control(id, index).and_then(|c| c.range()) else {
        return value.clone();
    };
    let Some(x) = value.as_f64() else {
        return value.clone();
    };
    short_number(r, x)
}

fn short_number(r: crate::qc::catalog::Range, x: f64) -> Value {
    let native = |d| r.normalize(d).map(|v| (v as f32).to_bits());
    if let Some(bits) = native(x) {
        for places in 0..=8 {
            let scale = 10f64.powi(places);
            let mut shorter = (x * scale).round() / scale;
            if shorter == 0.0 {
                shorter = 0.0;
            }
            if native(shorter) == Some(bits) {
                return json!(shorter);
            }
        }
    }
    json!(x)
}

fn lane(key: &str, linked: bool) -> Result<u32> {
    let role = match key {
        "R1.input" => Role::Input,
        "R1.output" if !linked => Role::Output,
        "R3.output" if linked => Role::Output,
        _ => anyhow::bail!("use R1.input and the final row's output (R1.output or R3.output)"),
    };
    Ok(models::lane(role))
}

/// The very same keys, domains and permissions consumed by `Tone::parse`.
/// Catalog defaults are declarations, distinct from measured insertion values.
pub fn discover(query: Option<u32>, catalog: Option<&[u8]>) -> Result<Value> {
    discover_with_mics(query, catalog, &MicMap::default())
}

pub fn discover_with_mics(
    query: Option<u32>,
    catalog: Option<&[u8]>,
    mics: &MicMap,
) -> Result<Value> {
    let target = catalog.map(crate::qc::source::repository::Repository::read);
    let listed = target.as_ref().map(|r| r.discover(query)).transpose()?;
    let mut rows = Vec::new();
    for m in models::all().filter(|m| matches!(m.role, Role::Cell | Role::Input | Role::Output)) {
        let id = m.id;
        if query.is_some_and(|q| id != q) {
            continue;
        }
        let fields = models::fields(id).context("missing QC model controls")?;
        let found = listed.as_ref().and_then(|data| {
            data["models"]
                .as_array()?
                .iter()
                .find(|item| item["id"] == id)
        });
        let mut row = json!({"id":id,"model":m.name,"role":m.role,
            "editable":fields.iter().filter(|p|supports(p,false)).count(),
            "insertion_observed":m.readback.as_ref().is_some_and(|r|r.insert)});
        if target.is_some() {
            row["target_status"] = found
                .map(|v| v["status"].clone())
                .unwrap_or_else(|| json!("missing"));
            row["plugin_dependency"] = found
                .map(|v| v["has_plugin_dependency"].clone())
                .unwrap_or_default();
        }
        if m.role == Role::Cell {
            row["bypass"] =
                json!({"shared":true,"scenes":models::bypass(id).is_some(),"primary_latch":true});
        }
        if query.is_some() {
            let evidence = target.as_ref().map(|_| found.unwrap_or(&Value::Null));
            let controls = fields
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    let read = m.readback.as_ref();
                    let mut v = json!({"key":setting_key(id,i),"index":i,"domain":c.domain,
                    "catalog_default":null,
                    "shared":supports(c,false),"scenes":supports(c,true),
                    "shared_write_observed":read.is_some_and(|r|r.shared.contains(&i)),
                    "scene_write_observed":read.is_some_and(|r|r.scene.contains(&i))});
                    if let Some(offline) = level::discovery(id, i, evidence) {
                        // The original native field remains protected. Tone
                        // overrides use a separate dB key and a smaller scope.
                        if let Some([low, high])=m.tone_mic_db && offline["status"]=="offline_candidate" {
                            v["working_level"]=json!({"key":level::key(id,i),"unit":"dB",
                                "min":low,"max":high,"shared":true,"scenes":false,
                                "requires_catalog_match":true,"scope":"tone","persistence_verified":false});
                        }
                        v["offline"] = offline;
                    }
                    if matches!(c.domain, Domain::Mic) {
                        v["selector"] = mics.discovery(id, i, evidence);
                    }
                    if let Some(condition) = &c.condition {
                        v["condition"] = json!(condition);
                    }
                    if let Some(t) = found {
                        v["catalog_default"] = t["controls"][i]["default"].clone();
                        v["catalog_status"] = t["controls"][i]["status"].clone();
                    }
                    v
                })
                .collect::<Vec<_>>();
            row["controls"] = json!(controls);
        }
        rows.push(row);
    }
    ensure!(!rows.is_empty(), "unsupported QC tone model");
    Ok(
        json!({"format":"rigzen.tone.models","version":1,"firmware":models::BOOK.firmware,
        "models":rows,"routing":["single_row","linked_serial"],
        "authoring":{"format":"rigzen.tone","version":1,
        "blocks":"R1C1..R1C8, optionally R3C1..R3C8 in series",
        "lanes":["R1.input","R1.output or R3.output"],"scenes":"A through H, shared scalar or partial scene map",
        "revisions":"controls, lane levels, bypass and scene labels on the same models and positions",
        "microphones":"Inspect the cabinet ID. Use offline.key for shared dB estimates in simulation. Selector choices are dependencies only. Neither grants a device edit.",
        "save":"separate review for one new QC preset with recall"},
        "defaults":"Omitted controls inherit the settings observed immediately after insertion. Catalog declarations are advisory.",
        "catalog_supplied":target.is_some(),"device_access":false,"h90_required":false}),
    )
}

fn verify_controls(at: &str, id: u32, controls: &Controls) -> Result<()> {
    let fields = models::fields(id).context("unregistered QC model")?;
    for (key, v) in controls {
        if mics::selector(id, key).is_some() {
            // Checked against the operator catalog when constructing Tone.
            continue;
        }
        if let Some((_, scale)) = level::find(id, key) {
            level::normalize(scale, v).with_context(|| format!("invalid {at} {key}"))?;
            continue;
        }
        let (i, c) = fields
            .iter()
            .enumerate()
            .find(|(i, _)| setting_key(id, *i) == *key)
            .with_context(|| {
                format!(
                    "unknown {at} control {key:?}. See tone models {id} for exact keys and units"
                )
            })?;
        ensure!(
            supports(c, v.is_object()),
            "protected or unsupported {at} control {key:?} for this scope"
        );
        let check = |x: &Value| -> Result<()> {
            if let Some(r) = c.range() {
                ensure!(
                    x.as_f64().and_then(|value| r.normalize(value)).is_some(),
                    "{at} {key} requires a number in {}..={} {}",
                    r.min,
                    r.max,
                    r.unit
                );
            } else {
                ensure!(x.is_boolean(), "{at} {key} requires true or false");
            }
            parameter_in(id, i, x)?;
            Ok(())
        };
        match v {
            Value::Object(map) => {
                ensure!(!map.is_empty(), "empty scene table at {at} {key}");
                for (letter, value) in map {
                    ensure!(
                        matches!(letter.as_bytes(), [b'A'..=b'H']),
                        "use scene letters A through H at {at} {key}"
                    );
                    check(value)?;
                }
            }
            other => check(other)?,
        }
    }
    Ok(())
}

impl Tone {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        Self::parse_with_mics(bytes, &MicMap::default())
    }

    pub fn parse_with_mics(bytes: &[u8], mics: &MicMap) -> Result<Self> {
        let mut doc: Document =
            crate::source::change_document(bytes).context("invalid rigzen.tone YAML or JSON")?;
        ensure!(
            doc.format == "rigzen.tone" && doc.version == 1,
            "expected rigzen.tone version 1"
        );
        ensure!(
            doc.name.trim() == doc.name
                && doc.name.len() <= 32
                && !crate::capture::unsafe_native_name(&doc.name),
            "use a QC name of 1 to 32 letters, digits, spaces, hyphens or underscores"
        );
        ensure!(
            !doc.blocks.is_empty() && doc.blocks.len() <= 16,
            "provide 1 to 16 QC models"
        );
        let mut first = false;
        let mut linked = false;
        for (at, b) in &mut doc.blocks {
            let (r, _) = grid_address(at)?;
            ensure!(
                r == 0 || r == 2,
                "{at} requires an unsupported route. Use row 1 and optionally row 3"
            );
            first |= r == 0;
            linked |= r == 2;
            let m = models::model(b.id)
                .filter(|m| m.role == Role::Cell)
                .with_context(|| format!("unsupported QC block {} at {at}", b.id))?;
            ensure!(
                b.model.as_deref().is_none_or(|s| s == m.name),
                "model {} at {at} is {}",
                b.id,
                m.name
            );
            mics.bind(at, b)?;
            verify_controls(at, b.id, &b.controls)?;
        }
        ensure!(first, "start the signal path on row 1");
        for (at, c) in &doc.lanes {
            verify_controls(at, lane(at, linked)?, c)?;
        }
        let tone = Self(doc, mics.clone());
        // This also checks bypass, scene scope, switches, conflicts and
        // routing through the existing source editor and sparse encoders.
        let fixture = simulation::placement(&tone)?;
        let goal = tone.resolve(&fixture)?;
        settings(&goal, &fixture)?;
        Ok(tone)
    }

    pub fn yaml(&self) -> Result<String> {
        let yaml = serde_saphyr::to_string(&self.0)?;
        ensure!(
            Self::parse_with_mics(yaml.as_bytes(), &self.1)?.id()? == self.id()?,
            "lossy tone YAML conversion"
        );
        Ok(yaml)
    }

    /// Edit one authored value without accepting a wire address or a
    /// native payload. All validation also runs on the resulting document.
    pub fn revise(&self, at: &str, key: &str, scene: Option<char>, value: Value) -> Result<Self> {
        ensure!(
            value.is_number() || value.is_boolean(),
            "use a number or boolean in display units"
        );
        let mut next = self.0.clone();
        let v = if let Some(block) = next.blocks.get_mut(at) {
            if key == "bypass" {
                block.bypass.get_or_insert(Value::Null)
            } else {
                block.controls.entry(key.to_string()).or_default()
            }
        } else {
            lane(at, self.layout() == StudyLayout::LinkedSerial)?;
            next.lanes
                .entry(at.to_string())
                .or_default()
                .entry(key.to_string())
                .or_default()
        };
        if let Some(s) = scene {
            ensure!(SCENES.contains(&s), "use a scene A through H");
            if !v.is_object() {
                // A shared override belongs to all eight scenes. A previously
                // omitted value inherits the insertion default in other scenes.
                *v = if v.is_null() {
                    json!({})
                } else {
                    json!(
                        SCENES
                            .into_iter()
                            .map(|c| (c, v.clone()))
                            .collect::<BTreeMap<_, _>>()
                    )
                };
            }
            v[s.to_string()] = value;
        } else {
            ensure!(!v.is_object(), "choose a scene for this assigned control");
            *v = value;
        }
        Self::parse_with_mics(&serde_json::to_vec(&next)?, &self.1)
    }

    pub fn id(&self) -> Result<String> {
        Ok(digest(&serde_json::to_vec(&self.0)?))
    }
    pub fn name(&self) -> &str {
        &self.0.name
    }

    pub(super) fn layout(&self) -> StudyLayout {
        if self.0.blocks.keys().any(|s| s.starts_with("R3")) {
            StudyLayout::LinkedSerial
        } else {
            StudyLayout::SingleRow
        }
    }
    pub(super) fn grid(&self) -> BTreeMap<String, u32> {
        self.0
            .blocks
            .iter()
            .map(|(at, b)| (at.clone(), b.id))
            .collect()
    }

    // Use the same address and key vocabulary for defaults, current values
    // and edits. Never surface raw native placeholders as playable settings.
    pub(super) fn values(&self, d: &Definition) -> Value {
        fn unpack<T: Serialize>(states: &States<T>) -> Value {
            match states {
                States::Shared(v) => json!(v),
                States::Scenes(map) => json!(map),
            }
        }
        let output = if self.layout() == StudyLayout::LinkedSerial {
            "R3.output"
        } else {
            "R1.output"
        };
        let mut values = json!({});
        d.visit_layout(|at, m, role| {
            if role.is_some() && at != "R1.input" && at != output {
                return;
            }
            let mut controls = BTreeMap::new();
            for p in &m.parameters {
                if models::control(m.id, p.index).is_some() && p.unit != "native" {
                    let show = |v: &Value| display(m.id, p.index, v);
                    let visible = match &p.values {
                        States::Shared(v) => show(v),
                        States::Scenes(map) => json!(
                            map.iter()
                                .map(|(s, v)| (*s, show(v)))
                                .collect::<BTreeMap<_, _>>()
                        ),
                    };
                    controls.insert(setting_key(m.id, p.index), visible);
                }
            }
            let mut row = json!({"id":m.id,"controls":controls});
            for i in level::INDICES {
                if let Some(scale) = models::mic_level(m.id, i)
                    && d.firmware.modified == models::BOOK.firmware
                    && m.parameters[i].expression.is_none()
                    && let States::Shared(raw) = &m.parameters[i].values
                    && let Some(db) = level::display(scale, raw)
                {
                    row["offline_estimates"][level::key(m.id, i)] = db;
                }
            }
            if let Ok((r, c)) = grid_address(&at)
                && let Some(cell) = &d.rows[r].cells[c]
            {
                row["bypass"] = unpack(&cell.bypass);
            }
            values[at] = row;
        });
        values
    }

    pub fn check(&self) -> Result<Value> {
        let mut signal = Vec::new();
        for (at, b) in &self.0.blocks {
            signal.push(json!({"at":at,"id":b.id,"model":models::model(b.id).unwrap().name}));
        }
        let mut result = json!({"format":"rigzen.tone.check","valid":true,"definition_id":self.id()?,
            "name":self.0.name,"firmware":models::BOOK.firmware,"routing":self.layout(),
            "signal_chain":signal,"default_scene":"A","h90_required":false,"midi":false,
            "requires_actual_insertion_defaults":true,"target_checked":false,"device_access":false});
        self.annotate(&mut result);
        self.mic_requirements(&mut result, None)?;
        Ok(result)
    }

    // Reuse the existing source variation semantics, including assignment
    // guards, physical units, positional addressing and partial scene maps.
    pub(super) fn resolve(&self, placement: &Definition) -> Result<Definition> {
        adapt::check_template(placement, false)?;
        let mut grid = BTreeMap::new();
        placement.visit_layout(|at, m, role| {
            if role.is_none() {
                grid.insert(at, m.id);
            }
        });
        ensure!(
            self.grid() == grid && paths::audit(placement)["profile"] == json!(self.layout()),
            "QC signal chain differs from the authorized placement"
        );
        let mut blocks = BTreeMap::new();
        for (at, b) in &self.0.blocks {
            let mut change = serde_json::to_value(b)?;
            let obj = change.as_object_mut().unwrap();
            obj.remove("model");
            if let Some(controls) = obj.get_mut("controls").and_then(Value::as_object_mut) {
                controls.retain(|key, _| {
                    level::find(b.id, key).is_none() && mics::selector(b.id, key).is_none()
                });
                if controls.is_empty() {
                    obj.remove("controls");
                }
            }
            if obj.len() > 1 {
                blocks.insert(at, change);
            }
        }
        let mut lanes = BTreeMap::new();
        for (at, c) in &self.0.lanes {
            lanes.insert(
                at,
                json!({"id":lane(at,self.layout()==StudyLayout::LinkedSerial)?,"controls":c}),
            );
        }
        let variation: variation::Changes = serde_json::from_value(json!({
            "name":self.0.name,"blocks":blocks,"lanes":lanes,"scenes":self.0.scenes
        }))?;
        let mut result = placement.clone();
        result.vary(variation)?;
        self.project_levels(&mut result)?;
        compute::check_target(&result)?;
        // All further comparisons use the exact native quantization.
        Definition::read(&result.encode()?)
    }
}

// A scene selection with no following write is not a necessary operation.
// Start on A, select only scenes that have changed and return to A.
fn settings(goal: &Definition, base: &Definition) -> Result<Vec<Action>> {
    let mut result = vec![];
    let mut scene = 'A';
    for action in compute::settings(goal, base, true)? {
        if matches!(
            action,
            Action::Setting {
                change: Operation::SelectScene { .. }
            }
        ) {
            continue;
        }
        if let Action::Setting {
            change:
                Operation::Value {
                    scene: Some(next), ..
                }
                | Operation::Bypass {
                    scene: Some(next), ..
                },
        } = &action
            && *next != scene
        {
            scene = *next;
            result.push(Action::Setting {
                change: Operation::SelectScene { scene },
            });
        }
        result.push(action);
    }
    if scene != 'A' {
        result.push(Action::Setting {
            change: Operation::SelectScene { scene: 'A' },
        });
    }
    let mut scene = 'A';
    for op in &result {
        op.request(u64::MAX, scene)?;
        scene = op.scene_after(scene);
    }
    Ok(result)
}
