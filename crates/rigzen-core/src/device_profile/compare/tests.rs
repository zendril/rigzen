use super::*;
use crate::device_profile::{embedded, parse};

fn retarget(base: &DeviceProfile, release: &str) -> DeviceProfile {
    let mut future = base.clone();
    future.firmware = release.into();
    for value in future.sections.values_mut() {
        if let Some(version) = value.get_mut("firmware") {
            *version = json!(release);
        }
    }
    future
}

#[test]
fn candidate_distinguishes_new_data_from_inheritance_and_drops_qc_evidence() -> Result<()> {
    let base = embedded("qc")?;
    let mut models = base.sections["models"].clone();
    models["models"][0]["name"] = json!("Synthetic Drive");
    models["layouts"][0]["controls"][0]["domain"]["max"] = json!(8);
    models["models"].as_array_mut().unwrap().push(json!({
        "id":99001,"layout":99001,"name":"Synthetic control","role":"cell"
    }));
    models["layouts"].as_array_mut().unwrap().push(json!({
        "id":99001,"controls":[{"name":"Unknown","domain":{"kind":"native","reason":"unverified"}}]
    }));
    let wrapper = candidate(&base, "4.2.0", Some(&json!({"models":models})))?;
    assert!(parse(&serde_json::to_vec(&wrapper)?).is_err());
    let target = candidate_profile(&wrapper)?;
    assert_eq!(target.firmware, "4.2.0");
    assert_eq!(target.revision, base.revision + 1);
    assert_eq!(target.sections["catalog_rules"]["firmware"], "4.2.0");
    assert!(
        target.sections["models"]["models"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m.get("readback").is_none())
    );
    assert_eq!(
        wrapper["provenance"]["inherited_sections"],
        json!(["catalog_rules"])
    );
    assert_eq!(
        wrapper["provenance"]["supplied_sections"],
        json!(["models"])
    );
    assert_eq!(wrapper["source"]["sha256"], base.sha256());
    assert_eq!(wrapper["target"]["sha256"], target.sha256());
    let report = &wrapper["comparison"];
    assert_eq!(report["changed_sections"], json!(["models"]));
    assert_eq!(report["by_kind"]["control"]["changed"], 1);
    assert_eq!(report["by_kind"]["model"]["added"], 1);
    assert_eq!(report["by_kind"]["control"]["added"], 1);
    assert!(
        array(&report["changes"])?
            .iter()
            .any(|r| r["fields"] == json!(["domain.max"]) && r["affected_models"] == json!([8]))
    );
    assert_eq!(report["eligibility_impact"]["requires_review"], true);
    assert_eq!(report["migration_approved"], false);
    assert_eq!(diff(&target, &base)?["by_kind"]["model"]["removed"], 1);
    assert_eq!(diff(&base, &base)?["change_count"], 0);
    Ok(())
}

#[test]
fn h90_defaults_are_control_edits_and_are_separate_from_readbacks() -> Result<()> {
    let base = embedded("h90")?;
    let names = base.sections.keys().map(String::as_str).collect::<Vec<_>>();
    Rows::index(&base, &names)?;
    let mut future = retarget(&base, "1.14.0.1");
    assert_eq!(diff(&base, &future)?["change_count"], 0);
    assert_eq!(
        diff(&base, &future)?["eligibility_impact"]["requires_review"],
        true
    );
    future.sections.get_mut("models").unwrap()["algorithms"][0]["initial"]["mmix"] = json!(40.);
    let full = serde_json::to_value(&future)?;
    let wrapper = candidate(&base, &future.firmware, Some(&full))?;
    let proposed = candidate_profile(&wrapper)?;
    let registry = &proposed.sections["models"];
    assert_eq!(registry["series_creation_trials"], json!([]));
    assert_eq!(registry["layouts"][0]["working_readback"], json!([]));
    assert_eq!(registry["layouts"][0]["creation_readback"], json!([]));
    assert_eq!(
        registry["algorithms"][0]["working_mix_trial"]["verified_percent"],
        json!([])
    );
    assert_eq!(registry["algorithms"][0]["initial"]["mmix"], 40.);
    assert!(
        array(&wrapper["comparison"]["changes"])?
            .iter()
            .any(|row| row["kind"] == "control"
                && row["owner"] == "Room"
                && row["key"] == "mmix"
                && row["fields"] == json!(["initial"]))
    );
    Ok(())
}

#[test]
fn mixed_devices_bad_replacements_and_tampered_candidates_are_rejected() -> Result<()> {
    let base = embedded("qc")?;
    let other = embedded("h90")?;
    assert!(diff(&base, &other).is_err());
    assert!(candidate(&base, "4.2.0", Some(&serde_json::to_value(other)?)).is_err());
    assert!(candidate(&base, "4.2.0", Some(&json!({"unsupported":[] }))).is_err());
    assert!(
        candidate(
            &base,
            "4.2.0",
            Some(&json!({"models":{"firmware":"4.2.1"}}))
        )
        .is_err()
    );
    assert!(candidate(&base, "4.bad", None).is_err());
    let mut over = base.clone();
    over.revision = u32::MAX;
    assert!(candidate(&over, "4.2.0", None).is_err());
    let wrapper = candidate(&base, "4.2.0", None)?;
    let mut altered = wrapper.clone();
    altered["candidate"]["revision"] = json!(5);
    assert!(candidate_profile(&altered).is_err());
    altered = wrapper;
    altered["review_status"] = json!("approved");
    assert!(candidate_profile(&altered).is_err());
    Ok(())
}

fn catalog(release: &str, gain: u32) -> Result<Vec<u8>> {
    use crate::qc::source::repository::tests::synthetic_repo;
    let xml = format!(
        r#"<?xml version="1.0" ?><Models><Category id="1" name="Test"><Model id="1" name="Drive"><Parameter defaultValue="{gain}" name="GAIN" type="float"/></Model><Model clones="1" id="2" name="Other"/></Category></Models>"#
    );
    crate::qc::Catalog::import(&synthetic_repo(&xml), release)?.encode()
}

#[test]
fn qc_observations_compare_inherited_declarations_and_bind_both_firmwares() -> Result<()> {
    let base = embedded("qc")?;
    let mut wrapper = candidate(&base, "4.2.0", None)?;
    let new = candidate_profile(&wrapper)?;
    let a = catalog(&base.firmware, 1)?;
    let b = catalog(&new.firmware, 2)?;
    let report = observations(&base, &new, &a, &b)?;
    assert_eq!(report["by_kind"]["control"]["changed"], 2);
    assert!(observations(&base, &new, &b, &a).is_err());
    wrapper["observations"] = report;
    assert_eq!(candidate_profile(&wrapper)?, new);
    wrapper["observations"]["source"]["sha256"] = json!("changed");
    assert!(candidate_profile(&wrapper).is_err());
    Ok(())
}

fn working(firmware: &str) -> Value {
    json!({"format":"rigzen.h90.models","version":1,"firmware":firmware,
    "coverage":{"effect_entries":2},
    "directory":{"Room":{"observed_class":4,"has_default":true},"Thru":{"observed_class":10,"has_default":false}},
    "current":{"source":"working_reply","device_write_allowed":false,"sides":{
        "A":{"algorithm":"Room","tempo_mode":{"address":[0,4,4],"code":0},"controls":[
            {"index":0,"address":[0,6,0],"tag":"mmix","label":"Mix","value":12,"display":"hidden",
             "status":"registered","declaration":{"min":0,"max":100,"default":14}}
        ]},
        "B":{"algorithm":"Thru","tempo_mode":{"address":[1,4,4],"code":0},"controls":[]}
    }}})
}

#[test]
fn h90_observations_exclude_working_values_and_split_unmatched_modes() -> Result<()> {
    let base = embedded("h90")?;
    let future = retarget(&base, "1.14.0.1");
    let left = serde_json::to_vec(&working(&base.firmware))?;
    let mut right = working(&future.firmware);
    let observe = |data: &Value| observations(&base, &future, &left, &serde_json::to_vec(data)?);
    right["current"]["sides"]["A"]["controls"][0]["value"] = json!(88);
    assert_eq!(observe(&right)?["change_count"], 0);
    right["current"]["sides"]["A"]["controls"][0]["declaration"]["default"] = json!(20);
    let report = observe(&right)?;
    assert_eq!(report["by_kind"]["control"]["changed"], 1);
    assert!(!report.to_string().contains("hidden"));
    right["current"]["sides"]["A"]["tempo_mode"]["code"] = json!(1);
    let report = observe(&right)?;
    assert_eq!(report["incomparable_sides"], json!(["A"]));
    assert!(report["declarations_equal"].is_null());
    right["current"]["sides"]["A"]["controls"][0]["address"] = json!([1, 6, 0]);
    assert!(observe(&right).is_err());
    Ok(())
}

#[test]
fn changes_remain_counted_after_the_detail_limit() -> Result<()> {
    let profile = embedded("qc")?;
    let mut changes = Changes::default();
    for id in 0..MAX_ROWS + 5 {
        changes.record("model", "added", json!({"id":id}))?;
    }
    let report = changes.report("test", &profile, &profile);
    assert_eq!(report["truncated"], true);
    assert_eq!(report["counts"]["added"], MAX_ROWS + 5);
    assert_eq!(report["omitted"], 5);
    Ok(())
}
