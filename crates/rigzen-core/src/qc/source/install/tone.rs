//! A portable QC sound is an ordered placement and a small set of overrides.
//! The compiler binds it to independently observed insertion defaults. No
//! arbitrary wire operations or destinations can come from a definition.
use super::{action::Action, *};
use crate::digest;
use crate::qc::{
    models::{self, Domain, Role},
    source::{Cell, author::setting_key, grid_address, variation},
};

mod additions;
pub(super) use additions::Additions;
pub mod catalog_session;
mod conditions;
mod draft;
pub use draft::{Draft, DraftGrid};
mod level;
mod mics;
pub(super) use mics::FactoryMic;
pub use mics::MicMap;
pub(in crate::qc) use mics::catalog_mic;
mod parameters;
mod portable;
pub use portable::Resolution;
mod reconcile;
mod simulation;
#[cfg(test)]
mod tests;
pub use super::working::tone_session::{Insertion, Placement, Session, Start, Update};
pub use simulation::Simulation;

pub const EXAMPLE: &str = include_str!("tone/example.yaml");

/// Keep the stock example byte-for-byte unless a model label changed.
pub fn example() -> Result<String> {
    let mut doc: Value = crate::source::change_document(EXAMPLE.as_bytes())?;
    let mut changed = false;
    for block in doc["blocks"]
        .as_object_mut()
        .context("missing example blocks")?
        .values_mut()
    {
        let id = serde_json::from_value(block["id"].clone())?;
        let name = models::model(id).context("missing example model")?.name;
        if block["model"] != name {
            block["model"] = name.into();
            changed = true;
        }
    }
    let text = if changed {
        serde_saphyr::to_string(&doc)?
    } else {
        EXAMPLE.to_owned()
    };
    Tone::parse(text.as_bytes())?;
    Ok(text)
}

type Controls = BTreeMap<String, Value>;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Block {
    id: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    assets: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    controls: Controls,
    #[serde(skip_serializing_if = "Option::is_none")]
    bypass: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    latch: Option<char>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sidechain: Option<String>,
}

/// Parsed only via `parse`. There are deliberately no commands, native
/// templates, captures, device identities or MIDI routes in this format.
#[derive(Clone, Serialize)]
#[serde(transparent)]
pub struct Tone(Document, #[serde(skip)] MicMap);

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Parallel {
    // Public addresses are one-based and include both endpoints.
    split: u8,
    merge: u8,
}

impl Parallel {
    fn points(self) -> Split {
        Split {
            split: i32::from(self.split) - 1,
            mix: i32::from(self.merge) - 1,
        }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Document {
    format: String,
    version: u8,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    catalog_sha256: Option<String>,
    /// An existing, independently observed selection is the only source of
    /// these native cells. Their identities confer no plugin entitlement.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    protected_plugins: BTreeMap<String, u32>,
    blocks: BTreeMap<String, Block>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    lanes: BTreeMap<String, Controls>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    scenes: BTreeMap<char, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parallel: Option<Parallel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parallel_r1: Option<Parallel>,
}

impl From<Tone> for Document {
    fn from(tone: Tone) -> Self {
        let mut doc = tone.0;
        // Model names are optional annotations on validated registry IDs.
        for block in doc.blocks.values_mut() {
            block.model = models::model(block.id).map(|m| m.name.to_owned());
        }
        doc
    }
}

impl From<Draft> for Document {
    fn from(draft: Draft) -> Self {
        draft.doc
    }
}

fn supports(c: &models::Control, scene: bool) -> bool {
    c.build
        && if c.condition.is_some() {
            !scene && conditions::requirement(c).is_some()
        } else {
            c.range().is_some() || c.switch_edit(scene) || (c.tone_gate && !scene)
        }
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
            if r.accepts(shorter, r.unit) && native(shorter) == Some(bits) {
                return json!(shorter);
            }
        }
    }
    json!(x)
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
    let listed = target.as_ref().map(|r| r.tone_catalog(query)).transpose()?;
    let mut rows = Vec::new();
    for m in models::all().filter(|m| {
        matches!(
            m.role,
            Role::Cell | Role::Input | Role::Output | Role::Mixer
        )
    }) {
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
            row["target_conflict"] = found
                .map(|v| v["conflict"].clone())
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
                                "requires_catalog_match":true,"scope":"tone","persistence_verified":false,
                                "requires_exact_preview":!m.tone_mic_session,
                                "observed_display_db":read.and_then(|r|r.mic_panel_db).map(|p|p[usize::from(i==10)]),
                                "hardware_range_verified":false});
                        }
                        v["offline"] = offline;
                    }
                    if matches!(c.domain, Domain::Mic) {
                        v["selector"] = mics.discovery(id, i, evidence);
                        v["shared"] = (v["selector"]["scope"] == "shared").into();
                    }
                    if let Some(condition) = &c.condition {
                        v["condition"] = json!(condition);
                        if let Some((index,value))=conditions::requirement(c) {
                            v["requires"]=json!({"control":setting_key(id,index),"value":value,"scope":"shared","included_in_yaml":true});
                        }
                    }
                    parameters::describe(&mut v, c, i, evidence);
                    v
                })
                .collect::<Vec<_>>();
            row["controls"] = json!(controls);
        }
        rows.push(row);
    }
    ensure!(!rows.is_empty(), "unsupported QC tone model");
    Ok(
        json!({"format":"rigzen.tone.models","version":1,"device":"quad_cortex","firmware":models::BOOK.firmware,
        "models":rows,"routing":["single_row","linked_serial","linked_parallel"],
        "authoring":{"format":"rigzen.tone","version":1,
        "blocks":"R1C1..R1C8, optionally R3C1..R3C8 in series or parallel with R4",
        "parallel":{"example":{"split":2,"merge":6},"mixer":{"at":"R3.mixer","id":models::lane(Role::Mixer)},"columns":"one-based inclusive, 2 <= split < merge <= 8","a":"R3 between split and merge","b":"R4 within the same span","common":"R1 and the rest of R3","requires":"each branch has an active block in every scene"},
        "lanes":["R1.input","R1.output or R3.output","R3.mixer for parallel only"],"scenes":"A through H, shared scalar or partial scene map",
        "numbers":"Use the exact key and a number in its declared unit. Only step_size constrains input increments. The steps field counts display positions.",
        "revisions":"controls, lane levels, bypass, scene labels and extra blocks in empty cells on the same route",
        "add_blocks":{"method":"resubmit the complete definition","preserves":"existing models, positions and assignments","requires":"unchanged routing, vacant cells and no new latch bindings","device":"separate approval of this preview, or operator-enabled insertions in a muted MCP session","defaults":"read after insertion before planning overrides"},
        "microphones":"Inspect the cabinet ID. Use working_level for supported shared dB edits. Use offline.key for estimates in simulation. Factory selectors require a matching model-specific cabinet menu, channel and target default.",
        "save":"separate review for one new QC preset with recall"},
        "defaults":"Omitted controls inherit observed insertion values, except switches required by explicit controls. Required switch values are shown in the normalized YAML. Catalog declarations are advisory.",
        "catalog_supplied":target.is_some(),"catalog_limits":parameters::catalog_limits(),
        "device_access":false,"device_write_allowed":false,"h90_required":false}),
    )
}

fn verify_controls(
    at: &str,
    id: u32,
    controls: &Controls,
    catalog_block: Option<&crate::qc::Catalog>,
) -> Result<()> {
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
        let (index, c) = fields
            .iter()
            .enumerate()
            .find(|(i, _)| setting_key(id, *i) == *key)
            .with_context(|| {
                format!(
                    "unknown {at} control {key:?}. See tone models {id} for exact keys and units"
                )
            })?;
        let measured_switch = v.is_object()
            && c.build
            && c.condition.is_none()
            && catalog_block.is_some_and(|book| {
                book.scene_trial(id, index)
                    && (c.switch_edit(false)
                        || (c.tone_gate && book.scene_parent_verified(id, index, key)))
            });
        ensure!(
            supports(c, v.is_object()) || measured_switch,
            "protected or unsupported {at} control {key:?} for this scope"
        );
        let check = |x: &Value| -> Result<()> {
            if let Some(r) = c.range() {
                parameters::validate_number(at, key, r, x)?;
            } else {
                ensure!(x.is_boolean(), "{at} {key} requires true or false");
            }
            Ok(())
        };
        match v {
            Value::Object(map) => {
                // Catalog sessions retain their insertion defaults and can
                // restore the last override without dropping the assignment.
                ensure!(
                    !map.is_empty()
                        || (catalog_block.is_some()
                            && (c.range().is_some()
                                || models::scene_switch(id, index)
                                || measured_switch)),
                    "empty scene table at {at} {key}"
                );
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

impl Document {
    pub(crate) fn recovery_routing(&self, ids: &mut BTreeSet<u32>) -> Value {
        let mut lanes = BTreeMap::from([
            ("R1.input", models::lane(Role::Input)),
            (
                if self.linked() {
                    "R3.output"
                } else {
                    "R1.output"
                },
                models::lane(Role::Output),
            ),
        ]);
        if self.splits().next().is_some() {
            for (role, name) in [
                (Role::Splitter, "splitter"),
                (Role::CombinedSplitter, "combined_splitter"),
                (Role::Mixer, "mixer"),
            ] {
                lanes.insert(name, models::lane(role));
            }
        }
        ids.extend(lanes.values().copied());
        json!({"lanes":lanes,"linked":self.linked(),"parallel":self.parallel,"parallel_r1":self.parallel_r1,
            "overrides":self.lanes,"ports_inherited":true})
    }

    fn lane(&self, key: &str) -> Result<u32> {
        let role = match key {
            "R1.input" => Role::Input,
            "R1.output" if !self.linked() => Role::Output,
            "R3.output" if self.linked() => Role::Output,
            "R1.mixer" if self.parallel_r1.is_some() => Role::Mixer,
            "R3.mixer" if self.parallel.is_some() => Role::Mixer,
            catalog_session::stereo::AT if self.parallel.is_some() => Role::CombinedSplitter,
            _ => anyhow::bail!(
                "use R1.input, the final output or the mixer on a declared parallel route"
            ),
        };
        Ok(models::lane(role))
    }

    // Row addresses are zero-based internally. The original `parallel`
    // always describes rows 3 and 4, even when both pairs are used.
    fn splits(&self) -> impl Iterator<Item = (u8, Parallel)> {
        [(0, self.parallel_r1), (2, self.parallel)]
            .into_iter()
            .filter_map(|(r, p)| p.map(|p| (r, p)))
    }

    fn split_at(&self, row: u8) -> Option<Parallel> {
        self.splits().find(|(r, _)| *r == row).map(|(_, p)| p)
    }

    fn routed(&self) -> bool {
        self.parallel_r1.is_some() || self.linked()
    }

    fn linked(&self) -> bool {
        self.blocks.keys().any(|s| s.starts_with("R3"))
    }

    fn layout(&self) -> StudyLayout {
        if self.linked() {
            StudyLayout::LinkedSerial
        } else {
            StudyLayout::SingleRow
        }
    }

    fn validate(
        bytes: &[u8],
        mut bind: impl FnMut(&str, &mut Block) -> Result<()>,
    ) -> Result<Self> {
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
        for (_, p) in doc.splits() {
            ensure!(
                p.split >= 2 && p.split < p.merge && p.merge <= 8,
                "parallel uses one-based columns with 2 <= split < merge <= 8"
            );
        }
        ensure!(!doc.blocks.is_empty(), "provide at least one QC model");
        let mut first = false;
        for (at, b) in &mut doc.blocks {
            let (r, c) = grid_address(at)?;
            let lower = match r {
                1 => doc.parallel_r1,
                3 => doc.parallel,
                _ => None,
            };
            ensure!(
                r == 0
                    || r == 2
                    || lower.is_some_and(
                        |p| (usize::from(p.split)..=usize::from(p.merge)).contains(&(c + 1))
                    ),
                "{at} requires a declared parallel span on the preceding row"
            );
            first |= r == 0;
            bind(at, b)?;
        }
        ensure!(
            first || doc.parallel.is_some(),
            "start the serial signal path on row 1"
        );
        for (upper, p) in doc.splits() {
            for row in [upper + 1, upper + 2] {
                ensure!(
                    (p.split..=p.merge).any(|i| doc.blocks.contains_key(&format!("R{row}C{i}"))),
                    "parallel needs a block inside the declared span on row {row}"
                );
            }
        }
        for (at, c) in &doc.lanes {
            if at == catalog_session::stereo::AT {
                catalog_session::stereo::validate(&doc)?;
            } else {
                verify_controls(at, doc.lane(at)?, c, None)?;
            }
        }
        Ok(doc)
    }

    fn edited(&self, edits: &[crate::source::Adjustment], allow_assets: bool) -> Result<Self> {
        ensure!(!edits.is_empty(), "supply at least one QC adjustment");
        let mut next = self.clone();
        let mut seen = BTreeMap::<_, BTreeSet<_>>::new();
        for edit in edits {
            let (at, key, scene) = (edit.at.as_str(), edit.control.as_str(), edit.scene);
            let scopes = seen.entry((at, key)).or_default();
            ensure!(
                (scopes.is_empty() || (scene.is_some() && !scopes.contains(&None)))
                    && scopes.insert(scene),
                "overlapping QC changes to {at}.{key}. Specify one shared value or distinct scenes"
            );
            if edit.value == json!({"inherit":true}) {
                next.inherit(at, key, scene)?;
            }
        }
        // Remove only pre-existing overrides. An initially single-scene
        // table can lose its entry and gain another in the same batch.
        for edit in edits {
            if edit.control == "assets" {
                ensure!(
                    allow_assets && edit.scene.is_none(),
                    "file revisions require a local library and shared scope"
                );
                let block = next.blocks.get_mut(&edit.at).context("missing QC loader")?;
                ensure!(
                    !block.assets.is_empty(),
                    "expected a QC capture or IR loader"
                );
                // Draft::parse resolves the entire batch against the attached library.
                block.assets = serde_json::from_value(edit.value.clone())
                    .context("use a list of exact file names in channel order")?;
            } else if edit.value != json!({"inherit":true}) {
                next.edit(&edit.at, &edit.control, edit.scene, edit.value.clone())?;
            }
        }
        Ok(next)
    }

    // Removing a shared override restores the actual insertion value.
    // Keep existing scene assignments and every other scene intact.
    fn inherit(&mut self, at: &str, key: &str, scene: Option<char>) -> Result<()> {
        let selector = self
            .blocks
            .get(at)
            .is_some_and(|b| catalog_mic::selector(b.id, key).is_some());
        if let Some(letter) = scene {
            ensure!(
                !selector && SCENES.contains(&letter),
                "expected an assigned QC scene A through H"
            );
            let value = if let Some(block) = self.blocks.get_mut(at) {
                if key == "bypass" {
                    block.bypass.as_mut()
                } else {
                    block.controls.get_mut(key)
                }
            } else {
                self.lanes.get_mut(at).and_then(|row| row.get_mut(key))
            };
            let scenes = value
                .and_then(Value::as_object_mut)
                .context("choose an existing scene override")?;
            ensure!(
                scenes.remove(&letter.to_string()).is_some(),
                "no override in this scene"
            );
            // The full document check decides whether all eight slots can
            // inherit the original values with the assignment retained.
            return Ok(());
        }
        let old = if let Some(block) = self.blocks.get_mut(at) {
            if key == "bypass" {
                block.bypass.take()
            } else {
                block.controls.remove(key)
            }
        } else {
            let row = self
                .lanes
                .get_mut(at)
                .context("choose an existing QC block or lane")?;
            let previous = row.remove(key);
            if row.is_empty() {
                self.lanes.remove(at);
            }
            previous
        };
        let value = old.with_context(|| format!("no explicit override at {at}.{key}"))?;
        ensure!(
            selector || !value.is_object(),
            "choose a scene. Removing a scene assignment is unsupported"
        );
        Ok(())
    }

    fn edit(&mut self, at: &str, key: &str, scene: Option<char>, value: Value) -> Result<()> {
        if let Some(block) = self.blocks.get_mut(at)
            && catalog_mic::selector(block.id, key).is_some()
        {
            ensure!(
                scene.is_none() && value.is_object(),
                "use a shared microphone key or label"
            );
            block.controls.insert(key.to_string(), value);
            return Ok(());
        }
        ensure!(
            value.is_number()
                || value.is_boolean()
                || (self.catalog_sha256.is_some() && value.is_string()),
            "use a number or boolean in display units"
        );
        let v = if let Some(block) = self.blocks.get_mut(at) {
            if key == "bypass" {
                block.bypass.get_or_insert(Value::Null)
            } else {
                block.controls.entry(key.to_string()).or_default()
            }
        } else {
            self.lane(at)?;
            self.lanes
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
        Ok(())
    }
}

impl Tone {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        Self::parse_with_mics(bytes, &MicMap::default())
    }

    pub fn parse_with_mics(bytes: &[u8], mics: &MicMap) -> Result<Self> {
        let mut tone = Self::parse_stored(bytes, mics)?;
        parameters::canonicalize(&mut tone.0);
        Ok(tone)
    }

    // Existing journals bind exact historical number spellings. Validate
    // them in full without changing the document used to replay the hash.
    fn parse_stored(bytes: &[u8], mics: &MicMap) -> Result<Self> {
        let doc = Document::validate(bytes, |at, b| {
            ensure!(
                b.assets.is_empty(),
                "named asset dependencies require offline --catalog"
            );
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
            conditions::bind(at, b)?;
            verify_controls(at, b.id, &b.controls, None)
        })?;
        ensure!(
            doc.catalog_sha256.is_none()
                && doc.protected_plugins.is_empty()
                && !doc.lanes.contains_key(catalog_session::stereo::AT)
                && doc.parallel_r1.is_none()
                && doc.blocks.values().all(|b| b.sidechain.is_none()),
            "a catalog draft, row 1 split or sidechain requires --catalog"
        );
        let tone = Self(doc, mics.clone());
        // This also checks bypass, scene scope, switches, conflicts and
        // routing through the existing source editor and sparse encoders.
        let fixture = simulation::placement(&tone)?;
        let goal = tone.resolve(&fixture)?;
        settings(&tone, None, &fixture, &goal, &fixture)?;
        Ok(tone)
    }

    pub fn yaml(&self) -> Result<String> {
        let yaml = serde_saphyr::to_string(&self.0)?;
        ensure!(
            Self::parse_stored(yaml.as_bytes(), &self.1)?.id()? == self.id()?,
            "lossy tone YAML conversion"
        );
        Ok(yaml)
    }

    /// Edit one authored value without accepting a wire address or a
    /// native payload. All validation also runs on the resulting document.
    pub fn revise(&self, at: &str, key: &str, scene: Option<char>, value: Value) -> Result<Self> {
        self.revise_with_mics(at, key, scene, value, &self.1)
    }

    pub fn revise_with_mics(
        &self,
        at: &str,
        key: &str,
        scene: Option<char>,
        value: Value,
        menus: &MicMap,
    ) -> Result<Self> {
        self.revise_many(
            &[crate::source::Adjustment {
                at: at.into(),
                control: key.into(),
                scene,
                value,
            }],
            menus,
        )
    }

    /// Resolve dependencies after the whole revision. A switch and its
    /// dependent value may change together, regardless of input order.
    pub fn revise_working(&self, edits: &[crate::source::Adjustment]) -> Result<Self> {
        self.revise_many(edits, &self.1)
    }

    /// As above, with an operator-supplied microphone map.
    pub fn revise_many(&self, edits: &[crate::source::Adjustment], menus: &MicMap) -> Result<Self> {
        let next = self.0.edited(edits, false)?;
        let validated = Self::parse_with_mics(&serde_json::to_vec(&next)?, menus)?;
        for edit in edits {
            if edit.scene.is_none() && edit.value == json!({"inherit":true}) {
                ensure!(
                    !validated
                        .0
                        .blocks
                        .get(&edit.at)
                        .is_some_and(|b| b.controls.contains_key(&edit.control)),
                    "{}.{} is required by another setting",
                    edit.at,
                    edit.control
                );
            }
        }
        Ok(validated)
    }

    pub fn id(&self) -> Result<String> {
        Ok(digest(&serde_json::to_vec(&self.0)?))
    }
    pub fn name(&self) -> &str {
        &self.0.name
    }

    pub(super) fn routing(&self) -> &'static str {
        if self.0.parallel.is_some() {
            "linked_parallel"
        } else if self.layout() == StudyLayout::LinkedSerial {
            "linked_serial"
        } else {
            "single_row"
        }
    }

    pub(super) fn split(&self) -> Option<Split> {
        self.0.parallel.map(Parallel::points)
    }

    // The two linked shapes share ports. A split is an additional,
    // explicitly approved operation on a neutral downstream lane.
    pub(super) fn route(&self, d: &mut Definition) -> Result<()> {
        for (r, (input, output)) in self.layout().ports().into_iter().enumerate() {
            d.rows[r].input_port = input;
            d.rows[r].output_port = output;
        }
        if let Some(points) = self.split() {
            let upper = &mut d.rows[2];
            ensure!(
                matches!(upper.split_points.as_slice(),[p] if p.split == -1 && p.mix == -1)
                    && upper.mix_bypass == [false; 8]
                    && upper.split_bypass == [false; 8]
                    && SCENES
                        .into_iter()
                        .all(|scene| paths::check_balance(upper, scene)),
                "parallel routing needs an unused row 3 split with a verified centered, normal splitter and mixer"
            );
            upper.split_points = vec![points];
        }
        Ok(())
    }

    fn layout(&self) -> StudyLayout {
        self.0.layout()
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
            if role.is_some()
                && at != "R1.input"
                && at != output
                && !(at == "R3.mixer" && self.0.parallel.is_some())
            {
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

    pub(super) fn required_models(&self) -> BTreeSet<u32> {
        let mut ids: BTreeSet<_> = self.grid().into_values().collect();
        ids.extend([
            models::lane(models::Role::Input),
            models::lane(models::Role::Output),
        ]);
        if self.split().is_some() {
            ids.extend(
                [
                    models::Role::Splitter,
                    models::Role::CombinedSplitter,
                    models::Role::Mixer,
                ]
                .map(models::lane),
            );
        }
        ids
    }

    /// Even a matching catalog cannot establish license entitlement, DSP
    /// resources or the actual values returned after a fresh insertion.
    pub fn check_against(&self, catalog: Option<&[u8]>) -> Result<Value> {
        let mut data = self.check()?;
        if let Some(bytes) = catalog {
            let ids = self.required_models();
            let plugins =
                crate::qc::source::repository::Repository::read(bytes).tone_dependencies(&ids)?;
            self.check_catalog(bytes)?;
            data["target_catalog"] = json!({"status":"checked_declarations","models":ids,
                "limits":parameters::catalog_limits(),"plugin_dependencies":plugins,
                "licenses_confirmed":false,"dsp_capacity_confirmed":false});
        }
        Ok(data)
    }

    pub fn check(&self) -> Result<Value> {
        let mut signal = Vec::new();
        for (at, b) in &self.0.blocks {
            signal.push(json!({"at":at,"id":b.id,"model":models::model(b.id).unwrap().name}));
        }
        let mut result = json!({"format":"rigzen.tone.check","valid":true,"definition_id":self.id()?,
            "name":self.0.name,"firmware":models::BOOK.firmware,"routing":self.routing(),
            "signal_chain":signal,"default_scene":"A","h90_required":false,"midi":false,
            "requires_actual_insertion_defaults":true,"target_checked":false,"device_access":false});
        if let Some(p) = self.0.parallel {
            result["parallel"] = json!(p);
            let path = paths::audit(&self.resolve(&simulation::placement(self)?)?);
            for key in ["common_input", "branch_a", "branch_b", "common_output"] {
                result[key] = path[key].clone();
            }
        }
        self.annotate(&mut result);
        self.mic_requirements(&mut result, None)?;
        Ok(result)
    }

    // Reuse the existing source variation semantics, including assignment
    // guards, physical units, positional addressing and partial scene maps.
    pub(super) fn resolve(&self, placement: &Definition) -> Result<Definition> {
        adapt::check_template(placement, self.0.parallel.is_some())?;
        if let Some(p) = self.split() {
            ensure!(
                placement.rows[2].split_points == [p],
                "QC split or merge differs from approved columns"
            );
        }
        let mut grid = BTreeMap::new();
        placement.visit_layout(|at, m, role| {
            if role.is_none() {
                grid.insert(at, m.id);
            }
        });
        ensure!(
            self.grid() == grid && paths::audit(placement)["profile"] == self.routing(),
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
            lanes.insert(at, json!({"id":self.0.lane(at)?,"controls":c}));
        }
        let variation: variation::Changes = serde_json::from_value(json!({
            "name":self.0.name,"blocks":blocks,"lanes":lanes,"scenes":self.0.scenes
        }))?;
        let mut result = placement.clone();
        result.vary_tone(variation)?;
        self.project_levels(&mut result)?;
        self.project_mics(&mut result)?;
        compute::check_target(&result)?;
        // All further comparisons use the exact native quantization.
        Definition::read(&result.encode()?)
    }
}

// A scene selection with no following write is not a necessary operation.
// Start on A, select only scenes that have changed and return to A.
fn settings(
    tone: &Tone,
    prior: Option<&Tone>,
    defaults: &Definition,
    goal: &Definition,
    base: &Definition,
) -> Result<Vec<Action>> {
    let (prepared, mut result) = tone.mic_plan(prior, defaults, base, goal)?;
    let mut scene = 'A';
    for action in compute::settings(goal, &prepared, true)? {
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
    conditions::order(&mut result, base, goal)?;
    let mut scene = 'A';
    for op in &result {
        op.request(u64::MAX, scene)?;
        scene = op.scene_after(scene);
    }
    Ok(result)
}
