//! Traverse only supported grid booleans with an established native encoding.
//! Do not infer switch semantics from numeric endpoints or an input label.
use super::{Definition, Expression, Observation, States, read_only};
use anyhow::{Context, Result};
use serde_json::Value;

pub(super) fn unassigned(e: &Expression) -> bool {
    e.expression.unwrap_or_default() == 0
        && e.expression_min.unwrap_or_default() == 0.
        && e.expression_max.unwrap_or(1.) == 1.
}

use crate::qc::models::control as descriptor;

impl Definition {
    /// A missing letter always means a single shared setting. Only the
    /// encoder expands that setting to the eight identical native values.
    pub(crate) fn visit_states(
        &mut self,
        mut f: impl FnMut(&str, u32, &str, Option<char>, &mut bool) -> Result<()>,
    ) -> Result<()> {
        for (r, row) in self.rows.iter_mut().enumerate() {
            for (c, cell) in row.cells.iter_mut().enumerate() {
                let Some(cell) = cell else {
                    continue;
                };
                let model = &mut cell.model;
                let owner = format!("R{}C{}", r + 1, c + 1);
                let known = super::super::evidence::count(model.id)
                    .is_some_and(|n| (n..=n + 1).contains(&model.parameters.len()));
                if model.expression_bypass_info.is_empty()
                    && model.bypass_expression.len() <= 1
                    && model.bypass_expression.iter().all(unassigned)
                {
                    let key = format!("{owner}.bypass");
                    match &mut cell.bypass {
                        States::Scenes(table) => {
                            for (&scene, state) in table {
                                f(&key, model.id, "BYPASS", Some(scene), state)?;
                            }
                        }
                        States::Shared(state)
                            if known
                                && !self
                                    .stomps
                                    .assignments
                                    .iter()
                                    .any(|s| s.row as usize == r && s.column as usize == c) =>
                        {
                            f(&key, model.id, "BYPASS", None, state)?;
                        }
                        _ => {}
                    }
                }
                for (i, control) in model.parameters.iter_mut().enumerate() {
                    if control.expression.is_some() {
                        continue;
                    }
                    let Some(Observation::Switch(name)) = read_only(model.id, i) else {
                        continue;
                    };
                    let key = format!("{owner}.param[{i}]");
                    let mut visit = |scene: Option<char>, value: &mut Value| -> Result<()> {
                        let mut state = value.as_bool().context("non-boolean QC switch")?;
                        f(&key, model.id, name, scene, &mut state)?;
                        *value = Value::Bool(state);
                        Ok(())
                    };
                    match &mut control.values {
                        States::Shared(value)
                            if known
                                && descriptor(model.id, i)
                                    .is_some_and(|c| c.switch_edit(false)) =>
                        {
                            visit(None, value)?
                        }
                        States::Scenes(table)
                            if descriptor(model.id, i).is_some_and(|c| c.switch_edit(true)) =>
                        {
                            for (&scene, value) in table {
                                visit(Some(scene), value)?;
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        Ok(())
    }
}
