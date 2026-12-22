//! Working ranges and selector dependencies. The engine still verifies the
//! saved key, current widget, exact active bounds, assignment and readback.
use super::{Book, Profiles, Sections, text};
use crate::h90::comparison::native_controls::Kind;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::h90) struct Numeric {
    pub algorithm: &'static str,
    pub index: u32,
    pub label: &'static str,
    pub widget: u32,
    pub min: f32,
    pub max: f32,
    pub unit: &'static str,
    pub step: Option<u8>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::h90) struct Menu {
    pub algorithm: &'static str,
    pub index: u32,
    pub label: &'static str,
    pub choices: &'static str,
    /// A complete, standalone exercise on this selection is required.
    #[serde(default)]
    pub exercise_only: bool,
}

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(in crate::h90) enum ProbeKind {
    Legacy,
    Object,
    Time,
}

/// This identifies a candidate for a single normalized position probe.
/// It does not declare any input syntax, conversion or writable domain.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::h90) struct Position {
    pub algorithm: &'static str,
    pub index: u32,
    pub label: &'static str,
    pub probe: ProbeKind,
    // The exact saved key may be projected only from a completed
    // exercise on this selection. Never a general numeric domain.
    pub guarded_save: Option<&'static str>,
    // Exact legacy widget identity. These are never a writable interval.
    pub bounds: Option<[f32; 2]>,
    #[serde(default)]
    pub display_input: bool,
    // A nonexact return withdraws the trial while retaining its decoder.
    #[serde(default)]
    pub replay_only: bool,
}

#[derive(Deserialize)]
#[serde(untagged, bound(deserialize = "'de: 'static"))]
enum Rule {
    Numeric(Numeric),
    Position(Position),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::h90) struct Selector {
    pub algorithm: &'static str,
    pub selector: &'static str,
    pub index: u32,
    /// A selector can be observed without being a permitted menu target.
    pub read_only_choices: Option<&'static str>,
    pub controls: BTreeMap<&'static str, Vec<&'static str>>,
}

pub(in crate::h90) struct Live {
    pub domains: Vec<Numeric>,
    pub positions: Vec<Position>,
    pub menus: Vec<Menu>,
    pub activation: Vec<Selector>,
}

fn ordered_choices(choices: &str) -> bool {
    let mut seen = BTreeSet::new();
    choices
        .split(',')
        .all(|label| text(label) && seen.insert(label))
        && (2..=31).contains(&seen.len())
}

impl Live {
    pub(super) fn read(input: Sections<'_>) -> Result<Self> {
        let mut domains = vec![];
        let mut positions = vec![];
        for rule in input.read::<Vec<Rule>>("domains")? {
            match rule {
                Rule::Numeric(row) => domains.push(row),
                Rule::Position(row) => positions.push(row),
            }
        }
        Ok(Self {
            domains,
            positions,
            menus: input.read("menus")?,
            activation: input.read("activation")?,
        })
    }

    pub(in crate::h90) fn numeric(&self, name: &str, index: u32) -> Option<&Numeric> {
        self.domains
            .iter()
            .find(|d| (d.algorithm, d.index) == (name, index))
    }

    pub(in crate::h90) fn position_rule(
        &self,
        name: &str,
        index: u32,
        label: &str,
    ) -> Option<&Position> {
        self.positions
            .iter()
            .find(|p| (p.algorithm, p.index, p.label) == (name, index, label))
    }

    pub(in crate::h90) fn position(
        &self,
        name: &str,
        index: u32,
        label: &str,
    ) -> Option<ProbeKind> {
        self.position_rule(name, index, label).map(|p| p.probe)
    }

    pub(in crate::h90) fn guarded_menu(&self, name: &str, index: u32, label: &str) -> bool {
        self.menus
            .iter()
            .any(|m| m.exercise_only && (m.algorithm, m.index, m.label) == (name, index, label))
    }

    pub(in crate::h90) fn menu(&self, name: &str, index: u32, label: &str) -> Option<&'static str> {
        self.menus.iter().find_map(|m| {
            ((m.algorithm, m.index, m.label) == (name, index, label)).then_some(m.choices)
        })
    }

    pub(super) fn validate(&self, book: &Book, native: &Profiles) -> Result<()> {
        ensure!(
            !self.domains.is_empty() && !self.menus.is_empty() && !self.activation.is_empty(),
            "empty H90 working rules"
        );
        let mut addresses = BTreeSet::new();
        let mut labels = BTreeSet::new();
        for d in &self.domains {
            let (name, index, label) = (d.algorithm, d.index, d.label);
            ensure!(
                addresses.insert((name, index))
                    && labels.insert((name, label))
                    && text(label)
                    && text(d.unit)
                    && index <= 35
                    && matches!(d.widget, 1 | 31)
                    && -2410. <= d.min
                    && d.min < d.max
                    && d.max <= 12000.
                    && d.step.is_none_or(|step| step == 1
                        && d.widget == 1
                        && d.min.fract() == 0.
                        && d.max.fract() == 0.),
                "invalid or ambiguous H90 domain {name}.{label}"
            );
            // Rotary also has a different standalone layout. The native
            // index here belongs to its separate, observed legacy layout.
            let linked = if let Some(layout) = native.effects.get(name) {
                layout.controls.get(index as usize).is_some_and(|row| {
                    row.kind == Kind::Float
                        && row.saved.is_some()
                        && row.key.is_some()
                        && (d.widget != 1 || row.object.ends_with("-obj"))
                })
            } else {
                book.named(name)
                    .and_then(|m| m.controls.get(index as usize))
                    .is_some_and(|f| {
                        f.working_switch.is_none()
                            && f.min as f32 == d.min
                            && f.max as f32 == d.max
                            && d.widget == 31
                    })
            };
            ensure!(
                linked,
                "H90 numeric domain has no matching native control for {name}.{label}"
            );
        }
        for p in &self.positions {
            let (name, index, label) = (p.algorithm, p.index, p.label);
            ensure!(
                addresses.insert((name, index))
                    && labels.insert((name, label))
                    && text(label)
                    && p.bounds.is_none_or(|[low, high]| {
                        p.probe == ProbeKind::Legacy
                            && low.is_finite()
                            && high.is_finite()
                            && low < high
                    })
                    && (!p.display_input || p.probe == ProbeKind::Legacy && !p.replay_only)
                    && p.guarded_save.is_none_or(|key| {
                        !p.display_input
                            && !p.replay_only
                            && native.effects.get(name).is_some_and(|layout| {
                                let mut matches = layout
                                    .controls
                                    .iter()
                                    .enumerate()
                                    .filter(|(_, r)| r.saved.as_deref() == Some(key));
                                matches.next().is_some_and(|(i, r)| {
                                    i == index as usize
                                        && (p.probe == ProbeKind::Legacy || r.object == key)
                                }) && matches.next().is_none()
                            })
                    })
                    && native.effects.get(name).map_or_else(
                        || {
                            // A standalone library layout may also have a legacy knob.
                            book.named(name)
                                .and_then(|m| m.controls.get(index as usize))
                                .is_some_and(|f| {
                                    p.probe == ProbeKind::Legacy
                                        && f.working_switch.is_none()
                                        && f.name == label
                                        && p.bounds == Some([f.min as f32, f.max as f32])
                                })
                        },
                        |layout| {
                            let legacy = p.probe == ProbeKind::Legacy;
                            layout.product.is_some() == legacy
                                && layout.controls.get(index as usize).is_some_and(|row| {
                                    row.kind == Kind::Float
                                        && row.saved.is_some()
                                        && if legacy {
                                            row.object.starts_with("tjknobs-knob")
                                        } else {
                                            row.object.ends_with("-obj")
                                        }
                                })
                        }
                    ),
                "invalid or ambiguous H90 position probe {name}.{label}"
            );
        }
        for m in &self.menus {
            let (name, index, label) = (m.algorithm, m.index, m.label);
            ensure!(
                addresses.insert((name, index))
                    && labels.insert((name, label))
                    && text(label)
                    && ordered_choices(m.choices)
                    && native.menu_object(name, index).is_some()
                    && (!m.exercise_only
                        || (m.choices.split(',').count() == 2
                            && native
                                .effects
                                .get(name)
                                .is_some_and(|l| l.product.is_none()))),
                "invalid or ambiguous H90 menu {name}.{label}"
            );
            if let Some(model) = book.named(name) {
                let field = model
                    .controls
                    .get(index as usize)
                    .context("missing H90 switch")?;
                ensure!(
                    field
                        .labels
                        .is_some_and(|labels| m.choices.split(',').eq(labels))
                        && field.working_switch.is_some_and(|pair| pair[1] == label),
                    "H90 menu disagrees with standalone switch {name}.{label}"
                );
            }
        }
        let mut selectors = BTreeSet::new();
        let mut dependents = BTreeSet::new();
        for rule in &self.activation {
            let (name, index, selector) = (rule.algorithm, rule.index, rule.selector);
            ensure!(
                selectors.insert((name, index)) && !rule.controls.is_empty(),
                "ambiguous H90 selector {name}.{selector}"
            );
            let choices = match (name, index, selector, rule.read_only_choices) {
                ("Stutter", 3, "Trigger Mode", None) => "Chance,Envelope,Manual",
                ("Instant Phaser" | "Instant Flanger", 1, "Source", Some(labels))
                    if ordered_choices(labels) && !addresses.contains(&(name, index)) =>
                {
                    labels
                }
                (_, _, _, None) => self
                    .menu(name, index, selector)
                    .context("missing H90 selector menu")?,
                _ => anyhow::bail!("invalid read-only H90 selector {name}.{selector}"),
            };
            let row = native
                .effects
                .get(name)
                .and_then(|l| l.controls.get(index as usize))
                .context("H90 selector lacks an observed working object")?;
            ensure!(
                row.kind == Kind::Integer && row.saved.is_some(),
                "invalid H90 selector source"
            );
            for (&label, any_of) in &rule.controls {
                let mut unique = BTreeSet::new();
                ensure!(
                    dependents.insert((name, label))
                        && (self
                            .domains
                            .iter()
                            .any(|d| (d.algorithm, d.label) == (name, label))
                            || self
                                .positions
                                .iter()
                                .any(|p| (p.algorithm, p.label) == (name, label)))
                        && !any_of.is_empty()
                        && any_of
                            .iter()
                            .all(|&value| unique.insert(value)
                                && choices.split(',').any(|v| v == value)),
                    "invalid H90 selector condition for {name}.{label}"
                );
            }
        }
        Ok(())
    }
}
