//! Index declarations by device identity, never by their incidental order
//! in a JSON file. Ordered native control addresses are part of the data.
use super::*;

#[derive(Eq, PartialEq, Ord, PartialOrd, serde::Serialize)]
struct Key {
    section: String,
    kind: &'static str,
    owner: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    key: String,
}

#[derive(Default)]
pub(super) struct Rows {
    data: BTreeMap<Key, Value>,
    layouts: BTreeMap<String, BTreeSet<u64>>,
}

fn id(value: &Value) -> Result<String> {
    if let Some(n) = value.as_u64() {
        return Ok(n.to_string());
    }
    Ok(value
        .as_str()
        .context("missing declaration identity")?
        .to_owned())
}

impl Rows {
    pub(super) fn add(
        &mut self,
        section: &str,
        kind: &'static str,
        owner: &str,
        key: &str,
        value: Value,
    ) -> Result<()> {
        let address = Key {
            section: section.into(),
            kind,
            owner: owner.into(),
            key: key.into(),
        };
        ensure!(
            self.data.insert(address, value).is_none(),
            "duplicate {section} declaration identity"
        );
        Ok(())
    }

    fn qc(&mut self, models: &Value) -> Result<()> {
        for row in array(&models["models"])? {
            let owner = id(&row["id"])?;
            self.layouts
                .entry(id(&row["layout"])?)
                .or_default()
                .insert(row["id"].as_u64().context("invalid QC model ID")?);
            let mut model = row.clone();
            if let Some(claim) = object_mut(&mut model)?.remove("readback") {
                self.add("models", "evidence", &owner, "readback", claim)?;
            }
            self.add("models", "model", &owner, "", model)?;
        }
        for layout in array(&models["layouts"])? {
            let owner = id(&layout["id"])?;
            for (i, control) in array(&layout["controls"])?.iter().enumerate() {
                self.add("models", "control", &owner, &i.to_string(), control.clone())?;
            }
        }
        for entry in array(&models["constants"])? {
            self.add(
                "models",
                "constant",
                &id(&entry["name"])?,
                "",
                entry.clone(),
            )?;
        }
        self.add("models", "layout", "tempo", "", models["tempo"].clone())
    }

    fn h90(&mut self, models: &Value) -> Result<()> {
        for entry in array(&models["algorithms"])? {
            let owner = id(&entry["name"])?;
            let mut model = entry.clone();
            let fields = object_mut(&mut model)?;
            let initial = fields.remove("initial").unwrap_or_default();
            fields.remove("controls");
            if let Some(trial) = fields
                .get_mut("working_mix_trial")
                .and_then(Value::as_object_mut)
                && let Some(claim) = trial.remove("verified_percent")
            {
                self.add("models", "evidence", &owner, "verified_percent", claim)?;
            }
            for (i, control) in array(&entry["controls"])?.iter().enumerate() {
                let key = id(&control["key"])?;
                let mut field = control.clone();
                field["ordinal"] = json!(i);
                if let Some(value) = initial.get(&key) {
                    field["initial"] = value.clone();
                }
                self.add("models", "control", &owner, &key, field)?;
            }
            self.add("models", "algorithm", &owner, "", model)?;
        }
        self.add(
            "models",
            "algorithm",
            &id(&models["thru"]["name"])?,
            "",
            models["thru"].clone(),
        )?;
        for entry in array(&models["settings"])? {
            self.add("models", "setting", &id(&entry["key"])?, "", entry.clone())?;
        }
        for entry in array(&models["layouts"])? {
            let owner = id(&entry["recipe"])?;
            let mut layout = entry.clone();
            for key in ["working_readback", "creation_readback"] {
                if let Some(claim) = object_mut(&mut layout)?.remove(key) {
                    self.add("models", "evidence", &owner, key, claim)?;
                }
            }
            self.add("models", "layout", &owner, "", layout)?;
        }
        self.add(
            "models",
            "evidence",
            "series_creation_trials",
            "",
            models["series_creation_trials"].clone(),
        )
    }

    fn effects(&mut self, section: &str, effects: &Value) -> Result<()> {
        for (owner, entry) in object(effects)? {
            let mut effect = entry.clone();
            for group in ["controls", "fields", "objects"] {
                let Some(controls) = object_mut(&mut effect)?.remove(group) else {
                    continue;
                };
                match controls {
                    Value::Array(a) => {
                        for (index, c) in a.into_iter().enumerate() {
                            self.add(section, "control", owner, &index.to_string(), c)?;
                        }
                    }
                    Value::Object(o) => {
                        for (key, c) in o {
                            self.add(section, "control", owner, &key, c)?;
                        }
                    }
                    _ => anyhow::bail!("invalid {section} controls"),
                }
            }
            self.add(section, "algorithm", owner, "", effect)?;
        }
        Ok(())
    }

    pub(super) fn index(profile: &DeviceProfile, changed: &[&str]) -> Result<Self> {
        let mut rows = Self::default();
        for &name in changed {
            let data = profile
                .sections
                .get(name)
                .context("missing comparison section")?;
            match name {
                "models" if profile.device == "qc" => rows.qc(data)?,
                "models" => rows.h90(data)?,
                "native_profiles" => rows.effects(name, &data["effects"])?,
                "display" | "display_objects" | "display_working" | "native_controls"
                | "native_legacy" => rows.effects(name, data)?,
                "domains" | "menus" | "activation" => {
                    for row in array(data)? {
                        rows.add(
                            name,
                            "control",
                            &id(&row["algorithm"])?,
                            &id(&row["index"])?,
                            row.clone(),
                        )?;
                    }
                }
                "assignments" => {
                    for row in array(data)? {
                        rows.add(
                            name,
                            "assignment",
                            &id(&row[0])?,
                            &id(&row[1])?,
                            row[2].clone(),
                        )?;
                    }
                }
                _ => {
                    for (key, value) in object(data)? {
                        if key != "firmware" {
                            rows.add(name, "rule", key, "", value.clone())?;
                        }
                    }
                }
            }
        }
        Ok(rows)
    }

    pub(super) fn compare(&self, next: &Self) -> Result<Changes> {
        let mut changes = Changes::default();
        let keys: BTreeSet<_> = self.data.keys().chain(next.data.keys()).collect();
        for key in keys {
            let (a, b) = (self.data.get(key), next.data.get(key));
            if a == b {
                continue;
            }
            let change = match (a, b) {
                (None, _) => "added",
                (_, None) => "removed",
                _ => "changed",
            };
            let mut entry = serde_json::to_value(key)?;
            let mut fields = BTreeSet::new();
            if let (Some(x), Some(y)) = (a, b) {
                changed_fields("", x, y, &mut fields);
            }
            if key.kind == "control" && key.section == "models" {
                let models: BTreeSet<_> = self
                    .layouts
                    .get(&key.owner)
                    .into_iter()
                    .chain(next.layouts.get(&key.owner))
                    .flatten()
                    .collect();
                if !models.is_empty() {
                    entry["affected_model_count"] = json!(models.len());
                    entry["affected_models"] = json!(models.iter().take(32).collect::<Vec<_>>());
                }
            }
            entry["fields"] = json!(fields.iter().take(32).collect::<Vec<_>>());
            entry["field_count"] = json!(fields.len());
            for (side, value) in [("before", a), ("after", b)] {
                if let Some(value) = value {
                    let bytes = serde_json::to_vec(value)?;
                    entry[side] = if bytes.len() <= 512 {
                        value.clone()
                    } else {
                        json!({"sha256":crate::digest(&bytes),"bytes":bytes.len(),"omitted":true})
                    };
                }
            }
            changes.record(key.kind, change, entry)?;
        }
        Ok(changes)
    }
}

fn changed_fields(prefix: &str, a: &Value, b: &Value, names: &mut BTreeSet<String>) {
    if a == b {
        return;
    }
    let (Some(left), Some(right)) = (a.as_object(), b.as_object()) else {
        names.insert(if prefix.is_empty() {
            "value".into()
        } else {
            prefix.into()
        });
        return;
    };
    for key in left.keys().chain(right.keys()).collect::<BTreeSet<_>>() {
        let path = if prefix.is_empty() {
            key.clone()
        } else {
            format!("{prefix}.{key}")
        };
        if let (Some(x), Some(y)) = (left.get(key), right.get(key)) {
            changed_fields(&path, x, y, names);
        } else {
            names.insert(path);
        }
    }
}
