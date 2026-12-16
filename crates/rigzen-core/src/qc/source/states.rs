//! Traverse only assigned grid booleans with an established native encoding.
//! Do not infer switch semantics from numeric endpoints or an input label.
use super::{Definition, Expression, Observation, States, read_only};
use anyhow::{Context, Result};
use serde_json::Value;

fn unassigned(e: &Expression) -> bool {
    e.expression.unwrap_or_default() == 0
        && e.expression_min.unwrap_or_default() == 0.
        && e.expression_max.unwrap_or(1.) == 1.
}

impl Definition {
    pub(crate) fn visit_scene_states(
        &mut self,
        mut f: impl FnMut(&str, u32, &str, char, &mut bool) -> Result<()>,
    ) -> Result<()> {
        for (r, row) in self.rows.iter_mut().enumerate() {
            for (c, cell) in row.cells.iter_mut().enumerate() {
                let Some(cell) = cell else {
                    continue;
                };
                let model = &mut cell.model;
                let owner = format!("R{}C{}", r + 1, c + 1);
                if let States::Scenes(table) = &mut cell.bypass
                    && model.expression_bypass_info.is_empty()
                    && model.bypass_expression.len() <= 1
                    && model.bypass_expression.iter().all(unassigned)
                {
                    let key = format!("{owner}.bypass");
                    for (&scene, state) in table {
                        f(&key, model.id, "BYPASS", scene, state)?;
                    }
                }
                for (i, control) in model.parameters.iter_mut().enumerate() {
                    if !matches!((model.id, i), (1181 | 1183, 1) | (1028, 0))
                        || control.expression.is_some()
                    {
                        continue;
                    }
                    let Some(Observation::Switch(name)) = read_only(model.id, i) else {
                        continue;
                    };
                    let States::Scenes(table) = &mut control.values else {
                        continue;
                    };
                    let key = format!("{owner}.param[{i}]");
                    for (&scene, value) in table {
                        let mut state = value.as_bool().context("non-boolean scene switch")?;
                        f(&key, model.id, name, scene, &mut state)?;
                        *value = Value::Bool(state);
                    }
                }
            }
        }
        Ok(())
    }
}
