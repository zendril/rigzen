//! Optional private declarations. No working values, identities, saved
//! programs, operation receipts or device text are inputs to a profile.
use super::*;
use crate::device_profile::strict_json;

/// QC inputs are two saved catalogs. H90 inputs are two unfiltered
/// `tone models --h90 --capture` JSON reports. They remain separate from
/// the profile declarations and are never used to populate permissions.
pub fn observations(
    before: &DeviceProfile,
    after: &DeviceProfile,
    left: &[u8],
    right: &[u8],
) -> Result<Value> {
    check_pair(before, after)?;
    if before.device == "qc" {
        qc(before, after, left, right)
    } else {
        h90(before, after, left, right)
    }
}

fn qc(before: &DeviceProfile, after: &DeviceProfile, left: &[u8], right: &[u8]) -> Result<Value> {
    let catalog = |bytes: &[u8]| {
        strict_json(bytes)?;
        crate::qc::Catalog::load(bytes)
    };
    // Catalog::diff resolves inherited fields and plugin dependencies and
    // retains unresolved layouts. Never compare raw repository payloads.
    let delta = catalog(left)?.diff(&catalog(right)?)?;
    ensure!(
        delta["before"]["firmware"] == before.firmware
            && delta["after"]["firmware"] == after.firmware,
        "QC catalog firmware does not match its profile"
    );
    let mut out = Changes::default();
    for change in ["added", "removed"] {
        for id in array(&delta[change])? {
            out.record("model", change, json!({"model":id}))?;
        }
    }
    for (id, row) in object(&delta["changed"])? {
        let model: u32 = id.parse()?;
        out.record(
            "model",
            "changed",
            json!({"model":model,"declaration_changed":row["declaration_changed"],
            "dependencies_changed":row["dependencies_changed"]}),
        )?;
        for parameter in array(&row["parameters"])? {
            let change = if parameter["added"] == true {
                "added"
            } else if parameter["removed"] == true {
                "removed"
            } else {
                "changed"
            };
            out.record(
                "control",
                change,
                json!({"model":model,"index":parameter["index"],"fields":parameter["fields"]}),
            )?;
        }
    }
    for category in array(&delta["changed_categories"])? {
        out.record("category", "changed", json!({"category":category}))?;
    }
    let unresolved = array(&delta["unresolved_common_layouts"])?;
    if !unresolved.is_empty() {
        out.areas.insert("unresolved_layouts");
    }
    let mut report = out.report(OBSERVATIONS, before, after);
    report["source_observation"] = delta["before"].clone();
    report["target_observation"] = delta["after"].clone();
    report["declarations_equal"] = delta["declarations_equal"].clone();
    report["unresolved_count"] = json!(unresolved.len());
    report["unresolved_models"] = json!(unresolved.iter().take(MAX_ROWS).collect::<Vec<_>>());
    report["limits"] = json!([
        "Declared firmware may be user supplied",
        "A catalog does not establish installation, licensing, defaults on insertion, working behavior or persistence"
    ]);
    Ok(report)
}

struct Side {
    algorithm: String,
    tempo: Option<u64>,
    controls: BTreeMap<u64, Option<Value>>,
}

struct H90 {
    rows: Rows,
    sides: [Side; 2],
}

fn name(value: &Value) -> Result<&str> {
    value
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))
        .context("invalid H90 declaration name")
}

fn projection(profile: &DeviceProfile, bytes: &[u8]) -> Result<H90> {
    let data = strict_json(bytes)?;
    ensure!(
        data["format"] == "rigzen.h90.models"
            && data["version"] == 1
            && data["firmware"] == profile.firmware
            && data["current"]["source"] == "working_reply"
            && data["current"]["device_write_allowed"] == false,
        "expected an H90 working declaration report for the matching firmware"
    );
    let directory = object(&data["directory"])?;
    ensure!(
        (1..=256).contains(&directory.len())
            && data["coverage"]["effect_entries"] == directory.len()
            && object(&data["current"]["sides"])?.len() == 2,
        "supply unfiltered H90 working declarations"
    );
    let mut rows = Rows::default();
    let mut seen = BTreeSet::new();
    for (algorithm, entry) in directory {
        ensure!(
            seen.insert(algorithm.trim().to_lowercase())
                && !algorithm.trim().is_empty()
                && algorithm.len() <= 256
                && !algorithm.chars().any(char::is_control)
                && entry["observed_class"].as_u64().is_some_and(|n| n <= 255)
                && entry["has_default"].is_boolean(),
            "invalid H90 directory entry"
        );
        let mut groups = Vec::new();
        if let Some(list) = entry.get("control_groups") {
            for group in array(list)? {
                let names = array(&group["objects"])?
                    .iter()
                    .map(name)
                    .collect::<Result<Vec<_>>>()?;
                groups.push(json!({"name":name(&group["name"])?,"objects":names}));
            }
        }
        rows.add("directory","algorithm",algorithm,"",json!({
            "observed_class":entry["observed_class"],"has_default":entry["has_default"],"control_groups":groups
        }))?;
    }
    let side = |key: &str, bank: u64| -> Result<Side> {
        let side = &data["current"]["sides"][key];
        let algorithm = name(&side["algorithm"])?;
        ensure!(
            directory.contains_key(algorithm)
                && side["tempo_mode"]["address"] == json!([bank, 4, 4]),
            "unknown H90 algorithm or tempo address"
        );
        let mut controls = BTreeMap::new();
        for row in array(&side["controls"])? {
            let index = row["index"].as_u64().context("missing H90 control index")?;
            ensure!(
                index < 1024
                    && row["address"] == json!([bank, 6, index])
                    && !controls.contains_key(&index),
                "invalid or duplicate H90 working address"
            );
            let declaration = &row["declaration"];
            let item = match row["status"].as_str() {
                Some("unresolved") => None,
                Some("observed_only" | "registered") => {
                    ensure!(
                        object(declaration)?.iter().all(|(k, v)| {
                            matches!(
                                k.as_str(),
                                "min"
                                    | "max"
                                    | "resolution"
                                    | "default"
                                    | "choice_labels"
                                    | "steps"
                                    | "widget"
                                    | "enabled"
                                    | "choice_values"
                            ) && (v.is_number() || v.as_str().is_some_and(|s| s.len() <= 2048))
                        }),
                        "unsupported H90 observation field"
                    );
                    if let (Some(lo), Some(hi)) = (declaration.get("min"), declaration.get("max")) {
                        ensure!(
                            lo.as_f64().zip(hi.as_f64()).is_some_and(|(x, y)| x <= y),
                            "invalid H90 declaration bounds"
                        );
                    }
                    let tag = &row["tag"];
                    let label = &row["label"];
                    if tag.is_null() && label.is_null() {
                        None
                    } else {
                        for field in [tag, label].into_iter().filter(|v| !v.is_null()) {
                            name(field)?;
                        }
                        Some(json!({"tag":tag,"label":label,"declaration":declaration}))
                    }
                }
                _ => anyhow::bail!("unknown H90 declaration status"),
            };
            controls.insert(index, item);
        }
        Ok(Side {
            algorithm: algorithm.into(),
            tempo: side["tempo_mode"]["code"].as_u64(),
            controls,
        })
    };
    Ok(H90 {
        rows,
        sides: [side("A", 0)?, side("B", 1)?],
    })
}

fn h90(before: &DeviceProfile, after: &DeviceProfile, left: &[u8], right: &[u8]) -> Result<Value> {
    let mut a = projection(before, left)?;
    let mut b = projection(after, right)?;
    let mut unavailable = vec![];
    let mut compared = vec![];
    let mut unresolved = 0;
    for ((x, y), side) in a.sides.iter().zip(&b.sides).zip(["A", "B"]) {
        if x.algorithm != y.algorithm || x.tempo.is_none() || x.tempo != y.tempo {
            unavailable.push(side);
            continue;
        }
        compared.push(side);
        let indices: BTreeSet<_> = x.controls.keys().chain(y.controls.keys()).collect();
        for index in indices {
            let l = x.controls.get(index);
            let r = y.controls.get(index);
            if matches!(l, Some(None)) || matches!(r, Some(None)) {
                unresolved += 1;
                continue;
            }
            for (rows, control) in [(&mut a.rows, l), (&mut b.rows, r)] {
                if let Some(Some(c)) = control {
                    rows.add(side, "control", &x.algorithm, &index.to_string(), c.clone())?;
                }
            }
        }
    }
    let mut changes = a.rows.compare(&b.rows)?;
    let complete = unavailable.is_empty() && unresolved == 0;
    if !complete {
        changes.areas.insert("unresolved_or_unmatched_sides");
    }
    let mut report = changes.report(OBSERVATIONS, before, after);
    let summary = |profile: &DeviceProfile, raw: &[u8]| json!({"format":"rigzen.h90.models","firmware":profile.firmware,"sha256":crate::digest(raw)});
    report["source_observation"] = summary(before, left);
    report["target_observation"] = summary(after, right);
    report["declarations_equal"] = if complete || report["change_count"] != 0 {
        json!(report["change_count"] == 0)
    } else {
        Value::Null
    };
    report["compared_sides"] = json!(compared);
    report["incomparable_sides"] = json!(unavailable);
    report["unresolved_count"] = json!(unresolved);
    report["limits"] = json!([
        "Report firmware and labels are supplied text",
        "Only matching active algorithms, side and tempo modes support a working comparison",
        "Directory presence does not verify all control domains, saved values or edit eligibility"
    ]);
    Ok(report)
}
