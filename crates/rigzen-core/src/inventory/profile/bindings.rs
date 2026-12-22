//! Fingerprint each complete effect or QC model, including control order,
//! associated rules and shared layouts. Program-level proof depends on the
//! whole device profile. Revision-only changes do not alter the rules.
use super::*;

pub(super) struct Bindings {
    shared: String,
    models: BTreeMap<String, String>,
    full: String,
}

type Parts = BTreeMap<String, BTreeMap<String, Vec<Value>>>;

fn part(parts: &mut Parts, name: &str, section: &str, data: Value) {
    parts
        .entry(name.into())
        .or_default()
        .entry(section.into())
        .or_default()
        .push(data);
}

fn qc(shared: &mut BTreeMap<String, Value>, parts: &mut Parts) -> Result<()> {
    let book = shared.get_mut("models").context("missing QC models")?;
    let layouts = book["layouts"].take();
    for model in book["models"]
        .take()
        .as_array()
        .context("missing QC model list")?
    {
        let id = model["id"]
            .as_u64()
            .context("missing QC model ID")?
            .to_string();
        let layout = layouts
            .as_array()
            .into_iter()
            .flatten()
            .find(|l| l["id"] == model["layout"]);
        part(parts, &id, "models", json!([model, layout]));
    }
    let rules = shared
        .get_mut("catalog_rules")
        .context("missing QC catalog rules")?;
    for group in ["excluded_models", "asset_loaders", "external_io"] {
        for model in rules[group].take().as_array().into_iter().flatten() {
            let id = model["id"]
                .as_u64()
                .context("missing QC rule ID")?
                .to_string();
            part(parts, &id, group, model.clone());
        }
    }
    Ok(())
}

fn h90(shared: &mut BTreeMap<String, Value>, parts: &mut Parts) -> Result<()> {
    for section in [
        "display",
        "display_working",
        "display_objects",
        "native_controls",
        "native_legacy",
        "native_profiles",
    ] {
        let Some(data) = shared.get_mut(section) else {
            continue;
        };
        let table = if section == "native_profiles" {
            &mut data["effects"]
        } else {
            data
        };
        for (name, value) in table
            .take()
            .as_object()
            .context("missing H90 effect table")?
        {
            part(parts, name, section, value.clone());
        }
    }
    for section in ["models", "domains", "menus", "activation", "assignments"] {
        let Some(data) = shared.get_mut(section) else {
            continue;
        };
        let table = if section == "models" {
            &mut data["algorithms"]
        } else {
            data
        };
        for record in table.take().as_array().context("missing H90 rules")? {
            let name = match section {
                "models" => &record["name"],
                "assignments" => &record[0],
                _ => &record["algorithm"],
            }
            .as_str()
            .context("missing H90 algorithm")?;
            part(parts, name, section, record.clone());
        }
    }
    Ok(())
}

impl Bindings {
    pub(super) fn new(profile: &DeviceProfile) -> Result<Self> {
        let mut shared = profile.sections.clone();
        let mut parts = Parts::new();
        match profile.device.as_str() {
            "qc" => qc(&mut shared, &mut parts)?,
            "h90" => h90(&mut shared, &mut parts)?,
            _ => anyhow::bail!("unknown device"),
        }
        let base = (&profile.device, &profile.firmware);
        let shared = hash(&(base, shared))?;
        let models = parts
            .into_iter()
            .map(|(name, part)| Ok((name, hash(&(&shared, part))?)))
            .collect::<Result<_>>()?;
        Ok(Self {
            shared,
            models,
            full: hash(&(base, &profile.sections))?,
        })
    }

    pub(super) fn for_row(&self, row: &Row) -> &str {
        if matches!(
            row.kind,
            "h90_save"
                | "h90_saved_control"
                | "qc_save"
                | "qc_saved_block"
                | "qc_chain"
                | "qc_structure"
        ) {
            return &self.full;
        }
        let key = if row.kind.starts_with("qc_") {
            row.id.split('/').nth(1).unwrap_or_default()
        } else {
            &row.model
        };
        self.models.get(key).unwrap_or(&self.shared)
    }
}

/// Profile declarations are useful before a player supplies any hardware
/// evidence. They cannot populate a trial queue or a supported operation.
pub(super) fn declarations(profile: &DeviceProfile) -> Result<Vec<Row>> {
    let book = &profile.sections["models"];
    let mut rows = vec![];
    let mut push = |id: String, model: &str, kind: &'static str, label: &str, metadata: Value| {
        rows.push(Row::new(
            id,
            kind,
            model,
            label,
            Stages {
                scene: if profile.device == "h90" {
                    NotApplicable
                } else {
                    Unverified
                },
                ..Stages::default()
            },
            "profile_declaration",
            metadata,
        ));
    };
    if profile.device == "qc" {
        for model in book["models"].as_array().context("missing QC models")? {
            let id = model["id"].as_u64().context("missing QC model ID")?;
            let name = model["name"].as_str().context("missing QC model name")?;
            let Some(layout) = book["layouts"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|l| l["id"] == model["layout"])
            else {
                continue;
            };
            for (index, field) in layout["controls"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
            {
                let label = field["name"].as_str().unwrap_or("Unlabeled control");
                push(
                    format!("qc/{id}/profile/{index}"),
                    name,
                    "qc_profile_control",
                    label,
                    json!({"model_id":id,"index":index,"layout":layout["id"],"role":model["role"],"domain":field["domain"]}),
                );
            }
        }
    } else {
        let mut working = BTreeMap::new();
        for section in ["domains", "menus"] {
            for item in profile.sections[section].as_array().into_iter().flatten() {
                if let (Some(name), Some(index)) =
                    (item["algorithm"].as_str(), item["index"].as_u64())
                {
                    working.insert((name, index as usize), item);
                }
            }
        }
        let native = profile.sections["native_profiles"]["effects"]
            .as_object()
            .context("missing H90 native effects")?;
        let standalone = book["algorithms"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| Some((m["name"].as_str()?, m)));
        for (name, layout) in native
            .iter()
            .map(|(n, l)| (n.as_str(), l))
            .chain(standalone)
        {
            let registered = layout["name"].is_string();
            let variant = if registered { "standalone" } else { "native" };
            for (index, field) in layout["controls"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
            {
                // A standalone registration and a distinct legacy layout can
                // share an algorithm name. Their knob orders need not agree.
                let rule = working
                    .get(&(name, index))
                    .copied()
                    .filter(|_| !registered || !native.contains_key(name));
                let label = rule
                    .and_then(|v| v["label"].as_str())
                    .or_else(|| field["name"].as_str())
                    .or_else(|| field["key"].as_str())
                    .or_else(|| field["object"].as_str())
                    .context("missing H90 control identity")?;
                let activation=profile.sections["activation"].as_array().into_iter().flatten()
                    .find(|r|r["algorithm"]==name && r["controls"].get(label).is_some())
                    .map(|r|json!({"control":r["selector"],"index":r["index"],"any_of":r["controls"][label]}));
                let domain = if registered {
                    json!({"min":field["min"],"max":field["max"],"unit":field["unit"],"choices":field["choices"],"labels":field["labels"]})
                } else {
                    json!(rule)
                };
                push(
                    format!("h90/profile/{variant}/{name}/{index}"),
                    name,
                    "h90_profile_control",
                    label,
                    json!({"index":index,"variant":variant,"domain":domain,"activation":activation}),
                );
            }
        }
    }
    rows.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(rows)
}
