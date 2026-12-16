//! Version 1 recipes describe selected controls. Never reconstruct a whole device
//! from this partial view. Derive local candidates only from reviewed native bytes.
use crate::{Rig, h90, stage};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    pub schema: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qc: Option<Section>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub h90: Option<Section>,
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Section {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<Layout>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub firmware: Option<String>,
    pub controls: Vec<Setting>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Setting {
    pub address: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene: Option<char>,
    pub control: String,
    pub unit: String,
    pub base: f64,
    pub value: f64,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Change,
    PreserveManual,
    Conflict,
    AlreadyApplied,
}

#[derive(Serialize, Debug)]
pub struct Difference {
    pub device: &'static str,
    #[serde(flatten)]
    pub setting: Setting,
    pub observed: f64,
    pub status: Status,
}

#[derive(Serialize, Debug)]
pub struct Plan {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub plan_id: String,
    pub staging: stage::Preview,
    pub offline_only: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub captures: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub h90_comparison: Option<serde_json::Value>,
    pub conflicts: usize,
    pub unchanged: usize,
    pub differences: Vec<Difference>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub qc_coverage: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub h90_coverage: Option<serde_json::Value>,
}

#[derive(Deserialize, Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    RoomV3,
    SpringV3,
    RotarySpringV3,
}

pub(crate) fn effects(
    program: &h90::Program,
) -> Result<(Layout, Vec<h90::effects::AddressedField>)> {
    if h90::edit::is_room(program) {
        Ok((
            Layout::RoomV3,
            h90::edit::ROOM.iter().map(|f| (('A', f.key), f)).collect(),
        ))
    } else {
        let fields = h90::effects::fields(program)?;
        let layout = if program.algorithm_data.contains_key(&'B') {
            Layout::RotarySpringV3
        } else {
            Layout::SpringV3
        };
        Ok((layout, fields))
    }
}

impl Recipe {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        ensure!(
            !bytes.is_empty() && bytes.len() <= 512 * 1024,
            "recipe must be 1 byte to 512 KiB"
        );
        let recipe: Self = serde_saphyr::from_str(std::str::from_utf8(bytes)?)?;
        ensure!(recipe.schema == 1, "expected Rigzen recipe schema 1");
        ensure!(recipe.qc.is_some() || recipe.h90.is_some(), "empty recipe");
        Ok(recipe)
    }

    pub fn yaml(&self) -> Result<String> {
        let yaml = serde_saphyr::to_string(self)?;
        ensure!(
            yaml.len() <= 512 * 1024,
            "recipe exceeds 512 KiB, select a block or scene"
        );
        Ok(yaml)
    }

    pub fn draft(rig: &Rig) -> Result<Self> {
        Self::focused(rig, None, None)
    }

    /// A and B address H90 sides. QC blocks are exact, never path prefixes.
    /// A scene filter omits static controls, which affect every scene.
    pub fn focused(rig: &Rig, block: Option<&str>, scene: Option<char>) -> Result<Self> {
        let side = matches!(block, Some("A" | "B"));
        ensure!(!side || scene.is_none(), "H90 side has no QC scene");
        let scene = scene.map(|s| s.to_ascii_uppercase());
        ensure!(
            scene.is_none_or(|s| ('A'..='H').contains(&s)),
            "expected scene A through H"
        );
        let mut recipe =
            Self::draft_selected(rig, !side, side || (block.is_none() && scene.is_none()))?;
        for section in [&mut recipe.qc, &mut recipe.h90].into_iter().flatten() {
            section.controls.retain(|row| {
                let owner = row
                    .address
                    .split_once(".param[")
                    .or_else(|| row.address.split_once('.'))
                    .map(|(prefix, _)| prefix);
                (block.is_none() || block == owner) && (scene.is_none() || scene == row.scene)
            });
            ensure!(
                !section.controls.is_empty(),
                "no supported controls in selection"
            );
        }
        Ok(recipe)
    }

    fn draft_selected(rig: &Rig, include_qc: bool, include_h90: bool) -> Result<Self> {
        let qc = rig.qc.as_ref().filter(|_| include_qc).map(|snapshot| {
            let mut controls = Vec::new();
            for (address, p) in &snapshot.parameters {
                let Some((block, _)) = address.split_once(".param[") else {
                    continue;
                };
                let Some(&model) = snapshot.models.get(block) else {
                    continue;
                };
                let scene = snapshot.scene_controls.contains_key(address);
                if !snapshot.recipe_control(address) {
                    continue;
                }
                for (i, v) in p.display.iter().take(if scene { 8 } else { 1 }).enumerate() {
                    if let Some(value) = v {
                        controls.push(Setting {
                            address: address.clone(),
                            model: Some(model),
                            scene: scene.then_some((b'A' + i as u8) as char),
                            control: p.range.name.into(),
                            unit: p.range.unit.into(),
                            base: *value,
                            value: *value,
                        });
                    }
                }
            }
            Section {
                layout: None,
                name: snapshot.name.clone(),
                firmware: snapshot.firmware.clone(),
                controls,
            }
        });
        let mut h90 = None;
        if let Some(program) = rig.h90.as_ref().filter(|_| include_h90) {
            let (layout, fields) = effects(program)?;
            let mut controls = Vec::new();
            for ((side, key), spec) in fields {
                let base = program.algorithm_data[&side]
                    .get(key)
                    .and_then(|v| v.as_f64())
                    .with_context(|| format!("missing H90 field {side}.{key}"))?;
                ensure!(
                    h90::effects::valid(spec, base),
                    "unsupported H90 value for {side}.{key}"
                );
                controls.push(Setting {
                    address: format!("{side}.{key}"),
                    model: None,
                    scene: None,
                    control: spec.name.into(),
                    unit: spec.unit.into(),
                    base,
                    value: base,
                });
            }
            h90 = Some(Section {
                layout: Some(layout),
                name: program.name.clone(),
                firmware: None,
                controls,
            });
        }
        ensure!(
            qc.is_some() || h90.is_some(),
            "recipes require --qc, --h90 or --demo"
        );
        let draft = Self {
            schema: 1,
            qc,
            h90,
            capture_id: rig.captures.as_ref().map(|c| c.capture_id.clone()),
        };
        for section in [draft.qc.as_ref(), draft.h90.as_ref()]
            .into_iter()
            .flatten()
        {
            ensure!(
                !section.controls.is_empty(),
                "no supported controls for {}",
                section.name
            );
        }
        Ok(draft)
    }

    pub fn plan(&self, rig: &Rig) -> Result<Plan> {
        let (mut plan, _) = self.review(rig)?;
        self.include_coverage(rig, &mut plan);
        Ok(plan)
    }

    pub(crate) fn include_coverage(&self, rig: &Rig, plan: &mut Plan) {
        // Derived scope is presentation data. Keep existing review IDs and
        // staged recovery records bound to the original review serialization.
        plan.qc_coverage = rig
            .qc
            .as_ref()
            .zip(self.qc.as_ref())
            .map(|(q, s)| q.coverage(Some(s)));
        plan.h90_coverage = rig
            .h90
            .as_ref()
            .zip(self.h90.as_ref())
            .map(|(p, s)| p.scope(Some(s.controls.len())));
    }

    pub fn stage(&self, rig: &Rig, expected_id: &str) -> Result<stage::Bundle> {
        let (plan, bundle) = self.review(rig)?;
        ensure!(
            plan.plan_id == expected_id,
            "plan or source changed. Review a new plan"
        );
        bundle.with_context(|| {
            format!(
                "cannot stage this plan: {}",
                plan.staging.blocked.as_deref().unwrap_or("no changes")
            )
        })
    }

    fn review(&self, rig: &Rig) -> Result<(Plan, Option<stage::Bundle>)> {
        stage::review(rig, self, self.compare_settings(rig)?)
    }

    // A standalone definition and a native export have different outputs.
    // Reuse selection, three-way comparison and unit validation for both.
    pub(crate) fn compare_settings(&self, rig: &Rig) -> Result<Plan> {
        ensure!(
            self.schema == 1 && (self.qc.is_some() || self.h90.is_some()),
            "invalid recipe schema or missing controls"
        );
        ensure!(
            self.capture_id.as_ref() == rig.captures.as_ref().map(|c| &c.capture_id),
            "capture or profile changed, or missing recipe binding. Review the source and draft again"
        );
        let observed = Self::draft_selected(rig, self.qc.is_some(), self.h90.is_some())?;
        let specs: BTreeMap<_, _> = match rig.h90.as_ref().filter(|_| self.h90.is_some()) {
            Some(program) => effects(program)?
                .1
                .into_iter()
                .map(|((side, key), field)| (format!("{side}.{key}"), field))
                .collect(),
            None => BTreeMap::new(),
        };
        let mut plan = Plan {
            plan_id: String::new(),
            staging: Default::default(),
            offline_only: true,
            captures: rig
                .captures
                .as_ref()
                .map(serde_json::to_value)
                .transpose()?,
            h90_comparison: rig
                .h90_comparison
                .as_ref()
                .map(serde_json::to_value)
                .transpose()?,
            conflicts: 0,
            unchanged: 0,
            differences: vec![],
            qc_coverage: None,
            h90_coverage: None,
        };
        for (device, section, current) in [
            ("qc", &self.qc, &observed.qc),
            ("h90", &self.h90, &observed.h90),
        ] {
            let Some(section) = section else { continue };
            let current = current
                .as_ref()
                .with_context(|| format!("missing input for {device}"))?;
            ensure!(!section.controls.is_empty(), "empty {device} controls");
            ensure!(
                section.layout == current.layout
                    && section.name == current.name
                    && section.firmware == current.firmware,
                "{device} layout, name or firmware mismatch"
            );
            let by_address: BTreeMap<_, _> = current
                .controls
                .iter()
                .map(|s| ((s.address.as_str(), s.scene), s))
                .collect();
            let mut seen = BTreeSet::new();
            for target in &section.controls {
                let key = (target.address.as_str(), target.scene);
                ensure!(
                    seen.insert(key),
                    "duplicate {device} address and scene: {key:?}"
                );
                let actual = by_address
                    .get(&key)
                    .with_context(|| format!("unknown or unsupported {device} control {key:?}"))?;
                ensure!(
                    actual.model == target.model
                        && actual.unit == target.unit
                        && actual.control == target.control,
                    "model, unit or control mismatch for {key:?}"
                );
                let normalize = |value: f64| -> Result<f32> {
                    ensure!(value.is_finite(), "non-finite value for {key:?}");
                    if device == "qc" {
                        let range = rig
                            .qc
                            .as_ref()
                            .and_then(|q| q.parameters.get(&target.address))
                            .context("missing QC range")?
                            .range;
                        Ok(range.normalize(value).with_context(|| {
                            format!(
                                "out of range for {key:?}, expected {} through {} {}",
                                range.min, range.max, range.unit
                            )
                        })? as f32)
                    } else {
                        let spec = specs.get(&target.address).context("unknown H90 field")?;
                        ensure!(
                            h90::effects::valid(spec, value),
                            "unsupported H90 value for {key:?}, check selector or range {} through {} {}",
                            spec.min,
                            spec.max,
                            spec.unit
                        );
                        Ok(value as f32)
                    }
                };
                let (base, now, want) = (
                    normalize(target.base)?,
                    normalize(actual.base)?,
                    normalize(target.value)?,
                );
                let status = if now == want {
                    if base == want {
                        plan.unchanged += 1;
                        continue;
                    }
                    Status::AlreadyApplied
                } else if base == want {
                    Status::PreserveManual
                } else if base == now {
                    Status::Change
                } else {
                    plan.conflicts += 1;
                    Status::Conflict
                };
                plan.differences.push(Difference {
                    device,
                    setting: target.clone(),
                    observed: actual.base,
                    status,
                });
            }
        }
        Ok(plan)
    }

    pub fn render_h90(&self, source: &[u8], expected_id: &str) -> Result<Vec<u8>> {
        ensure!(self.qc.is_none(), "render requires a standalone H90 plan");
        let rig = Rig::inspect(None, Some(source))?;
        self.stage(&rig, expected_id)?.into_h90()
    }

    pub(crate) fn h90_candidate(
        &self,
        source: &[u8],
        changes: BTreeMap<String, f64>,
    ) -> Result<Vec<u8>> {
        if self.h90.as_ref().and_then(|s| s.layout) == Some(Layout::RoomV3) {
            let room = changes
                .into_iter()
                .map(|(addr, value)| {
                    Ok((
                        addr.strip_prefix("A.")
                            .context("expected side A")?
                            .to_owned(),
                        value,
                    ))
                })
                .collect::<Result<BTreeMap<_, _>>>()?;
            h90::edit::render(source, &room)
        } else {
            h90::effects::render(source, &changes)
        }
    }
}
