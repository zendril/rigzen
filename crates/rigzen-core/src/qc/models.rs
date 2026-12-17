//! Reviewed model semantics for a specific firmware. The target catalog
//! must agree independently. Neither a rig definition nor a catalog returned
//! by a device can grant a new operation.
use super::catalog::Range;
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

#[derive(Serialize, Deserialize)]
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
        steps: Option<u32>,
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
impl Control {
    pub fn replay_shared(&self) -> bool {
        self.replay_shared_level || self.replay_shared_pitch
    }
    pub fn range(&self) -> Option<Range> {
        let Domain::Continuous {
            min,
            max,
            skew,
            unit,
            ..
        } = self.domain
        else {
            return None;
        };
        Some(Range {
            name: self.name,
            unit,
            min,
            max,
            skew,
        })
    }
    pub fn live(&self, scene: bool) -> bool {
        matches!(self.domain,Domain::Continuous{live_edit:Some(allow),..} if allow==LiveEdit::Both||scene)
    }
    pub fn switch_edit(&self, scene: bool) -> bool {
        matches!(self.domain,Domain::Switch{source_edit:Some(allow),..} if !scene||allow==SwitchEdit::SharedAndScenes)
    }
    fn validate(&self, fields: &[Control], i: usize, role: Role) -> Result<()> {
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
                min,
                max,
                skew,
                unit,
                steps,
                catalog_bounds,
                live_edit,
                ..
            } => {
                ensure!(
                    min.is_finite()
                        && max.is_finite()
                        && min < max
                        && skew.is_finite()
                        && *skew > 0.
                        && !unit.is_empty()
                        && steps.is_none_or(|s| s > 1),
                    "invalid display scale"
                );
                ensure!(
                    live_edit.is_none() || (cell && self.build),
                    "invalid live edit"
                );
                if let Some([a, b]) = catalog_bounds {
                    ensure!(
                        !a.is_empty() && !b.is_empty() && a != b,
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
            Domain::Selector { choices, base } => {
                ensure!(
                    (2..=256).contains(&choices.len())
                        && *base <= 256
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
                        && unverified_display.as_ref().is_none_or(Value::is_object)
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
#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Readback {
    pub insert: bool,
    pub shared: Vec<usize>,
    pub scene: Vec<usize>,
    pub assign: Vec<usize>,
    pub shared_bypass: bool,
    pub scene_bypass: bool,
    pub primary_latch: bool,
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
    // Shared working levels in the auditioned interval only. Independent
    // of native replay rights and of the historical readback report.
    #[serde(default, skip_serializing)]
    pub tone_mic_db: Option<[i8; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub readback: Option<Readback>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'static"))]
struct Layout {
    id: u32,
    controls: Vec<Control>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Tempo {
    pub id: u32,
    pub fields: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Book {
    version: u8,
    firmware: &'static str,
    tempo: Tempo,
    models: Vec<Model>,
    layouts: Vec<Layout>,
}

pub(crate) struct Registry {
    pub version: u8,
    pub firmware: &'static str,
    pub tempo: Tempo,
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
                c.validate(fields, i, m.role)
                    .with_context(|| format!("QC model {} field {i}", m.id))?;
            }
            if let Some([lo, hi]) = m.tone_mic_db {
                ensure!(
                    m.role == Role::Cell
                        && matches!(m.layout, 12025 | 12079 | 32078)
                        && -40 <= lo
                        && lo < hi
                        && hi <= 6
                        && [2, 10]
                            .into_iter()
                            .all(|i| fields.get(i).is_some_and(|c| c.replay_shared_level)),
                    "invalid shared cabinet mic level scope"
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
            tempo: self.tempo,
            models,
            layouts,
            roles,
        })
    }
}

pub(crate) static BOOK: LazyLock<Registry> = LazyLock::new(|| {
    let b: Book = serde_json::from_str(include_str!("models.json")).expect("embedded QC registry");
    b.validate().expect("invalid QC registry")
});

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
    Some(&BOOK.layouts[&model(id)?.layout])
}
pub(crate) fn control(id: u32, index: usize) -> Option<&'static Control> {
    fields(id)?.get(index)
}
/// Full conversion scale for the two native microphone controls. Working
/// tone permissions are narrower and checked against the actual catalog.
pub(crate) fn mic_level(id: u32, index: usize) -> Option<Range> {
    let m = model(id)?;
    if BOOK.firmware != "4.1.0"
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
            min: -40.,
            max: 6.,
            skew: 4.9594844,
        })
}

pub(crate) fn mono_cabinet(id: u32) -> bool {
    model(id).is_some_and(|m| matches!(m.layout, 12025 | 12079))
}

pub(crate) fn bypass(id: u32) -> Option<usize> {
    model(id)?.bypass_index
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
        reject(|v| v["models"][0]["id"] = v["models"][1]["id"].clone());
        reject(|v| v["models"][0]["layout"] = json!(0));
        reject(|v| v["models"][0]["role"] = json!("mixer"));
        reject(|v| v["models"][0]["bypass_index"] = json!(1));
        reject(|v| v["layouts"][0]["controls"][0]["domain"]["min"] = json!(100));
        reject(|v| v["layouts"][0]["controls"][0]["domain"]["skew"] = json!(0));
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
