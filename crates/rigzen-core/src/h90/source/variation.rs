//! Resolve the named knobs and mapping addresses through the same registry
//! and endpoint checks used in full source files and source proposals.
use super::*;
use crate::h90::{
    effects,
    models::{BOOK, Model},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Changes {
    name: Option<String>,
    a: Option<Bank>,
    b: Option<Bank>,
    #[serde(default)]
    performance: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Bank {
    algorithm: String,
    controls: BTreeMap<String, Value>,
}

/// A musical setting resolved against the active side of one source.
/// The registry index identifies a readback field, never a write address.
pub(in crate::h90) struct Knob {
    pub side: char,
    pub model: &'static Model,
    pub index: usize,
    pub base: f32,
    pub requested: f64,
}

impl Knob {
    pub(in crate::h90) fn describe(&self) -> Value {
        let f = &self.model.controls[self.index];
        json!({"side":self.side,"algorithm":self.model.name,"version":self.model.version,
               "control":author::label(f),"unit":f.unit,"source":self.base,
               "requested":self.requested,"requested_f32":self.requested as f32})
    }
}

impl Changes {
    fn knobs(&self, definition: &Definition) -> Result<Vec<Knob>> {
        let mut edits = Vec::new();
        for (letter, change, side) in [('A', &self.a, &definition.a), ('B', &self.b, &definition.b)]
        {
            let Some(bank) = change else { continue };
            let alg = side
                .algorithm
                .as_ref()
                .context("H90 Thru has no controls")?;
            let model = BOOK.code(alg.code).context("unknown H90 algorithm")?;
            ensure!(
                model.name == bank.algorithm && !bank.controls.is_empty(),
                "wrong H90 algorithm or empty control list on side {letter}"
            );
            for (name, value) in &bank.controls {
                let (index, field) = model
                    .controls
                    .iter()
                    .enumerate()
                    .find(|(_, f)| author::label(f) == *name)
                    .with_context(|| format!("unknown H90 control {letter}.{name}"))?;
                let requested = value
                    .as_f64()
                    .filter(|n| effects::valid(field, *n))
                    .with_context(|| format!("unsupported H90 value for {letter}.{name}"))?;
                let base = match alg.controls.get(field.key) {
                    Some(Scalar::Integer(n)) => *n as f32,
                    Some(Scalar::Float(n)) => *n as f32,
                    _ => anyhow::bail!("expected a numeric source control"),
                };
                edits.push(Knob {
                    side: letter,
                    model,
                    index,
                    base,
                    requested,
                });
            }
        }
        Ok(edits)
    }

    pub(in crate::h90) fn single(&self, definition: &Definition) -> Result<Option<Knob>> {
        if self.name.is_some() || !self.performance.is_empty() {
            return Ok(None);
        }
        let mut edits = self.knobs(definition)?;
        Ok(if edits.len() == 1 { edits.pop() } else { None })
    }
}

impl Definition {
    // An authored baseline may already include some unsaved changes.
    // Permit only those confirmed by this working reply. Leave every
    // other source field (including all assignments) in the comparison.
    pub(in crate::h90) fn check_working_base(
        &self,
        saved: &Self,
        deltas: &[crate::h90::comparison::Difference],
    ) -> Result<()> {
        let mut checked = saved.clone();
        for diff in deltas {
            let (from, to) = match diff.side {
                'A' => (&self.a, &mut checked.a),
                'B' => (&self.b, &mut checked.b),
                _ => anyhow::bail!("unknown H90 side"),
            };
            let Some(v) = from
                .algorithm
                .as_ref()
                .and_then(|a| a.controls.get(diff.key))
            else {
                anyhow::bail!("H90 source differs from working side");
            };
            let value = match v {
                Scalar::Float(n) => *n as f32,
                Scalar::Integer(n) => *n as f32,
                _ => anyhow::bail!("unverified H90 value type"),
            };
            if value == diff.working {
                let alg = to
                    .algorithm
                    .as_mut()
                    .context("missing saved H90 algorithm")?;
                alg.controls.insert(diff.key.to_string(), v.clone());
            }
        }
        ensure!(
            self == &checked,
            "source differs from the selected H90 program or its checked working controls"
        );
        Ok(())
    }

    pub(crate) fn vary(&mut self, changes: Changes) -> Result<()> {
        ensure!(
            changes.name.is_some()
                || changes.a.is_some()
                || changes.b.is_some()
                || !changes.performance.is_empty(),
            "empty H90 variation"
        );
        let edits = changes
            .knobs(self)?
            .into_iter()
            .map(|v| {
                (
                    format!("{}.{}", v.side, v.model.controls[v.index].key),
                    v.requested,
                )
            })
            .collect::<BTreeMap<_, _>>();
        if let Some(name) = changes.name {
            self.name = name;
        }
        self.set_controls(&edits.iter().map(|(k, v)| (k.as_str(), *v)).collect())?;
        for (key, value) in changes.performance {
            self.vary_performance(&key, &value)?;
        }
        Ok(())
    }
}
