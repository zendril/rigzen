//! Resolve the named knobs and mapping addresses through the same registry
//! and endpoint checks used in full source files and source proposals.
use super::*;
use crate::h90::{effects, models::BOOK};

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

impl Definition {
    pub(crate) fn vary(&mut self, changes: Changes) -> Result<()> {
        ensure!(
            changes.name.is_some()
                || changes.a.is_some()
                || changes.b.is_some()
                || !changes.performance.is_empty(),
            "empty H90 variation"
        );
        if let Some(name) = changes.name {
            self.name = name;
        }
        let mut edits = BTreeMap::new();
        for (letter, change, side) in [('A', changes.a, &self.a), ('B', changes.b, &self.b)] {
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
            for (name, value) in bank.controls {
                let field = model
                    .controls
                    .iter()
                    .find(|f| author::label(f) == name)
                    .with_context(|| format!("unknown H90 control {letter}.{name}"))?;
                let number = value
                    .as_f64()
                    .filter(|n| effects::valid(field, *n))
                    .with_context(|| format!("unsupported H90 value for {letter}.{name}"))?;
                edits.insert(format!("{letter}.{}", field.key), number);
            }
        }
        self.set_controls(&edits.iter().map(|(k, v)| (k.as_str(), *v)).collect())?;
        for (key, value) in changes.performance {
            self.revise_performance(&key, &value)?;
        }
        Ok(())
    }
}
