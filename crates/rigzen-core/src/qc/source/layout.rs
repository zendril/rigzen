//! The catalog counts only named controls. Installation also depends on
//! lane roles, the full tempo table, and one protected trailing field per
//! populated model. Preserve a different shape in a source, but never use it
//! to synthesize installation operations under this profile.
use super::{Definition, Model, States};
use crate::qc::evidence;
use serde_json::Value;

impl Definition {
    pub(crate) fn installation_layout_gaps(&self) -> Vec<String> {
        let mut gaps = vec![];
        inspect(&mut gaps, "tempo", &self.tempo_program, Some(25000));
        for (r, row) in self.rows.iter().enumerate() {
            for (role, model, expected) in [
                ("input", Some(&row.input), 28000),
                ("output", Some(&row.output), 23000),
                ("splitter", row.splitter.as_ref(), 10002),
                ("combined_splitter", row.combined_splitter.as_ref(), 10004),
                ("mixer", row.mixer.as_ref(), 11000),
            ] {
                if let Some(model) = model {
                    inspect(
                        &mut gaps,
                        &format!("R{}.{role}", r + 1),
                        model,
                        Some(expected),
                    );
                }
            }
            for (c, cell) in row.cells.iter().enumerate() {
                if let Some(cell) = cell {
                    inspect(
                        &mut gaps,
                        &format!("R{}C{}", r + 1, c + 1),
                        &cell.model,
                        None,
                    );
                }
            }
        }
        gaps
    }
}

fn inspect(gaps: &mut Vec<String>, address: &str, model: &Model, role: Option<u32>) {
    let id = model.id;
    let allowed = match role {
        Some(expected) => id == expected,
        None => !matches!(id, 28000 | 23000 | 10002 | 10004 | 11000 | 25000),
    };
    if !allowed {
        gaps.push(format!("{address}.unexpected_model_{id}"));
        return;
    }
    let expected = if id == 25000 {
        24
    } else if let Some(count) = evidence::count(id) {
        count + 1
    } else {
        gaps.push(format!("{address}.unknown_model_{id}"));
        return;
    };
    if model.parameters.len() != expected {
        gaps.push(format!(
            "{address}.parameter_count_{}_expected_{expected}",
            model.parameters.len()
        ));
        return;
    }
    for (i, p) in model.parameters.iter().enumerate() {
        if p.unit != "native" {
            continue;
        }
        let empty_string = matches!(
            (id, i),
            (12025 | 12033 | 12036, 19 | 20) | (12079 | 12081 | 32078, 29 | 30)
        );
        let valid = |v: &Value| {
            if empty_string {
                v.get("string_value").is_some_and(|s| s == "")
            } else {
                v.get("float_value")
                    .and_then(Value::as_f64)
                    .is_some_and(f64::is_finite)
            }
        };
        let trailing = id != 25000 && i + 1 == expected;
        let verified = match &p.values {
            States::Shared(v) => {
                valid(v)
                    && (!trailing
                        || (v["float_value"].as_f64() == Some(0.) && p.expression.is_none()))
            }
            States::Scenes(v) => !trailing && v.values().all(valid),
        };
        if !verified {
            gaps.push(format!("{address}.param[{i}].unverified_native_layout"));
        }
    }
}
