//! A single read-only lookup for the CLI and MCP server. Only the CLI
//! accepts a separately validated private catalog at invocation time.
use crate::{h90, qc};
use anyhow::{Result, ensure};
use serde_json::{Value, json};

pub fn describe(qc_id: Option<u32>, effect: Option<&str>, catalog: Option<&[u8]>) -> Result<Value> {
    ensure!(
        qc_id.is_none() || effect.is_none(),
        "choose one QC model or H90 algorithm"
    );
    ensure!(
        catalog.is_none() || effect.is_none(),
        "a QC target catalog cannot describe an H90 algorithm"
    );
    ensure!(qc_id != Some(0), "zero is an empty QC cell");
    let mut result = json!({"format":"rigzen.models","version":1,"offline_only":true,"device_write_allowed":false,
        "verified_current_hardware":false});
    if effect.is_none() {
        let mut book = qc::catalog::registry();
        if let Some(id) = qc_id {
            let rows = book["models"].as_array_mut().unwrap();
            rows.retain(|r| r["model"]["id"] == id);
            let registered = !rows.is_empty();
            book["query"] = id.into();
            book["registered"] = registered.into();
        } else {
            for row in book["models"].as_array_mut().unwrap() {
                let controls = row["controls"].take();
                let count = controls.as_array().unwrap().len();
                *row = row["model"].take();
                row["control_count"] = count.into();
            }
        }
        result["qc"] = book;
        if let Some(bytes) = catalog {
            result["target"] = qc::source::repository::Repository::read(bytes).discover(qc_id)?;
        }
    }
    if qc_id.is_none() && catalog.is_none() {
        let mut book = h90::models::registry();
        if let Some(name) = effect {
            ensure!(
                !name.trim().is_empty() && name.len() <= 128,
                "invalid H90 algorithm name"
            );
            let same = |n: &Value| n.as_str().is_some_and(|s| s.eq_ignore_ascii_case(name));
            book["algorithms"]
                .as_array_mut()
                .unwrap()
                .retain(|a| same(&a["name"]));
            book["layouts"]
                .as_array_mut()
                .unwrap()
                .retain(|l| l["effects"].as_array().unwrap().iter().any(same));
            book["registered"] = (!book["algorithms"].as_array().unwrap().is_empty()
                || same(&book["thru"]["name"]))
            .into();
            book["query"] = name.into();
        } else {
            for row in book["algorithms"].as_array_mut().unwrap() {
                let count = row["controls"].as_array().unwrap().len();
                *row = json!({"name":row["name"],"version":row["version"],"product":row["product"],"code":row["code"],"control_count":count});
            }
        }
        result["h90"] = book;
    }
    Ok(result)
}

/// Private target observations augment, but cannot grant, model support.
pub fn h90_target(playlist: &h90::install::Playlist, effect: Option<&str>) -> Result<Value> {
    let mut result = describe(None, effect, None)?;
    result.as_object_mut().unwrap().remove("qc");
    result["target"] = playlist.discover(effect)?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn focused_models_keep_roles_and_protected_fields_separate() -> Result<()> {
        let v = describe(Some(24003), None, None)?;
        assert_eq!(
            v["qc"]["models"][0]["controls"][5]["domain"]["unverified_display"]["skew"],
            "LOG_SKEW"
        );
        assert_eq!(v["qc"]["models"][0]["controls"][5]["build"], false);
        assert!(v.get("h90").is_none());
        assert_eq!(
            describe(Some(u32::MAX), None, None)?["qc"]["registered"],
            false
        );
        let report = describe(None, Some("Spring"), None)?;
        let h = &report["h90"];
        assert_eq!(h["layouts"].as_array().unwrap().len(), 2);
        assert_eq!(h["algorithms"][0]["controls"].as_array().unwrap().len(), 12);
        assert_eq!(
            describe(None, Some("unknown"), None)?["h90"]["registered"],
            false
        );
        assert!(describe(Some(1), Some("Rotary"), None).is_err());
        assert!(describe(Some(1), None, Some(b"invalid")).is_err());
        Ok(())
    }
}
