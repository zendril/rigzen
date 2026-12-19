//! Narrow, reviewed direct-entry permissions. An observed knob, mapping,
//! native preset field, or numeric range alone grants no write operation.
use super::{Book, Model};
use crate::h90::{edit::Field, sysex::Control};
use anyhow::{Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Rule {
    control: &'static str,
    index: u8,
    knob: u8,
    sides: Vec<char>,
    label: Option<&'static str>,
    width: usize,
    #[serde(default)]
    trailing_space: bool,
    #[serde(default)]
    inverted: bool,
}

/// Only obtained from a reviewed model, never an arbitrary address or text.
#[derive(Clone, Copy)]
pub(in crate::h90) struct Entry {
    rule: &'static Rule,
    pub field: &'static Field,
    pub side: char,
    pub verified: &'static [u8],
}

impl Model {
    pub(super) fn check_inputs(&self, book: &Book) -> Result<()> {
        let mut seen = BTreeSet::new();
        let mut knobs = BTreeSet::new();
        for r in &self.working_inputs {
            let f = self.controls.get(usize::from(r.index));
            ensure!(
                self.version == "3"
                    && f.is_some_and(|c| c.key == r.control
                        && matches!(c.unit, "%" | "raw")
                        && c.min <= 0.
                        && matches!(c.max, 99. | 100.)
                        && !c.integer
                        && c.choices.is_empty()
                        && c.working_switch.is_none()
                        && c.labels.is_none()
                        && (c.max as u8).to_string().len() <= r.width)
                    && (1..=10).contains(&r.knob)
                    && knobs.insert(r.knob)
                    && seen.insert(r.index)
                    && r.label.is_none_or(|s| !s.is_empty())
                    && matches!(r.width, 2 | 3)
                    && !r.sides.is_empty()
                    && r.sides.windows(2).all(|s| s[0] < s[1])
                    && r.sides.iter().all(|s| matches!(s, 'A' | 'B')
                        && book
                            .layouts
                            .iter()
                            .any(|l| l.effects[usize::from(*s == 'B')] == self.name))
                    && self
                        .mappings
                        .iter()
                        .all(|m| (m.knob == r.knob) == (m.key == r.control)),
                "inconsistent H90 working input {}.{}",
                self.name,
                r.control
            );
            if r.index == 0 {
                ensure!(
                    self.working_mix_trial
                        .as_ref()
                        .is_some_and(|m| m.control == r.control
                            && r.sides.contains(&m.side)
                            && r.knob == 10
                            && !r.inverted
                            && !r.trailing_space
                            && r.width == 3
                            && r.label.is_none()),
                    "inconsistent H90 Mix input"
                );
            }
        }
        ensure!(
            self.working_mix_trial.is_some() == seen.contains(&0),
            "missing H90 Mix input"
        );
        Ok(())
    }

    pub(in crate::h90) fn working_input(&'static self, side: char, index: usize) -> Option<Entry> {
        let rule = self
            .working_inputs
            .iter()
            .find(|r| usize::from(r.index) == index && r.sides.contains(&side))?;
        let verified = self
            .working_mix_trial
            .as_ref()
            .filter(|m| m.side == side && m.control == rule.control)
            .map_or(&[][..], |m| m.verified_percent.as_slice());
        Some(Entry {
            rule,
            field: &self.controls[index],
            side,
            verified,
        })
    }

    /// Offer a reversible starting value only for a reviewed numeric knob.
    /// An explicit user value is never passed through this path.
    pub(in crate::h90) fn editable_default(&'static self, side: char, index: usize) -> Option<f64> {
        let entry = self.working_input(side, index)?;
        let start = *self.initial.get(entry.field.key)?;
        let [low, high] = entry.bounds().map(f64::from);
        let nearest = start.round().clamp(low, high);
        (entry.accepts(nearest) && crate::h90::effects::valid(entry.field, nearest))
            .then_some(nearest)
    }

    pub(in crate::h90) fn input_info(&'static self, index: usize) -> Value {
        let Some(input) = ['A', 'B']
            .into_iter()
            .find_map(|s| self.working_input(s, index))
        else {
            return Value::Null;
        };
        let mut info = json!({"control":input.field.key,"sides":input.rule.sides,"whole_numbers":input.bounds(),
           "unit":input.field.unit,"tempo_mode":0,"requires_exact_saved_and_working":true,
           "editable_default":self.editable_default(input.side,index),
           "hardware_readback": if input.verified.is_empty(){json!({})}else{json!({(input.side.to_string()):input.verified})}});
        // Retain the original single-side Mix discovery fields.
        if let Some(m) = self
            .working_mix_trial
            .as_ref()
            .filter(|m| m.control == input.field.key)
        {
            info["side"] = json!(m.side);
            info["whole_percent"] = json!(m.whole_percent);
            info["verified_percent"] = json!(m.verified_percent);
        }
        info
    }
}

impl Entry {
    /// One independently identified display layout. Kept outside the normal
    /// model book so it cannot expand a tone session or active-save scope.
    pub(in crate::h90) fn library_hall() -> Self {
        static FIELD: Field = Field {
            key: "mod_",
            name: "Mod Level",
            unit: "raw",
            min: 0.,
            max: 100.,
            integer: false,
            choices: Vec::new(),
            working_switch: None,
            labels: None,
        };
        static RULE: Rule = Rule {
            control: "mod_",
            index: 9,
            knob: 3,
            sides: Vec::new(),
            label: None,
            width: 3,
            trailing_space: false,
            inverted: false,
        };
        Self {
            rule: &RULE,
            field: &FIELD,
            side: 'A',
            verified: &[],
        }
    }

    pub(in crate::h90) fn knob(self) -> u8 {
        self.rule.knob
    }

    pub fn address(self) -> [u32; 3] {
        [u32::from(self.side == 'B'), 6, u32::from(self.rule.index)]
    }
    pub fn bounds(self) -> [u8; 2] {
        // Zero-valued numeric fields can disappear from the working table.
        // The maximum of a reversed knob can likewise have position zero.
        [1, self.field.max as u8 - u8::from(self.rule.inverted)]
    }
    pub fn accepts(self, n: f64) -> bool {
        let [low, high] = self.bounds().map(f64::from);
        n.fract() == 0. && (low..=high).contains(&n)
    }
    pub fn limit(self) -> &'static str {
        if self.field.unit == "%" {
            "requires_reversible_whole_percent"
        } else {
            "requires_reversible_whole_number"
        }
    }
    pub fn matches(self, row: &Control) -> bool {
        row.address == self.address()
            && row.key.as_deref() == Some(self.rule.control)
            && row.object == format!("tjknobs-knob{}", self.rule.knob)
            && row.label.as_deref() == Some(self.rule.label.unwrap_or(self.field.name))
            && row.value.is_f64()
    }
    pub fn display(self, n: u8) -> String {
        let width = self.rule.width;
        let suffix = if self.rule.trailing_space { " " } else { "" };
        format!("{n:width$}{suffix}")
    }
    pub fn follows(self, from: u8, to: u8, start: f32, end: f32) -> bool {
        from != to && start != end && ((to > from) ^ self.rule.inverted) == (end > start)
    }
}
