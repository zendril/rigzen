//! Reviewed model semantics for a specific firmware. The target catalog
//! must agree independently. Neither a rig definition nor a catalog returned
//! by a device can grant a new operation.
use super::catalog::{Range, Scale};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialOrd, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Role {
    Cell,
    Input,
    Output,
    Splitter,
    CombinedSplitter,
    Mixer,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SwitchEdit {
    Shared,
    SharedAndScenes,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LiveEdit {
    Scene,
    Both,
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Condition {
    pub key: &'static str,
    pub control: usize,
    pub step: Option<usize>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Domain {
    Continuous {
        min: f64,
        max: f64,
        skew: f64,
        unit: &'static str,
        /// Display positions do not impose a step on numeric entry.
        steps: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        step_size: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        linear_points: Option<Vec<[f64; 2]>>,
        catalog_bounds: Option<[&'static str; 2]>,
        live_edit: Option<LiveEdit>,
        #[serde(default)]
        extended: bool,
    },
    Switch {
        labels: Option<&'static str>,
        source_edit: Option<SwitchEdit>,
    },
    Selector {
        choices: Vec<&'static str>,
        #[serde(default)]
        base: usize,
        /// Display unit for the choice labels. This does not enable numeric edits.
        #[serde(skip_serializing_if = "Option::is_none")]
        unit: Option<&'static str>,
    },
    Mic,
    Native {
        reason: &'static str,
        unverified_display: Option<Value>,
        #[serde(default)]
        empty_string: bool,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Control {
    pub name: &'static str,
    pub domain: Domain,
    pub condition: Option<Condition>,
    pub alias: Option<[&'static str; 2]>,
    #[serde(default)]
    pub build: bool,
    /// A shared mode switch in a standalone tone. The protected checksum
    /// of older complete sources must not change when this is enabled.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tone_gate: bool,
    /// Exact normalized mic level in a protected source. No displayed
    /// range, live edit or scene assignment is inferred from this flag.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub replay_shared_level: bool,
    /// Exact shared native pitch. No quantization or pitch editor implied.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub replay_shared_pitch: bool,
}

fn symbol(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

// Display hints remain opaque to the encoder. Keep their historical JSON
// shape while rejecting commands, nested documents and unknown fields.
fn display_hint(value: &Value) -> bool {
    let Some(fields) = value.as_object() else {
        return false;
    };
    fields.contains_key("min")
        && fields.contains_key("max")
        && fields.contains_key("unit")
        && fields.iter().all(|(name, v)| match name.as_str() {
            "min" | "max" => v.is_number() || v.as_str().is_some_and(symbol),
            "skew" => v.as_f64().is_some_and(|n| n > 0.) || v.as_str().is_some_and(symbol),
            "steps" => v
                .as_u64()
                .is_some_and(|n| (2..=u64::from(u32::MAX)).contains(&n)),
            "integer_display" => v.is_boolean(),
            "unit" | "min_label" => v.is_string(),
            _ => false,
        })
}

impl Control {
    pub fn replay_shared(&self) -> bool {
        self.replay_shared_level || self.replay_shared_pitch
    }
    pub fn range(&self) -> Option<Scale<'_>> {
        let Domain::Continuous {
            min,
            max,
            skew,
            unit,
            step_size,
            ref linear_points,
            ..
        } = self.domain
        else {
            return None;
        };
        Some(Scale {
            name: self.name,
            unit,
            min,
            max,
            skew,
            step_size,
            linear_points: linear_points.as_deref(),
        })
    }
    pub fn live(&self, scene: bool) -> bool {
        matches!(self.domain,Domain::Continuous{live_edit:Some(allow),..} if allow==LiveEdit::Both||scene)
    }
    pub fn switch_edit(&self, scene: bool) -> bool {
        matches!(self.domain,Domain::Switch{source_edit:Some(allow),..} if !scene||allow==SwitchEdit::SharedAndScenes)
    }
    fn validate(
        &self,
        fields: &[Control],
        i: usize,
        role: Role,
        constants: &Constants,
    ) -> Result<()> {
        ensure!(!self.name.trim().is_empty(), "empty control name");
        let cell = role == Role::Cell;
        ensure!(
            !self.build
                || (!matches!(role, Role::Splitter | Role::CombinedSplitter)
                    && matches!(
                        self.domain,
                        Domain::Continuous { .. } | Domain::Switch { .. }
                    )),
            "unsupported build control"
        );
        if self.tone_gate {
            ensure!(
                cell && self.build
                    && self.condition.is_none()
                    && matches!(
                        self.domain,
                        Domain::Switch {
                            source_edit: None,
                            ..
                        }
                    )
                    && fields.iter().any(|p| p.build
                        && p.range().is_some()
                        && p.condition
                            .as_ref()
                            .is_some_and(|rule| rule.control == i && rule.step.is_none())),
                "a tone gate must control a supported numeric field"
            );
        }
        if self.replay_shared_pitch {
            ensure!(
                cell && !self.build
                    && self.condition.is_none()
                    && matches!(
                        self.domain,
                        Domain::Native {
                            reason: "unverified_quantization",
                            empty_string: false,
                            ..
                        }
                    )
                    && fields.len() == 3
                    && fields[0].name == "MIX"
                    && fields[0].range().is_some()
                    && matches!((i, self.name), (1, "PITCH COARSE") | (2, "PITCH FINE")),
                "expected a protected pitch parameter"
            );
        }
        if self.replay_shared_level {
            ensure!(
                cell && !self.build
                    && self.name == "LEVEL"
                    && matches!(
                        self.domain,
                        Domain::Native {
                            reason: "unverified_cab_level_limits",
                            empty_string: false,
                            ..
                        }
                    )
                    && self.condition.is_none()
                    && i.checked_sub(1)
                        .and_then(|j| fields.get(j))
                        .is_some_and(|c| matches!(c.domain, Domain::Mic))
                    && fields
                        .get(i + 1)
                        .is_some_and(|c| matches!(c.name, "BALANCE" | "PAN") && c.range().is_some())
                    && matches!(i, 2 | 10),
                "expected a protected cabinet mic level"
            );
        }
        match &self.domain {
            Domain::Continuous {
                steps,
                catalog_bounds,
                live_edit,
                ..
            } => {
                let r = self.range().context("missing QC control scale")?;
                ensure!(
                    r.valid() && steps.is_none_or(|s| s > 1),
                    "invalid display scale"
                );
                ensure!(
                    live_edit.is_none() || (cell && self.build),
                    "invalid live edit"
                );
                if let Some([a, b]) = catalog_bounds {
                    ensure!(
                        constants.get(a) == Some(&(Some(r.unit), r.min))
                            && constants.get(b) == Some(&(Some(r.unit), r.max)),
                        "invalid catalog bounds"
                    );
                }
            }
            Domain::Switch {
                labels,
                source_edit,
            } => {
                ensure!(source_edit.is_none() || cell, "invalid source switch");
                if let Some(s) = labels {
                    let (a, b) = s.split_once(',').context("invalid switch labels")?;
                    ensure!(
                        !a.is_empty() && !b.is_empty() && a != b && !b.contains(','),
                        "invalid switch pair"
                    );
                }
            }
            Domain::Selector {
                choices,
                base,
                unit,
            } => {
                ensure!(
                    (2..=256).contains(&choices.len())
                        && *base <= 256
                        && unit.is_none_or(|u| !u.is_empty() && u.trim() == u)
                        && choices.iter().all(|s| !s.is_empty() && !s.contains(','))
                        && choices.iter().collect::<BTreeSet<_>>().len() == choices.len(),
                    "invalid selector"
                );
            }
            Domain::Native {
                reason,
                unverified_display,
                empty_string,
            } => {
                ensure!(
                    !reason.is_empty()
                        && unverified_display.as_ref().is_none_or(display_hint)
                        && (!empty_string || *reason == "asset_reference"),
                    "invalid protected control"
                );
            }
            Domain::Mic => ensure!(cell, "unexpected microphone selector"),
        }
        if let Some([alias, kind]) = self.alias {
            ensure!(!alias.is_empty() && !kind.is_empty(), "empty catalog alias");
        }
        if let Some(c) = &self.condition {
            ensure!(
                c.control != i && matches!(c.key, "toggleOn" | "toggleOff"),
                "invalid QC condition"
            );
            let trigger = fields
                .get(c.control)
                .context("QC condition points outside layout")?;
            ensure!(
                trigger.condition.is_none(),
                "nested QC conditions are unsupported"
            );
            if self.build {
                ensure!(
                    cell && self.range().is_some() && trigger.tone_gate && c.step.is_none(),
                    "conditional editing needs a reviewed shared switch"
                );
            }
            match (&trigger.domain, c.step) {
                (Domain::Switch { .. }, None) => {}
                (Domain::Selector { choices, .. }, Some(n)) if n < choices.len() => {}
                _ => anyhow::bail!("incompatible QC condition target"),
            }
        }
        Ok(())
    }
}

/// Successful operation types on Windows with the registry firmware.
/// Historical observations only. Never consult these to authorize an edit.
#[derive(Default, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Readback {
    pub insert: bool,
    pub shared: Vec<usize>,
    pub scene: Vec<usize>,
    pub assign: Vec<usize>,
    pub shared_bypass: bool,
    pub scene_bypass: bool,
    pub primary_latch: bool,
    /// Observed pair in channel order. A single point per field, not a range.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mic_panel_db: Option<[i8; 2]>,
}
impl Readback {
    fn validate(&self, model: &Model, fields: &[Control]) -> Result<()> {
        ensure!(
            model.role == Role::Cell
                || !(self.insert || self.shared_bypass || self.scene_bypass || self.primary_latch),
            "invalid lane readback claim"
        );
        ensure!(
            !self.scene_bypass || model.bypass_index.is_some(),
            "unknown scene bypass readback"
        );
        if let Some(pair) = self.mic_panel_db {
            ensure!(
                [2, 10].iter().all(|i| self.shared.contains(i)
                    && fields.get(*i).is_some_and(|c| c.replay_shared_level))
                    && pair.iter().all(|v| (-40..=6).contains(v)),
                "invalid microphone display observation"
            );
        }
        for (items, shared) in [
            (&self.shared, true),
            (&self.scene, false),
            (&self.assign, false),
        ] {
            ensure!(
                items.windows(2).all(|w| w[0] < w[1])
                    && items.iter().all(|&i| fields
                        .get(i)
                        .is_some_and(|c| c.build || (shared && c.replay_shared()))),
                "unreviewed QC readback position"
            )
        }
        Ok(())
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Model {
    pub id: u32,
    pub name: &'static str,
    pub role: Role,
    layout: u32,
    #[serde(default)]
    pub legacy: bool,
    pub bypass_index: Option<usize>,
    // Working permissions are independent of historical observations.
    // A factory menu is always supplied for this exact model and channel.
    #[serde(default, skip_serializing)]
    pub tone_mic_menu: bool,
    // New dB scopes default to exact preview approval for each revision.
    #[serde(default, skip_serializing)]
    pub tone_mic_session: bool,
    #[serde(default, skip_serializing)]
    pub tone_mic_db: Option<[i8; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub readback: Option<Readback>,
    // Requests for a verified-copy edit only. These cannot add a live
    // binding to the registry, insertion rules or a verification trial.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub direct_trials: Vec<DirectTrial>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DirectTrial {
    pub index: usize,
    pub scene: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'static"))]
struct Layout {
    id: u32,
    controls: Vec<Control>,
}

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Tempo {
    pub id: u32,
    pub fields: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Constant {
    name: &'static str,
    unit: Option<&'static str>,
    value: f64,
}

type Constants = BTreeMap<&'static str, (Option<&'static str>, f64)>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Book {
    version: u8,
    firmware: &'static str,
    constants: Vec<Constant>,
    tempo: Tempo,
    models: Vec<Model>,
    layouts: Vec<Layout>,
}

pub(crate) struct Registry {
    pub version: u8,
    pub firmware: &'static str,
    pub tempo: Tempo,
    constants: Constants,
    models: BTreeMap<u32, Model>,
    layouts: BTreeMap<u32, Vec<Control>>,
    roles: BTreeMap<Role, u32>,
}

impl Book {
    fn validate(self) -> Result<Registry> {
        ensure!(
            self.version == 1
                && self.firmware == crate::firmware::COROS
                && self.tempo.id > 0
                && self.tempo.fields > 1,
            "unsupported QC registry version or profile"
        );
        let mut constants = BTreeMap::new();
        for c in self.constants {
            ensure!(
                symbol(c.name)
                    && c.value.is_finite()
                    && c.unit.is_none_or(|u| !u.trim().is_empty())
                    && constants.insert(c.name, (c.unit, c.value)).is_none(),
                "invalid or repeated QC constant"
            );
        }
        ensure!(
            constants.get("LIN_SKEW") == Some(&(None, 1.)),
            "invalid linear skew"
        );
        let mut layouts = BTreeMap::new();
        for item in self.layouts {
            ensure!(
                item.id != 0
                    && (1..=255).contains(&item.controls.len())
                    && layouts.insert(item.id, item.controls).is_none(),
                "invalid or repeated QC layout"
            );
        }
        let mut models = BTreeMap::new();
        let mut roles = BTreeMap::new();
        let mut used = BTreeSet::new();
        for m in self.models {
            ensure!(
                m.id > 0 && m.id != self.tempo.id && !m.name.trim().is_empty(),
                "invalid QC model"
            );
            let fields = layouts.get(&m.layout).context("missing QC layout")?;
            used.insert(m.layout);
            if m.role != Role::Cell {
                ensure!(
                    roles.insert(m.role, m.id).is_none(),
                    "repeated QC lane role"
                );
            }
            if let Some(index) = m.bypass_index {
                ensure!(
                    m.role == Role::Cell && index == fields.len() + 1,
                    "invalid bypass address"
                );
            }
            for (i, c) in fields.iter().enumerate() {
                ensure!(
                    !c.replay_shared_level || matches!(m.layout, 12025 | 12079 | 32078),
                    "unreviewed QC microphone layout"
                );
                ensure!(
                    !c.replay_shared_pitch || m.layout == 18001,
                    "unreviewed QC pitch layout"
                );
                c.validate(fields, i, m.role, &constants)
                    .with_context(|| format!("QC model {} field {i}", m.id))?;
            }
            ensure!(
                !m.tone_mic_session || m.tone_mic_db.is_some(),
                "session microphone approval needs a working interval"
            );
            if m.tone_mic_menu || m.tone_mic_db.is_some() {
                ensure!(
                    m.role == Role::Cell
                        && matches!(m.layout, 12025 | 12079 | 32078)
                        && [1, 9].into_iter().all(|i| {
                            fields.get(i).is_some_and(|s| {
                                matches!(s.domain, Domain::Mic)
                                    && s.name == "IR SELECTOR"
                                    && s.condition.is_none()
                                    && !s.build
                            }) && fields.get(i + 1).is_some_and(|c| c.replay_shared_level)
                                && fields.get(i + 2).is_some_and(|c| {
                                    c.name == if m.layout == 32078 { "BALANCE" } else { "PAN" }
                                })
                        }),
                    "invalid cabinet channel layout"
                );
            }
            if let Some([lo, hi]) = m.tone_mic_db {
                let bound = |token| match constants.get(token) {
                    Some((Some("dB"), value)) => Ok(*value),
                    _ => anyhow::bail!("missing QC mic level bound"),
                };
                ensure!(
                    bound("MIN_CABSIM_DB")? <= f64::from(lo)
                        && -6 <= lo
                        && lo < hi
                        && hi <= 0
                        && f64::from(hi) <= bound("MAX_CABSIM_DB")?,
                    "invalid shared cabinet mic level scope"
                );
            }
            let mut trials = BTreeSet::new();
            for trial in &m.direct_trials {
                ensure!(
                    m.role == Role::Cell
                        && m.id != 16005
                        && trials.insert((trial.index, trial.scene))
                        && fields.get(trial.index).is_some_and(|c| c.build
                            && c.condition.is_none()
                            && !c.live(trial.scene)
                            && c.range().is_some()),
                    "expected a distinct new QC scalar request on a registered control"
                );
            }
            if let Some(r) = &m.readback {
                r.validate(&m, fields)?;
            }
            ensure!(models.insert(m.id, m).is_none(), "duplicate QC model");
        }
        ensure!(
            roles.len() == 5 && used.len() == layouts.len() && models.len() > roles.len(),
            "missing QC lane or unused layout"
        );
        Ok(Registry {
            version: self.version,
            firmware: self.firmware,
            constants,
            tempo: self.tempo,
            models,
            layouts,
            roles,
        })
    }
}

impl Registry {
    pub(super) fn parse(json: &'static str) -> Result<Self> {
        serde_json::from_str::<Book>(json)
            .context("invalid QC model declarations")?
            .validate()
    }

    pub(super) fn fields(&self, id: u32) -> Option<&[Control]> {
        self.layouts
            .get(&self.models.get(&id)?.layout)
            .map(Vec::as_slice)
    }

    // A missing registration would silently fall back to generated controls.
    // Retain each original role and check grants by model and field, even
    // when several models share a layout. New models start read-only.
    pub(super) fn check_profile(
        &self,
        reviewed: &Self,
        rules: &super::profile::Rules,
    ) -> Result<()> {
        for (&layout, fields) in &self.layouts {
            let mut keys = BTreeSet::new();
            ensure!(
                (0..=fields.len()).all(|i| keys.insert(rules.setting_key(fields, i))),
                "ambiguous QC control key in layout {layout}"
            );
        }
        ensure!(
            self.tempo == reviewed.tempo
                && self.roles == reviewed.roles
                && reviewed
                    .models
                    .keys()
                    .all(|id| self.models.contains_key(id)),
            "missing QC registration or changed lane or tempo layout"
        );
        for (&id, m) in &self.models {
            let old = reviewed.models.get(&id);
            ensure!(
                m.bypass_index
                    .is_none_or(|index| old.and_then(|r| r.bypass_index) == Some(index))
                    && (!m.tone_mic_menu || old.is_some_and(|r| r.tone_mic_menu))
                    && (!m.tone_mic_session || old.is_some_and(|r| r.tone_mic_session))
                    && m.tone_mic_db.is_none_or(|[lo, hi]| old
                        .and_then(|r| r.tone_mic_db)
                        .is_some_and(|[min, max]| min <= lo && hi <= max))
                    && m.readback
                        .as_ref()
                        .is_none_or(|r| old.and_then(|m| m.readback.as_ref()) == Some(r)),
                "unreviewed QC model permissions or readbacks for {id}"
            );
            let previous = reviewed.fields(id);
            let fields = self.fields(id).context("missing QC layout")?;
            for (i, c) in fields.iter().enumerate() {
                let original = previous.and_then(|f| f.get(i));
                if !c.build
                    && !c.replay_shared()
                    && !c.switch_edit(false)
                    && !matches!(c.domain, Domain::Mic)
                {
                    continue;
                }
                ensure!(
                    original.is_some_and(|r| {
                        std::mem::discriminant(&c.domain) == std::mem::discriminant(&r.domain)
                            && c.condition == r.condition
                            && c.range().is_none_or(|new| {
                                r.range()
                                    .is_some_and(|old| new.min >= old.min && new.max <= old.max)
                            })
                            && (!c.build || r.build)
                            && (!c.tone_gate || r.tone_gate)
                            && (!c.replay_shared_level || r.replay_shared_level)
                            && (!c.replay_shared_pitch || r.replay_shared_pitch)
                            && [false, true].into_iter().all(|scene| {
                                (!c.live(scene) || r.live(scene))
                                    && (!c.switch_edit(scene) || r.switch_edit(scene))
                            })
                    }),
                    "unreviewed QC operation on model {id} field {i}"
                );
            }
        }
        Ok(())
    }
}

pub(crate) static BOOK: LazyLock<Registry> = LazyLock::new(|| {
    Registry::parse(crate::device_profile::section("qc", "models"))
        .expect("validated QC model declarations")
});

/// Resolve only symbols with reviewed values for this exact firmware.
/// Unknown bounds and curves remain protected.
pub(crate) fn constant(firmware: &str, token: &str) -> Option<f64> {
    if firmware != BOOK.firmware {
        return None;
    }
    Some(BOOK.constants.get(token)?.1)
}

pub(crate) fn all() -> impl Iterator<Item = &'static Model> {
    BOOK.models.values()
}
pub(crate) fn model(id: u32) -> Option<&'static Model> {
    BOOK.models.get(&id)
}
pub(crate) fn lane(role: Role) -> u32 {
    BOOK.roles[&role]
}
pub(crate) fn fields(id: u32) -> Option<&'static [Control]> {
    BOOK.fields(id)
}
pub(crate) fn control(id: u32, index: usize) -> Option<&'static Control> {
    fields(id)?.get(index)
}
/// Full conversion scale for the two native microphone controls. Working
/// tone permissions are narrower and checked against the actual catalog.
pub(crate) fn mic_level(id: u32, index: usize) -> Option<Range> {
    let m = model(id)?;
    if BOOK.firmware != crate::firmware::COROS
        || !matches!(m.layout, 12025 | 12079 | 32078)
        || !matches!(index, 2 | 10)
    {
        return None;
    }
    let c = control(id, index)?;
    let Domain::Native {
        unverified_display: Some(d),
        ..
    } = &c.domain
    else {
        return None;
    };
    // Registry validation also checks neighboring mic, pan/balance, role,
    // scope and the absence of a build permission.
    (c.replay_shared_level
        && d["unit"] == "dB"
        && d["min"] == "MIN_CABSIM_DB"
        && d["max"] == "MAX_CABSIM_DB"
        && d["skew"] == 4.9594844)
        .then_some(Range {
            name: c.name,
            unit: "dB",
            min: constant(BOOK.firmware, "MIN_CABSIM_DB")?,
            max: constant(BOOK.firmware, "MAX_CABSIM_DB")?,
            skew: 4.9594844,
            step_size: None,
            linear_points: None,
        })
}

pub(crate) fn factory_cabinet(id: u32) -> bool {
    model(id).is_some_and(|m| m.tone_mic_menu)
        && [2, 10].into_iter().all(|i| mic_level(id, i).is_some())
}

pub(crate) fn bypass(id: u32) -> Option<usize> {
    model(id)?.bypass_index
}

/// A registered switch needs both assignment and per-scene value evidence.
/// The catalog editor checks the current device's switch trial separately.
pub(crate) fn scene_switch(id: u32, index: usize) -> bool {
    control(id, index)
        .is_some_and(|c| c.build && c.condition.is_none() && !c.tone_gate && c.switch_edit(true))
        && model(id)
            .and_then(|m| m.readback.as_ref())
            .is_some_and(|r| r.assign.contains(&index) && r.scene.contains(&index))
}

pub(super) fn registry() -> Value {
    use serde_json::json;
    json!({"format":"rigzen.qc-models","version":BOOK.version,"firmware":BOOK.firmware,
    "models":BOOK.models.values().map(|m|json!({"model":m,"controls":fields(m.id)})).collect::<Vec<_>>(),
    "tempo":{"id":BOOK.tempo.id,"fields":BOOK.tempo.fields},"device_write_allowed":false})
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn numeric_entry_rules_come_from_the_declared_domain() -> Result<()> {
        let controls: Vec<Control> = serde_json::from_str(
            r#"[
            {"name":"LEVEL","build":true,"domain":{"kind":"continuous","min":-12,"max":12,
                "skew":1,"unit":"dB","linear_points":[[-12,0],[0,0.25],[12,1]],"step_size":0.5}},
            {"name":"TIME","build":true,"domain":{"kind":"continuous","min":7,"max":6000,
                "skew":0.6,"unit":"ms","steps":1001}}
        ]"#,
        )?;
        for (i, c) in controls.iter().enumerate() {
            c.validate(&controls, i, Role::Cell, &BOOK.constants)?;
            assert!(!c.live(false) && !c.live(true));
        }
        let level = controls[0].range().unwrap();
        assert_eq!(level.normalize(6.), Some(0.625));
        assert_eq!(level.display(0.625), Some(6.));
        assert!(level.accepts(-6.5, "dB"));
        assert!(!level.accepts(-6.25, "dB"));
        let time = controls[1].range().unwrap();
        assert!(time.accepts(300., "ms"));
        assert!(!time.accepts(300., "s"));
        Ok(())
    }

    #[test]
    fn structural_errors_and_unsafe_transport_expansions_fail_closed() {
        let reject = |mutate: fn(&mut Value)| {
            let mut v: Value = serde_json::from_str(include_str!("models.json")).unwrap();
            mutate(&mut v);
            let raw = Box::leak(v.to_string().into_boxed_str());
            assert!(
                serde_json::from_str::<Book>(raw)
                    .map_err(anyhow::Error::from)
                    .and_then(Book::validate)
                    .is_err()
            );
        };
        reject(|v| v["version"] = json!(0));
        reject(|v| v["firmware"] = json!("4.2.0"));
        reject(|v| v["constants"][0]["value"] = json!(2));
        reject(|v| v["constants"][1]["name"] = json!("MAX_MIXER_DB"));
        reject(|v| v["constants"][1]["unit"] = json!("Hz"));
        reject(|v| v["constants"][2]["value"] = json!(9));
        reject(|v| v["models"][0]["id"] = v["models"][1]["id"].clone());
        reject(|v| v["models"][0]["layout"] = json!(0));
        reject(|v| v["models"][0]["role"] = json!("mixer"));
        reject(|v| v["models"][0]["bypass_index"] = json!(1));
        reject(|v| v["layouts"][0]["controls"][0]["domain"]["min"] = json!(100));
        reject(|v| v["layouts"][0]["controls"][0]["domain"]["skew"] = json!(0));
        reject(|v| v["layouts"][0]["controls"][0]["domain"]["step_size"] = json!(-1));
        reject(|v| v["layouts"][0]["controls"][0]["domain"]["steps"] = json!(1));
        reject(|v| v["layouts"][0]["controls"][0]["domain"]["linear_points"] = json!([]));
        reject(|v| {
            v["layouts"][0]["controls"][0]["domain"]["catalog_bounds"] = json!(["LOW", "HIGH"])
        });
        reject(|v| {
            v["layouts"][0]["controls"][0]["condition"] = json!({"key":"toggleOn","control":1})
        });
        reject(|v| {
            v["layouts"][0]["controls"][0]["domain"] =
                json!({"kind":"selector","choices":["A","A"]})
        });
        reject(|v| {
            v["layouts"][0]["controls"][0]["domain"] = json!({"kind":"native","reason":"unknown"})
        });
        reject(|v| v["layouts"][0]["controls"][0]["packet"] = json!("override"));
        reject(|v| v["models"][0]["readback"] = json!({"shared":[999]}));
        reject(|v| v["models"][0]["tone_mic_menu"] = json!(true));
        reject(|v| v["models"][0]["tone_mic_session"] = json!(true));
        reject(|v| v["models"][0]["readback"] = json!({"mic_panel_db":[-5,-2]}));
        reject(|v| {
            let stereo = v["models"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|m| m["id"] == 32078)
                .unwrap();
            stereo["tone_mic_db"] = json!([-6, 1]);
        });
        reject(|v| {
            let stereo = v["layouts"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|m| m["id"] == 32078)
                .unwrap();
            stereo["controls"][11]["name"] = json!("PAN");
        });
        reject(|v| v["models"][0]["tone_mic_db"] = json!([-6, 7]));
        reject(|v| v["models"][0]["tone_mic_db"] = json!([-6, 0]));
        reject(|v| v["layouts"][0]["controls"][0]["replay_shared_level"] = json!(true));
        reject(|v| v["layouts"][0]["controls"][1]["replay_shared_pitch"] = json!(true));
    }

    #[test]
    fn separate_display_support_builder_access_and_legacy_projection() {
        use crate::qc::catalog::{original_range, range};
        for m in BOOK.models.values() {
            let controls = fields(m.id).unwrap();
            assert!(control(m.id, controls.len()).is_none());
            for (i, c) in controls.iter().enumerate() {
                if let Some(r) = range(m.id, i) {
                    for f in [0f32, 0.2, 0.5, 0.99, 1.] {
                        let shown = r.display(f.into()).unwrap();
                        let raw = r.normalize(shown).unwrap();
                        assert_eq!(raw as f32, f, "{}.{}", m.id, i);
                    }
                }
                if !c.build {
                    assert!(!c.live(false) && !c.live(true));
                }
            }
        }
        assert!(original_range(1139, 10).is_none());
        assert!(original_range(12025, 3).is_none());
        assert!(original_range(12033, 3).is_some());
        assert!(range(1139, 10).is_some());
        assert_eq!(range(32078, 3).unwrap().name, "BALANCE");
        assert_eq!(range(12079, 3).unwrap().name, "PAN");
        for id in [12079, 32078] {
            assert!(!control(id, 1).unwrap().build);
            assert!(range(id, 2).is_none());
        }
        assert!(range(24003, 5).is_none());
        assert!(!control(24003, 5).unwrap().build);
        assert!(control(16005, 0).unwrap().live(true));
        assert!(!control(16005, 0).unwrap().live(false));
        assert_eq!(bypass(46), Some(5));
        assert!(bypass(45).is_none());
        assert!(fields(u32::MAX).is_none());
    }
}
