//! The assignment targets, controller properties and auxiliary fields remain
//! structured. Only the knob names change for the human representation.
use super::*;
use crate::h90::models::BOOK;

pub(super) fn label(c: &crate::h90::edit::Field) -> String {
    match c.unit {
        "raw" | "" => format!("{} [{}]", c.name, c.key),
        unit => format!("{} ({}) [{}]", c.name, unit, c.key),
    }
}

impl Algorithm {
    fn rename_controls(&mut self, to_yaml: bool) -> Result<()> {
        let model = BOOK.code(self.code).context("unknown H90 algorithm")?;
        let mut fields = Settings::new();
        for c in &model.controls {
            let shown = label(c);
            let (from, to) = if to_yaml {
                (c.key, shown.as_str())
            } else {
                (shown.as_str(), c.key)
            };
            let value = self
                .controls
                .remove(from)
                .with_context(|| format!("missing H90 control {from}"))?;
            ensure!(
                fields.insert(to.into(), value).is_none(),
                "duplicate H90 control"
            );
        }
        ensure!(self.controls.is_empty(), "unknown H90 control");
        self.controls = fields;
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct ProgramView(Definition);
impl ProgramView {
    pub(crate) fn take(mut d: Definition) -> Result<Self> {
        for alg in [&mut d.a.algorithm, &mut d.b.algorithm]
            .into_iter()
            .flatten()
        {
            alg.rename_controls(true)?;
        }
        Ok(Self(d))
    }
    pub(crate) fn expand(mut self) -> Result<Definition> {
        for alg in [&mut self.0.a.algorithm, &mut self.0.b.algorithm]
            .into_iter()
            .flatten()
        {
            alg.rename_controls(false)?;
        }
        Ok(self.0)
    }
}

impl Definition {
    pub(crate) fn author_guard(&self) -> Result<Value> {
        let mut guard = serde_json::to_value(self)?;
        let permissions = self.performance_controls();
        guard["name"] = Value::Null;
        if permissions.contains_key("routing") {
            guard["routing"] = Value::Null;
        }
        for (side, unit, key) in [('A', &self.a, "a"), ('B', &self.b, "b")] {
            let Some(a) = &unit.algorithm else { continue };
            let effect = &mut guard[key]["algorithm"];
            for value in effect["controls"]
                .as_object_mut()
                .context("missing H90 controls")?
                .values_mut()
            {
                *value = Value::Null;
            }
            for (i, m) in a.assignments.iter().enumerate() {
                let Some(rules) = permissions.get(&format!("{side}.{}.{}", m.control, m.kind))
                else {
                    continue;
                };
                for field in ["start", "end", "cc"] {
                    let name = if field == "end" && m.kind == "hot_switch" {
                        "normalized_end"
                    } else {
                        field
                    };
                    if rules.get(name).is_some() {
                        effect["assignments"][i][field] = Value::Null;
                    }
                }
            }
        }
        Ok(guard)
    }
}
