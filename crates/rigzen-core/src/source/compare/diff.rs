//! Compare two validated source revisions without access to any native
//! reference files. Compare declared links separately from candidate bytes.
use super::Changes;
use crate::source::{Source, resolve_collection};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// An immutable, validated side of a source diff. No external references
/// are resolved except through an explicit collection reader.
pub struct RevisionSnapshot {
    members: BTreeMap<String, Vec<u8>>,
    mapping: Value,
    report: Value,
    candidates: BTreeMap<(String, String), String>,
    collection: bool,
}

fn keys<'a>(a: &'a Value, b: &'a Value) -> Result<BTreeSet<&'a String>> {
    let a = a.as_object().context("missing earlier collection rows")?;
    let b = b.as_object().context("missing later collection rows")?;
    Ok(a.keys().chain(b.keys()).collect())
}

pub(in crate::source) fn affected(a: &Value, b: &Value) -> Result<(Vec<String>, Vec<u8>)> {
    let changed = |section: &str| -> Result<Vec<String>> {
        Ok(keys(&a[section], &b[section])?
            .into_iter()
            .filter(|&id| {
                a[section][id]["definition_sha256"] != b[section][id]["definition_sha256"]
            })
            .cloned()
            .collect())
    };
    let presets = changed("presets")?;
    let mut slots = changed("programs")?
        .into_iter()
        .map(|s| s.parse::<u8>())
        .collect::<Result<Vec<_>, _>>()?;
    slots.sort_unstable();
    Ok((presets, slots))
}

fn canonical(data: &[u8]) -> Result<Value> {
    // Only compare checked source data, omitting the derived checksum.
    // Normalize a missing default-valued PC field, retaining the message.
    let source = Source::parse(data)?;
    let mut doc: Value = serde_json::from_slice(&serde_json::to_vec(&source)?)?;
    let obj = doc.as_object_mut().context("expected a source object")?;
    obj.remove("protected_sha256");
    obj.remove("pairings");
    Ok(doc)
}

impl RevisionSnapshot {
    pub fn source(bytes: Vec<u8>) -> Result<Self> {
        let built = Source::parse(&bytes)?.build()?;
        let mut candidates = BTreeMap::new();
        for role in ["qc", "h90", "manual_h90"] {
            if let Some(hash) = built.report[role]["sha256"].as_str() {
                let kind = if role == "qc" { "qc" } else { "h90" };
                candidates.insert((kind.into(), role.into()), hash.into());
            }
        }
        Ok(Self {
            members: BTreeMap::from([(String::new(), bytes)]),
            mapping: built.report["pairings"].clone(),
            report: built.report,
            candidates,
            collection: false,
        })
    }

    pub fn collection(bytes: &[u8], mut read: impl FnMut(&str) -> Result<Vec<u8>>) -> Result<Self> {
        let mut members = BTreeMap::new();
        let mut total = bytes.len();
        let report = resolve_collection(bytes, None, |name| {
            let data = read(name)?;
            crate::check_size(&data)?;
            total += data.len();
            ensure!(
                total <= 64 * 1024 * 1024,
                "collection diff exceeds 64 MiB per revision"
            );
            members.insert(name.into(), data.clone());
            Ok(data)
        })?
        .report;
        let mut mapping = json!({"channel":report["channel"],"first_pc":report["first_pc"],
            "presets":{},"programs":{}});
        let mut candidates = BTreeMap::new();
        for (section, device) in [("presets", "qc"), ("programs", "h90")] {
            for (id, row) in report[section]
                .as_object()
                .context("missing collection rows")?
            {
                let hash = row["candidate"]["sha256"]
                    .as_str()
                    .context("missing candidate digest")?;
                candidates.insert((device.into(), id.clone()), hash.into());
                mapping[section][id] = if device == "qc" {
                    json!({"file":row["file"],"pairings":row["pairings"]})
                } else {
                    row["file"].clone()
                };
            }
        }
        Ok(Self {
            members,
            mapping,
            report,
            candidates,
            collection: true,
        })
    }

    fn contents(&self) -> Vec<(&str, &str)> {
        let mut items = self
            .candidates
            .iter()
            .map(|((device, _), hash)| (device.as_str(), hash.as_str()))
            .collect::<Vec<_>>();
        items.sort_unstable();
        items
    }

    fn summary(&self) -> Value {
        let key = if self.collection {
            "collection_sha256"
        } else {
            "definition_sha256"
        };
        json!({"sha256":self.report[key],"candidate_count":self.candidates.len(),
               "blockers":self.report["blockers"]})
    }

    pub fn diff(&self, after: &Self) -> Result<Value> {
        ensure!(
            self.collection == after.collection,
            "compare two sources or two collections"
        );
        let mut changes = Changes {
            revision: true,
            ..Default::default()
        };
        let binding = if self.collection {
            "/index"
        } else {
            "/pairings"
        };
        changes.walk(binding, Some(&self.mapping), Some(&after.mapping));
        let mut changed = vec![];
        let mut added = vec![];
        let mut removed = vec![];
        let names: BTreeSet<_> = self.members.keys().chain(after.members.keys()).collect();
        for name in names {
            let path = if self.collection {
                format!("/members/{name}")
            } else {
                String::new()
            };
            let a = self.members.get(name);
            let b = after.members.get(name);
            if a == b {
                continue;
            }
            match (a, b) {
                (Some(a), Some(b)) => {
                    let start = changes.total;
                    changes.walk(&path, Some(&canonical(a)?), Some(&canonical(b)?));
                    if start != changes.total {
                        changed.push(name);
                    }
                }
                _ => {
                    // Name additions and removals explicitly. Never dump a
                    // whole program or preset in a single difference row.
                    if a.is_none() {
                        added.push(name);
                    } else {
                        removed.push(name);
                    }
                    let marker = json!({"member":name});
                    changes.walk(&path, a.map(|_| &marker), b.map(|_| &marker));
                }
            }
        }
        let mut report = json!({"format":"rigzen.source-diff","version":1,"offline_only":true,
            "hardware_ready":false,"collection":self.collection,"before":self.summary(),"after":after.summary(),
            "definition_match":changes.total==0,"mapping_match":self.mapping==after.mapping,
            "candidate_contents_match":self.contents()==after.contents(),
            "candidates_by_target_match":self.candidates==after.candidates,
            "difference_count":changes.total,"truncated":changes.rows.len()<changes.total,
            "differences":changes.rows});
        if self.collection {
            let (presets, slots) = affected(&self.report, &after.report)?;
            report["collection_changes"] = json!({"affected_presets":presets,"affected_program_slots":slots,
                "changed_members":changed,"added_members":added,"removed_members":removed});
        }
        Ok(report)
    }
}
