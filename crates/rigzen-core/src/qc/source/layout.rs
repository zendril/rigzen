//! The catalog counts only named controls. Installation also depends on
//! lane roles, the full tempo table, and one protected trailing field per
//! populated model. Preserve a different shape in a source, but never use it
//! to synthesize installation operations under this profile.
use super::{Definition, Model, States};
use crate::qc::{
    evidence,
    models::{self, Domain, Role, lane},
};
use serde_json::Value;

impl Definition {
    pub(crate) fn installation_layout_gaps(&self) -> Vec<String> {
        let mut gaps = vec![];
        self.visit_layout(|at, m, role| inspect(&mut gaps, &at, m, role));
        gaps
    }

    pub(super) fn visit_layout(&self, mut visit: impl FnMut(String, &Model, Option<u32>)) {
        visit(
            "tempo".into(),
            &self.tempo_program,
            Some(models::BOOK.tempo.id),
        );
        for (r, row) in self.rows.iter().enumerate() {
            for (role, model, expected) in [
                ("input", Some(&row.input), lane(Role::Input)),
                ("output", Some(&row.output), lane(Role::Output)),
                ("splitter", row.splitter.as_ref(), lane(Role::Splitter)),
                (
                    "combined_splitter",
                    row.combined_splitter.as_ref(),
                    lane(Role::CombinedSplitter),
                ),
                ("mixer", row.mixer.as_ref(), lane(Role::Mixer)),
            ] {
                if let Some(model) = model {
                    visit(format!("R{}.{role}", r + 1), model, Some(expected));
                }
            }
            for (c, cell) in row.cells.iter().enumerate() {
                if let Some(cell) = cell {
                    visit(format!("R{}C{}", r + 1, c + 1), &cell.model, None);
                }
            }
        }
    }
}

fn inspect(gaps: &mut Vec<String>, address: &str, model: &Model, role: Option<u32>) {
    let id = model.id;
    let allowed = match role {
        Some(expected) => id == expected,
        None => {
            id != models::BOOK.tempo.id && models::model(id).is_none_or(|m| m.role == Role::Cell)
        }
    };
    if !allowed {
        gaps.push(format!("{address}.unexpected_model_{id}"));
        return;
    }
    let expected = if id == models::BOOK.tempo.id {
        models::BOOK.tempo.fields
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
        let empty_string = models::control(id, i).is_some_and(|c| {
            matches!(
                c.domain,
                Domain::Native {
                    empty_string: true,
                    ..
                }
            )
        });
        let valid = |v: &Value| {
            if empty_string {
                v.get("string_value").is_some_and(|s| s == "")
            } else {
                v.get("float_value")
                    .and_then(Value::as_f64)
                    .is_some_and(f64::is_finite)
            }
        };
        let trailing = id != models::BOOK.tempo.id && i + 1 == expected;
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
