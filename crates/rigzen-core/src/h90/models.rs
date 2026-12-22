//! One reviewed description for decoding, comparisons, source mapping and
//! target binding. No user-supplied file can expand the transport allowlist.
use super::{
    Program,
    edit::Field,
    profile::{self, text},
};
#[path = "input.rs"]
mod input;
use crate::{firmware, recipe::Layout};
use anyhow::{Context, Result, ensure};
pub(super) use input::Entry as WorkingInput;
use serde::Deserialize;
use std::{collections::BTreeSet, sync::LazyLock};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Kind {
    HotSwitch,
    Expression,
    #[serde(rename = "midi_cc")]
    Midi,
}

/// Additional forms accepted by the typed variation editor. Existing
/// recipe permissions and protected YAML fingerprints stay independent.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Variation {
    ExpressionRange,
    MixRange,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Target {
    pub knob: u8,
    pub key: &'static str,
    pub kind: Kind,
    pub sides: Vec<char>,
    #[serde(default)]
    pub editable_cc: Vec<u8>,
    pub variation: Option<Variation>,
}

/// Standalone generation only. A saved property is not permission to send
/// the corresponding working parameter.
#[derive(Deserialize, serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum SettingDomain {
    Number {
        unit: &'static str,
        min: f64,
        max: f64,
        step: f64,
    },
    Boolean,
    Choice {
        choices: Vec<&'static str>,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Setting {
    pub key: &'static str,
    name: &'static str,
    program: Option<u32>,
    side: Option<u32>,
    pub domain: SettingDomain,
    pub default: serde_json::Value,
}

impl Setting {
    pub fn index(&self, program: bool) -> Option<u32> {
        if program { self.program } else { self.side }
    }

    pub fn encode(&self, value: &serde_json::Value) -> Result<super::source::PropertyValue> {
        use super::source::PropertyValue;
        Ok(match &self.domain {
            SettingDomain::Number {
                min,
                max,
                step,
                unit,
            } => {
                let n = value
                    .as_f64()
                    .with_context(|| format!("{} needs a number in {unit}", self.key))?;
                let ticks = n / step;
                ensure!(
                    (*min..=*max).contains(&n) && (ticks - ticks.round()).abs() < 1e-7,
                    "{} must be {min} to {max} {unit} in steps of {step}",
                    self.key
                );
                PropertyValue::Float(n as f32)
            }
            SettingDomain::Boolean => PropertyValue::Integer(u32::from(
                value
                    .as_bool()
                    .with_context(|| format!("{} must be true or false", self.key))?,
            )),
            SettingDomain::Choice { choices } => PropertyValue::Integer(
                choices
                    .iter()
                    .position(|s| value.as_str() == Some(*s))
                    .with_context(|| format!("{} needs one of {choices:?}", self.key))?
                    as u32,
            ),
        })
    }
}

/// The working transport is narrower than the saved control domain.
#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WorkingMix {
    pub side: char,
    pub control: &'static str,
    /// Text entry is reversible only for exact integers with explicit
    /// value and position fields. At zero the device can elide both.
    pub whole_percent: [u8; 2],
    /// Hardware observations, independent of the supported entry domain.
    pub verified_percent: Vec<u8>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Model {
    pub name: &'static str,
    pub product: &'static str,
    pub version: &'static str,
    pub code: u32,
    pub class: u8,
    pub custom_label: bool,
    pub control_references: Vec<&'static str>,
    pub edit_endpoints: bool,
    pub(super) working_mix_trial: Option<WorkingMix>,
    #[serde(default)]
    working_inputs: Vec<input::Rule>,
    /// Optional declared starting points for new programs only.
    #[serde(default)]
    pub initial: std::collections::BTreeMap<String, f64>,
    pub controls: Vec<Field>,
    pub(super) mappings: Vec<Target>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'static"))]
pub(crate) struct Shape {
    pub recipe: Layout,
    pub effects: [&'static str; 2],
    pub source_routing_edit: bool,
    pub create: Vec<&'static str>,
    /// Historical Windows observations, never used to grant operations.
    pub working_readback: Vec<&'static str>,
    pub creation_readback: Vec<&'static str>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Thru {
    pub name: &'static str,
    pub class: u8,
    pub code: u32,
    pub label: &'static str,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Book {
    version: u8,
    firmware: &'static str,
    pub thru: Thru,
    pub(super) settings: Vec<Setting>,
    pub algorithms: Vec<Model>,
    pub layouts: Vec<Shape>,
    /// Standalone, explicitly opted-in INIT trials, never ordinary layouts.
    pub(super) series_creation_trials: Vec<[&'static str; 2]>,
}

pub(crate) static BOOK: LazyLock<Book> = LazyLock::new(|| {
    let data: Book = profile::active("models");
    data.validate().expect("invalid H90 model data");
    data
});

/// Export reviewed display and assignment data for read-only model lookup.
pub(crate) fn registry() -> serde_json::Value {
    // Ensure the same typed validation has run even for a catalog-only query.
    LazyLock::force(&BOOK);
    profile::active("models")
}

impl Book {
    pub(super) fn validate(&self) -> Result<()> {
        ensure!(
            self.version == 1
                && self.firmware == firmware::H90
                && self.thru.code == 0
                && self.thru.name == "Thru"
                && text(self.thru.label)
                && !self.settings.is_empty()
                && !self.layouts.is_empty()
                && ["Room", "Spring", "Rotary"]
                    .iter()
                    .all(|n| self.named(n).is_some()),
            "unsupported H90 registry version"
        );
        let mut keys = BTreeSet::new();
        let mut properties = BTreeSet::new();
        for spec in &self.settings {
            ensure!(
                text(spec.key)
                    && keys.insert(spec.key)
                    && (spec.program.is_some() || spec.side.is_some()),
                "invalid H90 setting"
            );
            let kind = match &spec.domain {
                SettingDomain::Number {
                    unit,
                    min,
                    max,
                    step,
                } => {
                    ensure!(
                        text(unit)
                            && (*min as f32).is_finite()
                            && (*max as f32).is_finite()
                            && min < max
                            && step.is_finite()
                            && *step > 0.,
                        "invalid H90 setting scale"
                    );
                    1
                }
                SettingDomain::Boolean => 3,
                SettingDomain::Choice { choices } => {
                    ensure!(
                        !choices.is_empty()
                            && choices.iter().all(|v| text(v))
                            && choices.iter().collect::<BTreeSet<_>>().len() == choices.len(),
                        "invalid H90 setting choices"
                    );
                    3
                }
            };
            spec.encode(&spec.default)?;
            for program in [true, false] {
                if let Some(index) = spec.index(program) {
                    ensure!(
                        properties.insert((program, index))
                            && super::general::property_name(program, index)
                                == Some((spec.name, kind)),
                        "ambiguous H90 property or incompatible type for {}",
                        spec.key
                    );
                }
            }
        }
        let mut names = BTreeSet::from([self.thru.name]);
        let mut codes = BTreeSet::from([self.thru.code]);
        let mut products = BTreeSet::new();
        for m in &self.algorithms {
            ensure!(
                text(m.name)
                    && text(m.product)
                    && text(m.version)
                    && names.insert(m.name)
                    && codes.insert(m.code)
                    && products.insert(m.product),
                "ambiguous H90 algorithm"
            );
            let mut controls = BTreeSet::new();
            let mut labels = BTreeSet::new();
            ensure!(
                !m.controls.is_empty() && !m.mappings.is_empty(),
                "incomplete H90 descriptor"
            );
            for c in &m.controls {
                ensure!(
                    text(c.key)
                        && text(c.name)
                        && text(c.unit)
                        && controls.insert(c.key)
                        && labels.insert(c.name)
                        && (c.min as f32).is_finite()
                        && (c.max as f32).is_finite()
                        && c.min < c.max
                        && c.choices
                            .iter()
                            .all(|v| v.is_finite() && (c.min..=c.max).contains(v))
                        && c.choices.windows(2).all(|w| w[0] < w[1])
                        && c.labels.is_none_or(|[a, b]| c.integer
                            && c.min == 0.
                            && c.max == 1.
                            && c.choices.is_empty()
                            && !a.is_empty()
                            && !b.is_empty()
                            && a != b)
                        && c.working_switch.is_none_or(|[k, l]| c.integer
                            && c.min == 0.
                            && c.max == 1.
                            && !k.is_empty()
                            && !l.is_empty()),
                    "invalid H90 field in {}",
                    m.name
                );
            }
            ensure!(
                m.initial
                    .iter()
                    .all(|(key, v)| m.controls.iter().any(|f| f.key == key
                        && super::effects::valid(f, *v)
                        && super::effects::valid(f, f64::from(*v as f32)))),
                "unknown or invalid initial value in {}",
                m.name
            );
            if let Some(t) = &m.working_mix_trial {
                let f = &m.controls[0];
                ensure!(
                    m.version == "3"
                        && t.side == 'A'
                        && matches!(t.control, "mmix" | "mmis")
                        && f.name == "Mix"
                        && m.mappings.iter().any(|mapping| mapping.key == t.control
                            && mapping.kind == Kind::Midi
                            && mapping.knob == 10
                            && mapping.sides == ['A'])
                        && f.key == t.control
                        && f.unit == "%"
                        && f.min == 0.
                        && f.max == 100.
                        && !f.integer
                        && f.choices.is_empty()
                        && t.whole_percent == [1, 100]
                        && (t.verified_percent.is_empty()
                            || (m.name == "Room"
                                && m.product == "com.eventide.h9.room"
                                && t.control == "mmix"
                                && t.verified_percent.len() >= 2))
                        && t.verified_percent.windows(2).all(|w| w[0] < w[1])
                        && t.verified_percent
                            .iter()
                            .all(|n| (t.whole_percent[0]..=t.whole_percent[1]).contains(n)),
                    "unsupported H90 working Mix transport domain"
                );
            }
            m.check_inputs(self)?;
            let mut knobs = BTreeSet::new();
            let mut keys = BTreeSet::new();
            for t in &m.mappings {
                ensure!(
                    controls.contains(t.key)
                        && (1..=10).contains(&t.knob)
                        && knobs.insert(t.knob)
                        && keys.insert(t.key)
                        && ((t.kind == Kind::Midi) != t.editable_cc.is_empty())
                        && t.editable_cc.iter().all(|v| *v <= 127)
                        && t.editable_cc.windows(2).all(|w| w[0] < w[1])
                        && match t.variation {
                            Some(Variation::ExpressionRange) =>
                                t.kind == Kind::Expression && !m.edit_endpoints,
                            Some(Variation::MixRange) =>
                                t.kind == Kind::Midi && !m.edit_endpoints && t.sides == ['A'],
                            None => true,
                        }
                        && !t.sides.is_empty()
                        && t.sides.iter().all(|s| matches!(s, 'A' | 'B'))
                        && t.sides.iter().copied().collect::<BTreeSet<_>>().len() == t.sides.len(),
                    "ambiguous H90 assignment in {}",
                    m.name
                );
            }
        }
        let mut routes = BTreeSet::new();
        for layout in &self.layouts {
            ensure!(
                routes.insert(layout.effects)
                    && layout.effects
                        == match layout.recipe {
                            Layout::RoomV3 => ["Room", self.thru.name],
                            Layout::SpringV3 => ["Spring", self.thru.name],
                            Layout::RotarySpringV3 => ["Rotary", "Spring"],
                        }
                    && layout.effects.iter().all(|s| names.contains(s))
                    && layout
                        .create
                        .iter()
                        .all(|s| matches!(*s, "series" | "parallel")),
                "unknown or duplicate effect layout"
            );
            ensure!(
                layout
                    .working_readback
                    .iter()
                    .all(|s| matches!(*s, "series" | "parallel"))
                    && layout
                        .creation_readback
                        .iter()
                        .all(|s| layout.create.contains(s) && layout.working_readback.contains(s)),
                "unrecognized H90 route readback"
            );
            for (side, name) in ['A', 'B'].into_iter().zip(layout.effects) {
                if let Some(m) = self.named(name) {
                    ensure!(
                        m.mappings.iter().any(|t| t.sides.contains(&side)),
                        "no mapping profile on side {side}"
                    );
                }
            }
        }
        for pair in &self.series_creation_trials {
            ensure!(
                routes.insert(*pair)
                    && pair[0] != pair[1]
                    && pair.iter().enumerate().all(|(i, name)| self
                        .layouts
                        .iter()
                        .any(|s| s.effects[i] == *name && s.creation_readback.contains(&"series"))),
                "H90 series trial requires independent reviewed profiles on each side"
            );
        }
        Ok(())
    }

    /// A profile can withdraw an observation. Adding a Windows result or
    /// a trial permission requires independent review in the engine.
    pub(super) fn check_evidence(&self, reviewed: &Self) -> Result<()> {
        let same_effect = |name: &str| {
            if name == self.thru.name {
                return self.thru.label == reviewed.thru.label
                    && self.thru.class == reviewed.thru.class;
            }
            self.named(name)
                .zip(reviewed.named(name))
                .is_some_and(|(a, b)| {
                    (a.code, a.class, a.product, a.version)
                        == (b.code, b.class, b.product, b.version)
                })
        };
        for model in &self.algorithms {
            if let Some(t) = &model.working_mix_trial {
                let known = reviewed
                    .named(model.name)
                    .and_then(|m| m.working_mix_trial.as_ref())
                    .context("unreviewed H90 Mix trial")?;
                ensure!(
                    same_effect(model.name)
                        && (t.side, t.control, t.whole_percent)
                            == (known.side, known.control, known.whole_percent)
                        && t.verified_percent
                            .iter()
                            .all(|n| known.verified_percent.contains(n)),
                    "unreviewed H90 Mix trial or readback"
                );
            }
        }
        for shape in &self.layouts {
            let known = reviewed
                .layouts
                .iter()
                .find(|s| s.effects == shape.effects)
                .context("unreviewed H90 layout")?;
            let subset = |routes: &[&str], accepted: &[&str]| {
                routes.iter().all(|r| accepted.contains(r))
                    && routes.iter().collect::<BTreeSet<_>>().len() == routes.len()
            };
            ensure!(
                subset(&shape.working_readback, &known.working_readback)
                    && subset(&shape.creation_readback, &known.creation_readback)
                    && subset(&shape.create, &known.create)
                    && (!shape.source_routing_edit || known.source_routing_edit)
                    && (shape.working_readback.is_empty()
                        || shape.effects.into_iter().all(same_effect)),
                "unreviewed H90 layout permission or readback"
            );
        }
        ensure!(
            self.series_creation_trials
                .iter()
                .all(|pair| reviewed.series_creation_trials.contains(pair)),
            "unreviewed H90 series creation trial"
        );
        Ok(())
    }

    pub(super) fn series_trial(&self, codes: [u32; 2]) -> Option<[&'static str; 2]> {
        self.series_creation_trials.iter().copied().find(|pair| {
            pair.map(|name| self.named(name).map_or(self.thru.code, |m| m.code)) == codes
        })
    }

    pub(crate) fn code(&self, code: u32) -> Option<&Model> {
        self.algorithms.iter().find(|m| m.code == code)
    }
    pub(crate) fn named(&self, name: &str) -> Option<&Model> {
        self.algorithms.iter().find(|m| m.name == name)
    }
    pub(super) fn working_mix(&self, value: f64) -> bool {
        // All registered A Mix entries share the same text representation.
        self.algorithms
            .iter()
            .filter_map(|m| m.working_mix_trial.as_ref())
            .any(|t| {
                let [low, high] = t.whole_percent.map(f64::from);
                value.fract() == 0. && (low..=high).contains(&value)
            })
    }
    pub(crate) fn codes(&self) -> impl Iterator<Item = u32> + '_ {
        std::iter::once(self.thru.code).chain(self.algorithms.iter().map(|m| m.code))
    }
    pub(crate) fn layout(&self, codes: [u32; 2]) -> Option<&Shape> {
        self.layouts.iter().find(|s| {
            s.effects
                .map(|name| self.named(name).map_or(self.thru.code, |m| m.code))
                == codes
        })
    }

    pub(crate) fn program(&'static self, p: &Program) -> Option<&'static Shape> {
        self.layout(self.program_codes(p)?)
    }

    pub(super) fn program_codes(&self, p: &Program) -> Option<[u32; 2]> {
        let mut ids = [self.thru.code; 2];
        if p.algorithm_data.keys().any(|c| !matches!(c, 'A' | 'B')) {
            return None;
        }
        for (i, side) in ['A', 'B'].into_iter().enumerate() {
            let label = p.preset_labels.get(&side)?;
            if let Some(a) = p.algorithm_data.get(&side) {
                let m = self.named(a.get("algorithm_name")?.as_str()?)?;
                if a.get("product_id")?.as_str()? != m.product
                    || a.get("version")?.as_str()? != m.version
                    || label.trim().is_empty()
                    || (!m.custom_label && label != m.name)
                {
                    return None;
                }
                ids[i] = m.code;
            } else if label != self.thru.label {
                return None;
            }
        }
        Some(ids)
    }
}

impl Shape {
    pub(super) fn sides(&self) -> impl Iterator<Item = (char, &'static Model)> {
        ['A', 'B']
            .into_iter()
            .zip(self.effects)
            .filter_map(|(side, name)| Some((side, BOOK.named(name)?)))
    }

    pub(crate) fn fields(&self, program: &Program) -> Result<Vec<super::effects::AddressedField>> {
        let mut fields = Vec::new();
        for (side, model) in self.sides() {
            let alg = program
                .algorithm_data
                .get(&side)
                .context("missing H90 algorithm")?;
            for f in &model.controls {
                ensure!(
                    alg.get(f.key)
                        .and_then(|v| v.as_f64())
                        .is_some_and(|v| super::effects::valid(f, v)),
                    "unsupported effect value {}",
                    f.key
                );
                fields.push(((side, f.key), f));
            }
        }
        Ok(fields)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn read() -> Book {
        serde_json::from_str(include_str!("models.json")).unwrap()
    }

    #[test]
    fn conflicted_model_identifiers_domains_assignments_and_shapes_are_rejected() {
        let mut b = read();
        b.validate().unwrap();
        b.settings[0].program = Some(1);
        assert!(b.validate().is_err());
        let mut b = read();
        b.settings[1].default = serde_json::json!(500);
        assert!(b.validate().is_err());
        let mut b = read();
        b.algorithms[1].code = b.algorithms[0].code;
        assert!(b.validate().is_err());
        let mut b = read();
        b.algorithms[1]
            .working_mix_trial
            .as_mut()
            .unwrap()
            .verified_percent = vec![14, 15];
        assert!(b.validate().is_err());
        let mut b = read();
        b.algorithms[2].working_mix_trial.as_mut().unwrap().control = "mmix";
        assert!(b.validate().is_err());
        let mut b = read();
        b.algorithms[0].working_mix_trial.as_mut().unwrap().side = 'B';
        assert!(b.validate().is_err());
        let mut b = read();
        b.algorithms[0]
            .working_mix_trial
            .as_mut()
            .unwrap()
            .verified_percent = vec![15, 15];
        assert!(b.validate().is_err());
        let mut b = read();
        b.algorithms[0].controls[0].labels = Some(["Bad", "Bad"]);
        assert!(b.validate().is_err());
        let mut b = read();
        b.algorithms[0].controls[0].choices = vec![-1.0];
        assert!(b.validate().is_err());
        let mut b = read();
        b.algorithms[0].mappings[0].key = "unknown";
        assert!(b.validate().is_err());
        let mut b = read();
        b.algorithms[0].mappings[0].editable_cc = vec![20];
        assert!(b.validate().is_err());
        for (i, form) in [
            (0, Variation::ExpressionRange),
            (1, Variation::MixRange),
            (2, Variation::ExpressionRange),
        ] {
            let mut b = read();
            b.algorithms[0].mappings[i].variation = Some(form);
            assert!(b.validate().is_err());
        }
        for invalid in [vec![], vec![20, 20], vec![128]] {
            let mut book = read();
            book.algorithms[0].mappings[2].editable_cc = invalid;
            assert!(book.validate().is_err());
        }
        let mut b = read();
        b.algorithms[1].mappings[1].knob = b.algorithms[1].mappings[0].knob;
        assert!(b.validate().is_err());
        let mut b = read();
        b.layouts[0].effects[1] = "missing";
        assert!(b.validate().is_err());
        let mut b = read();
        b.layouts[0].create.push("unknown");
        assert!(b.validate().is_err());
    }

    #[test]
    fn metadata_never_substitutes_for_an_observed_layout() -> Result<()> {
        use crate::h90::{parse_native, source::tests::effects};
        let mut p = parse_native(&effects(true))?;
        let shape = BOOK.program(&p).unwrap();
        assert_eq!(shape.fields(&p)?.len(), 22);
        assert!(BOOK.layout([6161409, 6030860]).is_none());
        p.algorithm_data
            .get_mut(&'B')
            .unwrap()
            .insert("version".into(), "4".into());
        assert!(BOOK.program(&p).is_none());
        let mut p = parse_native(&effects(false))?;
        p.algorithm_data
            .get_mut(&'A')
            .unwrap()
            .insert("nspr".into(), 2.5.into());
        assert!(BOOK.program(&p).unwrap().fields(&p).is_err());
        let mut p = parse_native(&effects(true))?;
        p.algorithm_data
            .get_mut(&'A')
            .unwrap()
            .insert("mrat".into(), 0.2.into());
        assert!(BOOK.program(&p).unwrap().fields(&p).is_err());
        Ok(())
    }
}
