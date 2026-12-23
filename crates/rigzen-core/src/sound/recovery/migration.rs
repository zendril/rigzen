//! Compare the declarations used by this sound. Keep unrecognized drift
//! visible, including controller and construction tables outside "models".
use super::*;

fn profile(
    device: &'static str,
    target: Option<&DeviceProfile>,
    plan: &mut Plan,
) -> Result<(DeviceProfile, Value)> {
    let source = device_profile::current(device)?;
    let dest = target.unwrap_or(&source);
    ensure!(dest.device == device, "expected a {device} target profile");
    let from = source.summary()?;
    let to = if dest == &source {
        from.clone()
    } else {
        dest.summary()?
    };
    let compatible = dest.require_current().is_ok();
    if !compatible || dest != &source {
        plan.incompatible.insert(device);
    }
    if !compatible {
        plan.block(format!("Unsupported {device} firmware {}. Use {} or obtain reviewed support for the proposed release.",dest.firmware,source.firmware));
    }
    if to["requires_offline"] == true || from["requires_offline"] == true {
        plan.block(format!(
            "Review and qualify the changed {device} profile bindings before use."
        ));
    }
    if source.firmware != dest.firmware {
        plan.change(
            "firmware",
            device,
            json!(source.firmware),
            json!(dest.firmware),
            "Keep the original provenance. Check support and rebuild on a qualified profile.",
        );
    }
    let variant = if device == "qc" {
        "full_size_quad_cortex"
    } else {
        "h90"
    };
    Ok((
        source,
        json!({"variant":variant,"source":from,"target":to,
        "availability_verified":false,"firmware_detected":false}),
    ))
}

fn lookup<'a>(rows: &'a Value, field: &str, value: &Value) -> Option<&'a Value> {
    rows.as_array()?.iter().find(|r| r[field] == *value)
}

fn qc_model(profile: &DeviceProfile, id: u32) -> Value {
    let data = &profile.sections["models"];
    if data["tempo"]["id"] == id {
        return data["tempo"].clone();
    }
    let Some(row) = lookup(&data["models"], "id", &json!(id)) else {
        return Value::Null;
    };
    let mut model = row.clone();
    if let Some(layout) = lookup(&data["layouts"], "id", &row["layout"]) {
        model["controls"] = layout["controls"].clone();
    }
    model
}

fn catalog_identity(c: &qc::Catalog, profile: &DeviceProfile) -> Result<Value> {
    let summary = c.summary();
    ensure!(
        summary["firmware"] == profile.firmware,
        "QC catalog firmware differs from the selected profile"
    );
    Ok(
        json!({"firmware":summary["firmware"],"sha256":c.draft_sha(),
        "library_sha256":c.library().map(|l|l.summary()["sha256"].clone())}),
    )
}

fn catalog_row(c: &qc::Catalog, id: u32, which: &str, plan: &mut Plan) -> Value {
    match c.recovery_model(id) {
        Ok(row) => {
            if row["registry_status"] == "conflict" {
                plan.block(format!(
                    "Resolve the {which} QC catalog conflict with the active model {id} layout."
                ));
            }
            if row["plugin_dependencies"]
                .as_array()
                .is_some_and(|v| !v.is_empty())
            {
                plan.block(format!("Verify availability and entitlement for the plugin/SKU pairs required by QC model {id}."));
            }
            row
        }
        Err(_) => {
            plan.block(format!(
                "Supply a complete {which} QC catalog with model {id} and its parent layouts."
            ));
            Value::Null
        }
    }
}

pub(super) fn qc(review: &Review<'_>, needs: &Needs, plan: &mut Plan) -> Result<Value> {
    let (source, mut report) = profile("qc", review.qc_target, plan)?;
    let target = review.qc_target.unwrap_or(&source);
    report["catalog"] = json!(
        review
            .catalog
            .map(|c| catalog_identity(c, &source))
            .transpose()?
    );
    report["target_catalog"] = json!(
        review
            .target_catalog
            .map(|c| catalog_identity(c, target))
            .transpose()?
    );
    report["entitlements_verified"] = false.into();
    if review.catalog.is_none() && !needs.cells.is_empty() {
        plan.block("Supply the source QC catalog to identify inherited plugins and external I/O for grid models.".into());
    }
    let mut models = BTreeMap::new();
    for &id in &needs.models {
        let path = format!("qc/models/{id}");
        let old = qc_model(&source, id);
        let new = qc_model(target, id);
        compare(plan, &path, &old, &new);
        let mut item = json!({"profile":old});
        if needs.cells.contains(&id) {
            let before = review.catalog.map(|c| catalog_row(c, id, "source", plan));
            let after = review
                .target_catalog
                .map(|c| catalog_row(c, id, "destination", plan));
            if let (Some(a), Some(b)) = (&before, &after) {
                compare(plan, &format!("qc/catalog/{id}"), a, b);
            }
            if old.is_null() && before.as_ref().is_none_or(Value::is_null) {
                plan.block(format!("Identify the complete layout of QC model {id}."));
            }
            if old.is_null() && after.is_none() {
                plan.block(format!(
                    "Supply a destination QC catalog to check model {id}."
                ));
            }
            item["catalog"] = json!(before);
            item["target_plugin_dependencies"] =
                json!(after.as_ref().map(|v| &v["plugin_dependencies"]));
        }
        models.insert(id, item);
    }
    report["models"] = json!(models);
    compare(
        plan,
        "qc/constants",
        &source.sections["models"]["constants"],
        &target.sections["models"]["constants"],
    );
    for (key, v) in source.sections["catalog_rules"]
        .as_object()
        .context("missing QC rules")?
    {
        if key != "firmware" {
            compare(
                plan,
                &format!("qc/catalog_rules/{key}"),
                v,
                &target.sections["catalog_rules"][key],
            );
        }
    }
    Ok(report)
}

fn algorithm(profile: &DeviceProfile, name: &str) -> Value {
    let book = &profile.sections["models"];
    if book["thru"]["name"] == name {
        return book["thru"].clone();
    }
    let mut result = lookup(&book["algorithms"], "name", &json!(name))
        .cloned()
        .unwrap_or_default();
    for key in [
        "native_profiles",
        "native_controls",
        "native_legacy",
        "display",
        "display_working",
        "display_objects",
    ] {
        let section = &profile.sections[key];
        let table = if key == "native_profiles" {
            &section["effects"]
        } else {
            section
        };
        if let Some(value) = table.get(name) {
            result[key] = value.clone();
        }
    }
    for key in ["domains", "menus", "activation", "assignments"] {
        let entries = profile.sections[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| {
                if key == "assignments" {
                    r[0] == name
                } else {
                    r["algorithm"] == name
                }
            })
            .collect::<Vec<_>>();
        if !entries.is_empty() {
            result[key] = json!(entries);
        }
    }
    result
}

fn construction(profile: &DeviceProfile, pairs: &BTreeSet<[String; 2]>) -> Value {
    let book = &profile.sections["models"];
    let layouts = pairs
        .iter()
        .map(|pair| {
            let layout = lookup(&book["layouts"], "effects", &json!(pair));
            json!({"effects":pair,"registered_layout":layout})
        })
        .collect::<Vec<_>>();
    json!({"pairs":layouts,"settings":book["settings"]})
}

pub(super) fn h90(review: &Review<'_>, needs: &Needs, plan: &mut Plan) -> Result<Value> {
    let (source, mut report) = profile("h90", review.h90_target, plan)?;
    let target = review.h90_target.unwrap_or(&source);
    let mut algorithms = BTreeMap::new();
    for name in &needs.algorithms {
        let before = algorithm(&source, name);
        let mut after = algorithm(target, name);
        let path = format!("h90/algorithms/{}", path_key(name));
        if before.is_null() {
            plan.block(format!(
                "Identify the H90 construction and assignment layout of {name}."
            ));
        }
        if after.is_null() && before["product"].is_string() {
            let products = &target.sections["models"]["algorithms"];
            if let Some(row) = lookup(products, "product", &before["product"]) {
                after = algorithm(target, row["name"].as_str().context("missing H90 name")?);
            }
        }
        compare(plan, &path, &before, &after);
        algorithms.insert(name, before);
    }
    report["algorithms"] = json!(algorithms);
    let old = construction(&source, &needs.pairs);
    let next = construction(target, &needs.pairs);
    compare(plan, "h90/construction", &old, &next);
    for pair in next["pairs"].as_array().context("missing H90 pairs")? {
        if pair["registered_layout"].is_null() {
            plan.block(format!("Verify an independent installation path for H90 {}. This pair has no registered creation recipe.",pair["effects"]));
        }
    }
    report["construction"] = old;
    if source != *target {
        pin_defaults(plan, needs, &source, target)?;
    }
    Ok(report)
}

// Only fields known to be inherited get an explicit-setting proposal.
// Already resolved programs carry their own values, even at an old default.
fn pin_defaults(
    plan: &mut Plan,
    needs: &Needs,
    source: &DeviceProfile,
    target: &DeviceProfile,
) -> Result<()> {
    let old = &source.sections["models"];
    let new = &target.sections["models"];
    for (member, entry) in &needs.members {
        let Some(fields) = entry["inherited"].as_object() else {
            continue;
        };
        for path in fields.keys() {
            let parts = path.split('/').collect::<Vec<_>>();
            // Compare like declarations. The normalized sound may encode an
            // integer declaration as a floating point control value.
            let (value, default) = match parts.as_slice() {
                ["", side, "controls", key] => {
                    let name = &entry["h90"]["sides"][side]["name"];
                    let Some(model) = lookup(&old["algorithms"], "name", name) else {
                        continue;
                    };
                    let key = key.replace("~1", "/").replace("~0", "~");
                    let Some(control) = lookup(&model["controls"], "name", &json!(key)) else {
                        continue;
                    };
                    let Some(next) = lookup(&new["algorithms"], "name", name) else {
                        continue;
                    };
                    let field = control["key"].as_str().context("missing H90 key")?;
                    (&model["initial"][field], &next["initial"][field])
                }
                ["", "program", key] | ["", _, "settings", key] => {
                    let Some(setting) = lookup(&new["settings"], "key", &json!(key)) else {
                        continue;
                    };
                    let Some(prior) = lookup(&old["settings"], "key", &json!(key)) else {
                        continue;
                    };
                    (&prior["default"], &setting["default"])
                }
                _ => continue,
            };
            if !value.is_null() && !default.is_null() && default != value {
                plan.change("pin_inherited_value",&format!("members/{}{path}",path_key(member)),
                    json!({"source_default":value,"target_default":default}),json!({"explicit_value":value}),
                    "Set the old value explicitly and check the rebuilt program before accepting the new profile.");
            }
        }
    }
    Ok(())
}

// Paths are relative to the device declarations. Array order is significant
// for parameter positions, assignments and H90 object tables.
fn compare(plan: &mut Plan, path: &str, old: &Value, new: &Value) {
    if old == new {
        return;
    }
    match (old, new) {
        (Value::Object(a), Value::Object(b)) => {
            for field in a.keys().chain(b.keys()).collect::<BTreeSet<_>>() {
                compare(
                    plan,
                    &format!("{path}/{}", path_key(field)),
                    &old[field],
                    &new[field],
                );
            }
            return;
        }
        (Value::Array(a), Value::Array(b)) if !path.ends_with("/plugin_dependencies") => {
            for i in 0..a.len().max(b.len()) {
                compare(plan, &format!("{path}/{i}"), &old[i], &new[i]);
            }
            return;
        }
        _ => {}
    }
    let key = path.rsplit('/').next().unwrap_or_default();
    let (kind, action) = if new.is_null() {
        (
            "removed",
            "Select and validate an explicit replacement for the removed capability.",
        )
    } else if old.is_null() {
        (
            "added",
            "Review the additional field and its initialization before rebuilding.",
        )
    } else if path.contains("/initial/") || key == "default" {
        (
            "default",
            "Keep resolved values. Pin inherited settings or recover the original insertion value.",
        )
    } else {
        match key {
            "name" | "key" | "model" => (
                "rename",
                "Review the old and new labels at this position. Preserve assignments and settings.",
            ),
            "unit" | "units" => (
                "unit",
                "Specify the conversion in the new units and verify every scene and controller endpoint.",
            ),
            "min" | "max" | "step" | "skew" | "scale" => (
                "scale",
                "Revalidate display values, ranges and controller endpoints. Do not clamp or rescale automatically.",
            ),
            "plugin_dependencies" | "parents" => (
                "dependency",
                "Review the new dependency and confirm availability and entitlement.",
            ),
            _ if path.starts_with("h90/") => (
                "algorithm_layout",
                "Rebuild and verify the algorithm version, field order, routing and controller bindings.",
            ),
            _ => (
                "layout",
                "Review the changed declaration and check the entire control layout before rebuilding.",
            ),
        }
    };
    plan.change(kind, path, old.clone(), new.clone(), action);
    if !matches!(kind, "rename" | "default") {
        plan.block(format!("{path}: {action}"));
    }
}

#[test]
fn recovery_requires_review_of_algorithm_versions_and_controller_layouts() {
    let mut plan = Plan::default();
    let from = json!({"version":"3","assignments":[{"index":0,"key":"a"}]});
    let to = json!({"version":"4","assignments":[{"index":1,"key":"b"}]});
    compare(&mut plan, "h90/algorithms/Example", &from, &to);
    assert_eq!(plan.changes.len(), 3);
    assert_eq!(plan.blockers.len(), 2);
    assert!(
        plan.changes
            .iter()
            .any(|c| c["kind"] == "algorithm_layout" && c["after"] == "4")
    );
    assert!(
        plan.changes
            .iter()
            .any(|c| c["kind"] == "rename" && c["after"] == "b")
    );
}
