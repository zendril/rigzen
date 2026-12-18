//! Tone-specific interpretation of the catalog's read-only declarations.
//! Authoring and preflight both depend on the same focused model check.
use super::*;
use anyhow::{Context, Result};

#[cfg(test)]
mod tests;

impl Parameter {
    fn annotate(&self, id: u32, i: usize, field: &mut Value) {
        // Only a matching declaration establishes the role of a scale token.
        // A string field or raw native position has no typed numeric default.
        let reviewed = field["status"] == "reviewed"
            && models::control(id, i).is_some_and(|c| !matches!(c.domain, Domain::Mic));
        let mut resolved = BTreeMap::new();
        let mut default = None;
        if reviewed {
            for key in ["min", "max", "skew"] {
                if let Some(token) = self.field(key)
                    && let Some(number) = catalog::constant(models::BOOK.firmware, token)
                {
                    resolved.insert(key, number);
                }
            }
            default = self.declared_default(id, i);
        }
        let status = match (&self.default, &default) {
            (None, _) => "missing",
            (_, Some(_)) => "declared",
            _ if reviewed => "unresolved",
            _ => "unverified",
        };
        field["default_status"] = status.into();
        field["default_value"] = default.unwrap_or_default();
        field["resolved_constants"] = json!(resolved);
    }
}

impl Repository {
    /// Compact tone discovery omits parameter details but checks each
    /// registered model as thoroughly as tone_dependencies does.
    pub(crate) fn tone_catalog(&self, query: Option<u32>) -> Result<Value> {
        let mut view = self.discover(query)?;
        let index = self
            .index
            .as_ref()
            .context("unrecognized QC target model catalog")?;
        for row in view["models"]
            .as_array_mut()
            .context("missing QC model list")?
        {
            if row["registered"] != true {
                continue;
            }
            let id = row["id"]
                .as_u64()
                .context("missing QC model ID")?
                .try_into()?;
            if row["status"] == "name_and_count_only" {
                let mut detail = self.discover(Some(id))?;
                *row = detail["models"]
                    .get_mut(0)
                    .context("missing QC model")?
                    .take();
            }
            if row["status"] == "unresolved_inheritance" {
                row["conflict"] = row["status"].clone();
                row["has_plugin_dependency"] = Value::Null;
                continue;
            }
            let model = models::model(id).context("unknown QC model")?;
            let controls = models::fields(id).context("unknown QC layout")?;
            let identity_issue = if row["name"] != model.name {
                Some("model_name")
            } else if row["parameter_count"] != controls.len() {
                Some("parameter_count")
            } else {
                None
            };
            if let Some(issue) = identity_issue {
                row["conflict"] = issue.into();
            } else if let Some(fields) = row["controls"].as_array()
                && let Some(reason) = fields.iter().enumerate().find_map(|(i, field)| {
                    field["conflict"]
                        .as_str()
                        .map(|issue| format!("param[{i}].{issue}"))
                })
            {
                row["conflict"] = reason.into();
            }
            if query.is_none() {
                row.as_object_mut()
                    .context("invalid QC model")?
                    .remove("controls");
                continue;
            }
            let layout = index.layout(id, &mut Vec::new())?;
            for (i, p) in layout.iter().enumerate() {
                let field = &mut row["controls"][i];
                if let Some(issue) = identity_issue {
                    field["status"] = "conflict".into();
                    field["conflict"] = issue.into();
                }
                p.annotate(id, i, field);
            }
        }
        Ok(view)
    }
}
