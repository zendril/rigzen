//! The saved program and both sides have separate property vectors.
//! Keys are native control indices, not offsets or vector positions.
use super::Buffer;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) fn property_name(program: bool, id: u32) -> Option<(&'static str, u8)> {
    let p = if program {
        match id {
            0 => ("Mix", 1),
            1 => ("Input gain", 1),
            2 => ("Output gain", 1),
            3 => ("Bypass", 3),
            7 | 8 => ("Insert latency", 1),
            9 | 10 => ("Insert send", 1),
            11 | 12 => ("Insert return", 1),
            13 | 14 => ("Insert polarity", 3),
            15 | 16 => ("Insert mix", 1),
            17 => ("HotKnob", 1),
            19 | 20 => ("Insert bypass", 3),
            21 | 22 => ("Insert tails", 3),
            23 => ("Tempo", 1),
            24 => ("HotSwitch 1", 3),
            25 => ("HotSwitch 2", 3),
            26 => ("HotSwitch 3", 3),
            27 => ("Kill Dry", 3),
            28 => ("Tails", 3),
            _ => return None,
        }
    } else {
        match id {
            0 => ("Input gain", 1),
            1 => ("Output gain", 1),
            2 => ("Bypass", 3),
            3 => ("Tails", 3),
            4 => ("Tempo mode", 3),
            5 => ("HotKnob", 1),
            6 => ("Kill Dry", 3),
            _ => return None,
        }
    };
    Some(p)
}

impl Buffer<'_> {
    pub(super) fn property_value(&self, p: usize) -> Result<(u32, u8, u32)> {
        ensure!(
            self.has_shape(p, &[10, 12, 0, 7, 8])?
                || self.has_shape(p, &[10, 14, 0, 7, 8])?
                || self.has_shape(p, &[10, 16, 8, 7, 12])?
                || self.has_shape(p, &[10, 18, 8, 7, 12])?,
            "unknown H90 property layout"
        );
        let v = self.required(p, 2)?;
        ensure!(
            self.has_shape(v, &[4, 4])?
                || self.has_shape(v, &[4, 6])?
                || self.has_shape(v, &[6, 8, 4])?
                || self.has_shape(v, &[6, 10, 4])?,
            "unknown H90 property value layout"
        );
        Ok((self.uint(p, 0)?, self.byte(p, 1)?, self.uint(v, 0)?))
    }

    pub(super) fn property_rows(&self, owner: usize, program: bool) -> Result<Value> {
        let count = if program { 25 } else { 7 };
        let mut map = BTreeMap::new();
        let field = usize::from(!program);
        for p in self.tables(owner, field, count)? {
            let (id, observed_kind, word) = self.property_value(p)?;
            let (name, kind) = property_name(program, id).context("unknown H90 property index")?;
            ensure!(kind == observed_kind, "unexpected property type");
            let (ty, value) = if kind == 1 {
                let f = f32::from_bits(word);
                ensure!(f.is_finite(), "non-finite H90 property");
                ("float", json!(f))
            } else {
                ("integer", json!(word))
            };
            let item = json!({"name":name,"type":ty,"value":value,"editable":false});
            ensure!(map.insert(id, item).is_none(), "duplicate H90 property");
        }
        Ok(json!(map))
    }

    pub(super) fn properties(&self, owner: usize, program: bool) -> Result<Value> {
        let rows = self.property_rows(owner, program)?;
        let count = if program { 25 } else { 7 };
        ensure!(
            rows.as_object().is_some_and(|m| m.len() == count),
            "incomplete H90 property table"
        );
        Ok(rows)
    }

    // These two vectors describe target objects. Their presence says
    // nothing about whether an external controller is connected.
    pub(super) fn target_objects(
        &self,
        global: usize,
        index: usize,
        working: bool,
    ) -> Result<Value> {
        // Working has metadata before its control and target vectors.
        let field = index + usize::from(working);
        let mut targets = BTreeMap::new();
        for t in self.tables(global, field, 6)? {
            let n = self.uint(t, 0)?;
            let (bank, side, object) = if index == 1 {
                ensure!(
                    self.has_shape(t, &[12, 12, 0, 7, 0, 8])?
                        || self.has_shape(t, &[12, 16, 8, 7, 0, 12])?
                        || self.has_shape(t, &[12, 16, 8, 6, 7, 12])?,
                    "unknown H90 target record"
                );
                (self.byte(t, 1)?, self.byte(t, 2)?, self.text(t, 3)?)
            } else {
                ensure!(
                    self.has_shape(t, &[16, 12, 0, 0, 0, 7, 0, 8])?
                        || self.has_shape(t, &[16, 16, 8, 0, 0, 7, 0, 12])?
                        || self.has_shape(t, &[16, 16, 8, 0, 0, 6, 7, 12])?,
                    "unknown H90 target record"
                );
                (self.byte(t, 3)?, self.byte(t, 4)?, self.text(t, 5)?)
            };
            ensure!(
                n < 6
                    && side < 2
                    && match (index, bank) {
                        (1, 4) => matches!(
                            object.as_str(),
                            "alg-in-gain-obj" | "alg-out-gain-obj" | "alg-tails-obj"
                        ),
                        (2, 1 | 5) => matches!(
                            object.as_str(),
                            "activeBypassLatching-obj" | "activeBypassMomentary-obj"
                        ),
                        _ => false,
                    },
                "unknown H90 controller target"
            );
            ensure!(
                targets
                    .insert(n, json!({"bank":bank,"side_index":side,"object":object}))
                    .is_none(),
                "duplicate H90 target"
            );
        }
        ensure!(targets.len() == 6, "incomplete target table");
        Ok(json!(targets))
    }

    pub(super) fn general_settings(&self) -> Value {
        let read = |key: &str| -> Result<Value> {
            let root = self.follow(0)?;
            if key == "A" || key == "B" {
                return self
                    .properties(self.required(root, if key == "A" { 2 } else { 3 })?, false);
            }
            let global = self.required(root, 1)?;
            ensure!(
                self.has_shape(global, &[10, 16, 4, 8, 12])?,
                "unrecognized global settings"
            );
            match key {
                "program" => self.properties(global, true),
                "targets_1" => self.target_objects(global, 1, false),
                _ => self.target_objects(global, 2, false),
            }
        };
        let mut tables = BTreeMap::new();
        for key in ["program", "A", "B", "targets_1", "targets_2"] {
            let entry = match read(key) {
                Ok(rows) => json!({"status":"observed","rows":rows,"editable":false}),
                Err(_) => {
                    json!({"status":"unresolved","reason":"unknown_or_incomplete_table","editable":false})
                }
            };
            tables.insert(key, entry);
        }
        json!(tables)
    }
}
