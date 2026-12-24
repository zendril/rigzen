//! Working ranges and selector dependencies. The engine still verifies the
//! saved key, current widget, exact active bounds, assignment and readback.
use super::{Book, Profiles, Sections, text};
use crate::h90::comparison::native_controls::Kind;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::h90) struct PositionRounding {
    pub observed_side: char,
    pub failed: f32,
    pub exact_alternative: f32,
}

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
    pub position_rounding: Option<PositionRounding>,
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

/// A single numeric exercise, never a writable interval. The saved
/// binding and resolution must also agree on the selected program.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::h90) struct Guarded {
    pub algorithm: &'static str,
    pub index: u32,
    pub label: &'static str,
    pub widget: u32,
    pub bounds: [f32; 2],
    pub resolution: f32,
    pub exercise_key: &'static str,
    pub unit: &'static str,
    pub exercise: Exercise,
}

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(in crate::h90) enum Exercise {
    Feedback,
    Seconds,
}

impl Guarded {
    fn valid(&self, native: &Profiles) -> bool {
        let Some(layout) = native.effects.get(self.algorithm) else {
            return false;
        };
        let Some(row) = layout.controls.get(self.index as usize) else {
            return false;
        };
        let [low, high] = self.bounds;
        row.kind == Kind::Float
            && text(self.exercise_key)
            && row.saved.as_deref() == Some(self.exercise_key)
            && layout
                .controls
                .iter()
                .filter(|r| r.saved == row.saved)
                .count()
                == 1
            && (layout.product.is_some() || row.object == self.exercise_key)
            && match self.widget {
                1 => row.object.ends_with("-obj") && matches!(self.resolution, 0.1 | 1.),
                31 => {
                    layout.product.is_some()
                        && row.object.starts_with("tjknobs-knob")
                        && self.resolution > 0.
                        && self.resolution <= 0.01
                }
                _ => false,
            }
            && match self.exercise {
                Exercise::Feedback => {
                    matches!(low, -100. | 0.)
                        && matches!(high, 10. | 99. | 100. | 110.)
                        && matches!(self.unit, "raw" | "%")
                }
                Exercise::Seconds => {
                    self.widget == 31 && self.unit == "s" && low == 0. && high == 99.
                }
            }
    }
}

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(in crate::h90) enum ProbeKind {
    Legacy,
    Object,
    Time,
}

/// A recorded discrepancy limits saving. Never use the recalled position
/// to synthesize a new request or to relax the exact comparison.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::h90) struct RecallPositionMismatch {
    pub value: f32,
    pub auditioned: f32,
    pub recalled: f32,
}

/// A legacy display can have an exact normalized grid even when its
/// labels have no known mapping to numbers. These fields bind an isolated
/// working trial to the saved layout. They grant no text or file input.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::h90) struct PositionGrid {
    pub key: &'static str,
    pub ticks: u16,
    #[serde(default)]
    pub payload_sync: bool,
}

/// A named, unsynced position widget with its own ordered display list.
/// The list identifies the widget. It grants no menu or text commands.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::h90) struct ObjectGrid {
    pub side: char,
    pub key: &'static str,
    pub section: &'static str,
    pub ticks: u16,
    pub maximum: u16,
    pub labels: &'static str,
}

impl ObjectGrid {
    fn valid(&self, native: &Profiles, name: &str, index: u32) -> bool {
        let mut seen = BTreeSet::new();
        matches!(self.side, 'A' | 'B')
            && self.ticks >= 4
            && text(self.section)
            && self
                .labels
                .split(',')
                .all(|label| text(label) && label == label.trim() && seen.insert(label))
            && (2..=usize::from(self.maximum) + 1).contains(&seen.len())
            && native.effects.get(name).is_some_and(|layout| {
                layout.product.is_none()
                    && layout.code == 0
                    && layout.controls.get(index as usize).is_some_and(|r| {
                        r.kind == Kind::Float
                            && r.key.as_deref() == Some(self.key)
                            && r.object.strip_suffix("-obj") == Some(self.key)
                            && r.saved.as_deref() == Some(r.object.as_str())
                    })
            })
    }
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
    // Grid trials remain working-only unless their independent saved
    // field is also registered for the isolated, repeated endpoint.
    pub grid_save: Option<&'static str>,
    // Registered legacy drafts can verify the saved key independently
    // even when no raw legacy controller layout is present.
    pub draft_object: Option<&'static str>,
    /// A nonzero subdivision is preservable only for this exact unsynced
    /// field. All other timing projections still require an explicit zero.
    pub dormant_subdivision: Option<u32>,
    #[serde(default)]
    pub recall_position_mismatches: Vec<RecallPositionMismatch>,
    // Exact legacy widget identity. These are never a writable interval.
    pub bounds: Option<[f32; 2]>,
    pub grid_trial: Option<PositionGrid>,
    pub object_grid: Option<ObjectGrid>,
    #[serde(default)]
    pub display_input: bool,
    // A nonexact return withdraws the trial while retaining its decoder.
    #[serde(default)]
    pub replay_only: bool,
}

impl Position {
    pub(in crate::h90) fn measured_key(&self) -> Option<&'static str> {
        self.guarded_save.or(self.grid_save)
    }
}

#[derive(Deserialize)]
#[serde(untagged, bound(deserialize = "'de: 'static"))]
enum Rule {
    Numeric(Numeric),
    Guarded(Guarded),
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
    pub guarded: Vec<Guarded>,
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
        let mut guarded = vec![];
        let mut positions = vec![];
        for rule in input.read::<Vec<Rule>>("domains")? {
            match rule {
                Rule::Numeric(row) => domains.push(row),
                Rule::Guarded(row) => guarded.push(row),
                Rule::Position(row) => positions.push(row),
            }
        }
        Ok(Self {
            domains,
            guarded,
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

    pub(in crate::h90) fn guarded_numeric(
        &self,
        name: &str,
        index: u32,
        label: &str,
    ) -> Option<&Guarded> {
        self.guarded
            .iter()
            .find(|d| (d.algorithm, d.index, d.label) == (name, index, label))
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
                    && d.position_rounding.as_ref().is_none_or(|risk| {
                        let lost = risk.failed;
                        let other = risk.exact_alternative;
                        d.widget == 31
                            && d.min == 0.
                            && d.max.fract() == 0.
                            && matches!(risk.observed_side, 'A' | 'B')
                            && [lost, other]
                                .iter()
                                .all(|v| (d.min..=d.max).contains(v) && v.fract() == 0.)
                            && lost / d.max * d.max != lost
                            && other / d.max * d.max == other
                    })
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
        for d in &self.guarded {
            let (name, index, label) = (d.algorithm, d.index, d.label);
            ensure!(
                addresses.insert((name, index))
                    && labels.insert((name, label))
                    && text(label)
                    && index <= 35
                    && d.valid(native),
                "invalid or ambiguous H90 standalone exercise {name}.{label}"
            );
        }
        for p in &self.positions {
            let (name, index, label) = (p.algorithm, p.index, p.label);
            let mut observed = BTreeSet::new();
            for mismatch in &p.recall_position_mismatches {
                ensure!(
                    p.probe == ProbeKind::Time
                        && p.guarded_save.is_some()
                        && mismatch.value.is_finite()
                        && (0.0..=1.0).contains(&mismatch.auditioned)
                        && (0.0..=1.0).contains(&mismatch.recalled)
                        && mismatch.auditioned != mismatch.recalled
                        && observed
                            .insert((mismatch.value.to_bits(), mismatch.auditioned.to_bits())),
                    "invalid H90 recall position mismatch for {name}.{label}"
                );
            }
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
                    && p.object_grid.as_ref().is_none_or(|grid| {
                        p.probe == ProbeKind::Object
                            && !p.replay_only
                            && p.guarded_save.is_none()
                            && grid.valid(native, name, index)
                            && !self.activation.iter().any(|a| {
                                a.algorithm == name
                                    && (a.selector == label || a.controls.contains_key(label))
                            })
                    })
                    && p.grid_trial.as_ref().is_none_or(|grid| {
                        p.probe == ProbeKind::Legacy
                            && p.bounds.is_some()
                            && !p.display_input
                            && p.draft_object.is_none()
                            && p.guarded_save.is_none()
                            && grid.ticks >= 4
                            && text(grid.key)
                            && native.effects.get(name).is_some_and(|layout| {
                                let mut matching = layout
                                    .controls
                                    .iter()
                                    .enumerate()
                                    .filter(|(_, row)| row.saved.as_deref() == Some(grid.key));
                                matching.next().is_some_and(|(i, _)| i == index as usize)
                                    && matching.next().is_none()
                            })
                    })
                    && p.draft_object.is_none_or(|object| {
                        p.probe == ProbeKind::Legacy
                            && p.bounds.is_some()
                            && p.guarded_save.is_none()
                            && !p.replay_only
                            && !p.display_input
                            && !native.effects.contains_key(name)
                            && object
                                .strip_prefix("tjknobs-knob")
                                .and_then(|v| v.parse::<u8>().ok())
                                .is_some_and(|n| {
                                    (1..=10).contains(&n) && object == format!("tjknobs-knob{n}")
                                })
                    })
                    && p.dormant_subdivision.is_none_or(|subdivision| {
                        p.probe == ProbeKind::Time
                            && p.guarded_save.is_some()
                            && (1..=31).contains(&subdivision)
                    })
                    && p.grid_save.is_none_or(|key| {
                        p.guarded_save.is_none()
                            && match (&p.grid_trial, &p.object_grid) {
                                (Some(grid), None) => grid.key == key,
                                (None, Some(grid)) => {
                                    key.strip_suffix("-obj") == Some(grid.key)
                                        && usize::from(grid.ticks) == grid.labels.split(',').count()
                                        && grid.maximum.checked_add(1) == Some(grid.ticks)
                                }
                                _ => false,
                            }
                    })
                    && p.measured_key().is_none_or(|key| {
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
