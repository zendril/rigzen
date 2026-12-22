//! Offline migration of an editable definition. The input and result are
//! plain documents. No session, trial evidence or saved-state identity can
//! be transferred by a mapping.
use super::{DeviceProfile, section, strict_json};
use crate::{digest, qc::Catalog, source::change_document};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

mod h90;
mod qc;
#[cfg(test)]
mod tests;

type Renames = BTreeMap<String, String>;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Mapping {
    format: String,
    version: u8,
    from_sha256: String,
    to_sha256: String,
    from_catalog_sha256: Option<String>,
    to_catalog_sha256: Option<String>,
    models: Vec<Rule>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    from: Value,
    to: Value,
    #[serde(default)]
    controls: Renames,
}

struct Migration<'a> {
    from: &'a Value,
    to: &'a Value,
    active: Value,
    rules: &'a [Rule],
    used: BTreeMap<String, String>,
    changes: Vec<Value>,
}

fn rows<'a>(book: &'a Value, key: &str) -> Result<&'a [Value]> {
    book[key]
        .as_array()
        .map(Vec::as_slice)
        .with_context(|| format!("missing {key}"))
}

fn find<'a>(book: &'a Value, table: &str, field: &str, key: &Value) -> Result<&'a Value> {
    rows(book, table)?
        .iter()
        .find(|row| row[field] == *key)
        .with_context(|| format!("missing {table} entry for {key}"))
}

fn text<'a>(row: &'a Value, field: &str) -> Result<&'a str> {
    row[field]
        .as_str()
        .with_context(|| format!("expected {field}"))
}

// Compare everything except the properties dealt with separately. A new
// unrecognized field cannot silently acquire migration semantics.
fn except(row: &Value, fields: &[&str]) -> Value {
    let mut copy = row.clone();
    if let Some(obj) = copy.as_object_mut() {
        for field in fields {
            obj.remove(*field);
        }
    }
    copy
}

impl Migration<'_> {
    fn target(&self, key: &Value) -> Value {
        self.rules
            .iter()
            .find(|r| r.from == *key)
            .map_or(key, |r| &r.to)
            .clone()
    }

    // Every rule must account for the exact display-key changes in a
    // checked layout. It cannot move a value to a different control.
    fn approve(
        &mut self,
        at: &str,
        key: &Value,
        before: &Value,
        after: &Value,
        keys: &Renames,
    ) -> Result<()> {
        let target = self.target(key);
        let source = key.to_string();
        let dest = target.to_string();
        ensure!(
            !self
                .used
                .iter()
                .any(|(old, new)| *old != source && *new == dest),
            "multiple models mapped to {target}"
        );
        self.used.insert(source, dest);
        let rule = self.rules.iter().find(|r| r.from == *key);
        if *key == target && before == after && keys.is_empty() {
            ensure!(rule.is_none(), "unnecessary mapping for {key}");
            return Ok(());
        }
        let rule = rule.with_context(|| format!("review a mapping for {key} at {at}"))?;
        ensure!(
            rule.controls == *keys,
            "control mapping differs at {at}, expected {}",
            json!(keys)
        );
        self.changes
            .push(json!({"kind":"rename","at":at,"from":key,"to":target,
            "old_name":before,"new_name":after,"controls":keys}));
        Ok(())
    }
}

// Apply all renames simultaneously, including swaps. A target spelling
// presented as a source key must never make an invalid request valid.
fn rename(table: &mut Value, keys: &Renames) -> Result<()> {
    if keys.is_empty() {
        return Ok(());
    }
    let table = table
        .as_object_mut()
        .context("expected a table of settings")?;
    for (name, value) in std::mem::take(table) {
        let target = keys.get(&name);
        ensure!(
            target.is_some() || !keys.values().any(|v| *v == name),
            "unknown source key {name}"
        );
        let new = target.cloned().unwrap_or(name);
        ensure!(
            table.insert(new.clone(), value).is_none(),
            "conflicting settings for {new}"
        );
    }
    Ok(())
}

fn catalog(bytes: &[u8], profile: &DeviceProfile) -> Result<Catalog> {
    let doc = strict_json(bytes)?;
    ensure!(
        doc["firmware"] == profile.firmware,
        "QC catalog firmware differs from profile"
    );
    Catalog::load(bytes)
}

/// Validate both profiles, the exact mapping and the complete definition.
/// An error blocks the entire migration. The caller may export the checked
/// YAML or JSON to a new private file after review.
pub fn preview(
    from: &DeviceProfile,
    to: &DeviceProfile,
    definition: &[u8],
    mapping: Option<&[u8]>,
    catalogs: Option<(&[u8], &[u8])>,
) -> Result<Value> {
    from.validate()?;
    to.validate()?;
    ensure!(
        from.device == to.device,
        "migration requires two profiles for one device"
    );
    ensure!(
        from.device == "qc" || catalogs.is_none(),
        "catalogs are only for QC drafts"
    );
    if from.device == "qc" {
        let active: Value = serde_json::from_str(section("qc", "catalog_rules"))?;
        for p in [from, to] {
            ensure!(
                except(&p.sections["catalog_rules"], &["firmware"])
                    == except(&active, &["firmware"]),
                "QC catalog rules changed. Recheck control units and dependencies before migrating"
            );
        }
    }
    let catalogs = catalogs
        .map(|(a, b)| -> Result<_> { Ok((catalog(a, from)?, catalog(b, to)?)) })
        .transpose()?;
    let from_catalog = catalogs.as_ref().map(|pair| pair.0.draft_sha());
    let to_catalog = catalogs.as_ref().map(|pair| pair.1.draft_sha());
    let from_sha = from.sha256();
    let to_sha = to.sha256();
    let mapping: Option<Mapping> = mapping.map(change_document).transpose()?;
    if let Some(mapping) = &mapping {
        ensure!(
            mapping.format == "rigzen.tone-migration"
                && mapping.version == 1
                && mapping.from_sha256 == from_sha
                && mapping.to_sha256 == to_sha
                && mapping.from_catalog_sha256.as_deref() == from_catalog
                && mapping.to_catalog_sha256.as_deref() == to_catalog,
            "mapping does not match the selected profile and catalog versions"
        );
        let mut seen = BTreeSet::new();
        ensure!(
            mapping
                .models
                .iter()
                .all(|r| seen.insert(r.from.to_string())),
            "duplicate model in migration mapping"
        );
    }
    let rules = mapping.as_ref().map_or(&[][..], |m| &m.models);
    let mut plan = Migration {
        from: from
            .sections
            .get("models")
            .context("missing source models")?,
        to: to.sections.get("models").context("missing target models")?,
        active: serde_json::from_str(section(&from.device, "models"))?,
        rules,
        used: BTreeMap::new(),
        changes: Vec::new(),
    };
    let original: Value = change_document(definition)?;
    let mut candidate = original.clone();
    let operation = match from.device.as_str() {
        "qc" => qc::migrate(&mut plan, &mut candidate, catalogs.as_ref())?,
        "h90" => h90::migrate(&mut plan, &mut candidate, from, to)?,
        _ => anyhow::bail!("unsupported migration device"),
    };
    ensure!(
        rules
            .iter()
            .all(|rule| plan.used.contains_key(&rule.from.to_string())),
        "mapping includes an unused model"
    );
    let yaml = serde_saphyr::to_string(&candidate)?;
    ensure!(
        change_document::<Value>(yaml.as_bytes())? == candidate
            && change_document::<Value>(&serde_json::to_vec_pretty(&candidate)?)? == candidate,
        "migration would change a setting during export"
    );
    let mut report = json!({
        "format":"rigzen.tone-migration.preview","version":1,
        "status":if candidate == original {"unchanged"} else {"ready"},
        "device":from.device,"operation":operation,
        "from_sha256":from_sha,"to_sha256":to_sha,
        "from_catalog_sha256":from_catalog,"to_catalog_sha256":to_catalog,
        "source_sha256":digest(&serde_json::to_vec(&original)?),
        "changes":plan.changes,"definition":candidate,"yaml":yaml,
        "device_access":false,"device_write_allowed":false,"device_writes":0,
        "hardware_verified":false,"saved":false,"requires_new_preview":true
    });
    report["review_sha256"] = digest(&serde_json::to_vec(&report)?).into();
    Ok(report)
}
