//! Dependencies for the selected members. The recovery review remains
//! the owner of catalog checks, file pins and migration decisions.
use super::*;

pub(super) fn prerequisites(device: Device, manifest: &Value) -> Value {
    let id = match device {
        Device::Qc => "qc",
        Device::H90 => "h90",
    };
    let d = &manifest["devices"][id];
    if d.is_null() {
        return Value::Null;
    }
    let mut info = json!({
        "source_firmware":d["source"]["firmware"],"target_firmware":d["target"]["firmware"],
        "same_profile":d["source"]==d["target"],"runtime_compatible":d["target"]["runtime_compatible"],
        "installed_firmware_verified":false,"entitlements_verified":false,
    });
    if device == Device::Qc {
        info["source_catalog_supplied"] = json!(!d["catalog"].is_null());
        info["target_catalog_supplied"] = json!(!d["target_catalog"].is_null());
        info["target_library_supplied"] = json!(d["target_catalog"]["library_sha256"].is_string());
        let mut plugins = BTreeMap::new();
        let mut unchecked = vec![];
        for (id, row) in d["models"].as_object().into_iter().flatten() {
            if row.get("catalog").is_none() {
                continue;
            }
            let source = &row["catalog"]["plugin_dependencies"];
            let target = &row["target_plugin_dependencies"];
            if !source.is_array() || !target.is_array() {
                unchecked.push(id);
            }
            if [source, target]
                .iter()
                .any(|a| a.as_array().is_some_and(|a| !a.is_empty()))
            {
                plugins.insert(id, json!({"source":source,"target":target}));
            }
        }
        info["plugin_dependencies"] = json!(plugins);
        info["models_needing_catalog_comparison"] = json!(unchecked);
        info["asset_files"] = manifest["assets"]["required"].clone();
        info["installed_asset_content_verified"] = json!(false);
    } else {
        info["algorithms"] = json!(
            d["algorithms"]
                .as_object()
                .map(|a| a.keys().collect::<Vec<_>>())
        );
        info["pairs"] = d["construction"]["pairs"].clone();
    }
    info
}

pub(super) fn loaders(member: &Value) -> Vec<Value> {
    let mut out = vec![];
    for (at, row) in member["qc"]["blocks"].as_object().into_iter().flatten() {
        let Some(model) = row["id"].as_u64().and_then(|id| u32::try_from(id).ok()) else {
            continue;
        };
        let names = row["assets"]
            .as_array()
            .map(|a| a.iter().map(|r| &r["name"]).collect::<Vec<_>>());
        let Ok((kind, channels)) = qc::source::asset_loader(model) else {
            if names.as_ref().is_some_and(|v| !v.is_empty()) {
                out.push(
                    json!({"address":at,"loader":model,"kind":null,"channels":null,
                    "logical_names":names,"classification":Class::Unknown,"identity_known":false,
                    "installed_content_verified":false}),
                );
            }
            continue;
        };
        out.push(
            json!({"address":at,"loader":model,"kind":kind,"channels":channels,
            "logical_names":names,"classification":Class::RequiresManualProvisioning,
            "identity_known":names.as_ref().is_some_and(|v|v.len()==channels && v.iter().all(|n|n.is_string())),
            "installed_content_verified":false}),
        );
    }
    out
}
