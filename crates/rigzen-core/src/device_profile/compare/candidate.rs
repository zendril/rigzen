use super::*;

const FORMAT: &str = "rigzen.device-profile-candidate";

// These are claims about the source release and its tested layouts. A
// replacement must validate before we discard its claims, too.
fn clear_evidence(profile: &mut DeviceProfile) -> Result<()> {
    let models = profile
        .sections
        .get_mut("models")
        .context("missing model registry")?;
    if profile.device == "qc" {
        for model in models["models"]
            .as_array_mut()
            .context("missing QC models")?
        {
            model
                .as_object_mut()
                .context("invalid QC model")?
                .remove("readback");
        }
    } else {
        for model in models["algorithms"]
            .as_array_mut()
            .context("missing H90 algorithms")?
        {
            if let Some(trial) = model.get_mut("working_mix_trial").filter(|t| t.is_object()) {
                trial["verified_percent"] = json!([]);
            }
        }
        for layout in models["layouts"]
            .as_array_mut()
            .context("missing H90 layouts")?
        {
            layout["working_readback"] = json!([]);
            layout["creation_readback"] = json!([]);
        }
        models["series_creation_trials"] = json!([]);
    }
    Ok(())
}

/// Make a private review document from one profile. Supply an entire target
/// profile or an object keyed by section name. Each replacement is complete,
/// so a missing declaration inside it cannot silently inherit an old value.
pub fn candidate(
    base: &DeviceProfile,
    firmware: &str,
    replacement: Option<&Value>,
) -> Result<Value> {
    base.validate()?;
    let mut target = base.clone();
    let mut supplied = BTreeSet::new();
    let mut replacement_sha = None;
    let mut supplied_profile = None;
    if let Some(input) = replacement {
        let bytes = serde_json::to_vec(input)?;
        crate::check_size(&bytes)?;
        replacement_sha = Some(crate::digest(&bytes));
        if input.get("format").is_some() {
            target = super::super::parse(&bytes)?;
            ensure!(
                target.device == base.device && target.firmware == firmware,
                "target profile device or firmware mismatch"
            );
            supplied_profile = Some(identity(&target));
            supplied.extend(target.sections.keys().cloned());
        } else {
            let map = input
                .as_object()
                .context("expected complete replacement sections")?;
            ensure!(!map.is_empty(), "empty replacement sections");
            for (name, section) in map {
                let dest = target
                    .sections
                    .get_mut(name)
                    .context("unknown replacement section")?;
                if dest.get("firmware").is_some() {
                    ensure!(
                        section["firmware"] == base.firmware || section["firmware"] == firmware,
                        "replacement firmware mismatch in {name}"
                    );
                }
                *dest = section.clone();
                supplied.insert(name.clone());
            }
        }
    }
    ensure!(
        firmware != base.firmware || !supplied.is_empty(),
        "choose a different firmware or supply changed declarations"
    );
    target.revision = target.revision.max(
        base.revision
            .checked_add(1)
            .context("profile revision overflow")?,
    );
    target.firmware = firmware.into();
    for data in target.sections.values_mut() {
        if let Some(field) = data.get_mut("firmware") {
            *field = json!(firmware);
        }
    }
    target.validate()?;
    clear_evidence(&mut target)?;
    let comparison = diff(base, &target)?;
    let inherited: Vec<_> = base
        .sections
        .keys()
        .filter(|name| !supplied.contains(*name))
        .collect();
    let mut wrapper = json!({
        "format":FORMAT,"version":1,"review_status":"pending",
        "source":identity(base),"target":identity(&target),
        "provenance":{
            "inherited_sections":inherited,"supplied_sections":supplied,
            "replacement_sha256":replacement_sha,"supplied_profile":supplied_profile,
            "declarations_observed":false,"evidence_transferred":false,
            "removed_claims": if base.device=="qc" {json!(["readback"])} else {
                json!(["working_mix_trial.verified_percent","working_readback","creation_readback","series_creation_trials"])
            }
        },
        "comparison":comparison,"candidate":target,
        "requires_review":["Check declarations against the target firmware","Recheck edit eligibility and dependencies","Re-establish device readbacks and save and recall evidence independently"],
        "hardware_authorized":false,"device_writes":0,"migration_approved":false,"offline_only":true
    });
    wrapper["sha256"] = json!(crate::digest(&serde_json::to_vec(&wrapper)?));
    crate::check_size(&serde_json::to_vec(&wrapper)?)?;
    Ok(wrapper)
}

/// Inspect a pending profile for offline comparison or migration. The
/// checksum binds the proposal to the comparison, without asserting trust.
/// Optional observations are a separate report and cannot modify sections.
pub fn candidate_profile(wrapper: &Value) -> Result<DeviceProfile> {
    crate::check_size(&serde_json::to_vec(wrapper)?)?;
    ensure!(
        wrapper["format"] == FORMAT
            && wrapper["version"] == 1
            && wrapper["review_status"] == "pending"
            && wrapper["offline_only"] == true
            && wrapper["migration_approved"] == false
            && wrapper["hardware_authorized"] == false
            && wrapper["device_writes"] == 0
            && wrapper["provenance"]["evidence_transferred"] == false,
        "expected a pending offline device profile candidate"
    );
    let mut data = wrapper.as_object().context("invalid candidate")?.clone();
    let digest = data
        .remove("sha256")
        .context("missing candidate checksum")?;
    if let Some(obs) = data.remove("observations") {
        ensure!(
            obs["format"] == OBSERVATIONS
                && obs["version"] == 1
                && obs["source"] == wrapper["source"]
                && obs["target"] == wrapper["target"]
                && obs["migration_approved"] == false,
            "candidate observations refer to different profiles"
        );
    }
    ensure!(
        digest == crate::digest(&serde_json::to_vec(&data)?),
        "candidate checksum mismatch"
    );
    let profile = super::super::parse(&serde_json::to_vec(&wrapper["candidate"])?)?;
    ensure!(
        identity(&profile) == wrapper["target"]
            && wrapper["source"]["device"] == profile.device
            && wrapper["source"]["revision"]
                .as_u64()
                .is_some_and(|v| v > 0 && v < u64::from(profile.revision))
            && wrapper["source"] == wrapper["comparison"]["source"]
            && wrapper["target"] == wrapper["comparison"]["target"],
        "candidate profile linkage mismatch"
    );
    let mut cleared = profile.clone();
    clear_evidence(&mut cleared)?;
    ensure!(
        cleared == profile,
        "pending profiles cannot transfer observations"
    );
    Ok(profile)
}
