//! Resolve a literal pedal display only against its two measured points.
//! The private binding covers the selection, address and both readbacks.
//! A profile can ask for this operation but cannot supply its values.
use super::*;

pub(crate) fn key(selection: &str, address: [u32; 3], points: &Value) -> Option<String> {
    let [a, b] = points.as_array()?.as_slice() else {
        return None;
    };
    for point in [a, b] {
        let label = point["display"].as_str()?;
        if label.trim().is_empty()
            || label.chars().any(char::is_control)
            || !point["value"].as_f64()?.is_finite()
            || !(0.0..=1.).contains(&point["position"].as_f64()?)
        {
            return None;
        }
    }
    if a["display"] == b["display"]
        || a["value"].as_f64()? == b["value"].as_f64()?
        || a["position"].as_f64()? == b["position"].as_f64()?
    {
        return None;
    }
    hash(&(selection, address, points)).ok()
}

pub(crate) fn approved(selection: &str, address: [u32; 3], points: &Value) -> bool {
    APPROVED.get().is_some_and(|a| {
        a.device == "h90"
            && key(selection, address, points).is_some_and(|k| a.displays.contains(&k))
    })
}

fn matching<'a>(inventory: &'a Inventory, rule: &Value) -> Vec<(&'a str, &'a str)> {
    if rule["probe"] != "legacy" {
        return Vec::new();
    }
    inventory
        .rows
        .iter()
        .filter_map(|r| {
            let e = &r.evidence;
            if r.kind != "h90_knob"
                || rule["algorithm"] != r.model
                || rule["label"] != r.control
                || rule["index"] != e["index"]
                || r.stages.live != Partial
                || r.stages.reverse != Supported
                || e["mode"] != "measured_position"
                || e["reversal_method"] != "verified_pair"
                || e["exercise_replayed"] != true
                || e["additional_history"] != false
                || !e["activation"].is_null()
                || !e["save_restriction"].is_null()
                || e["save_probe"] != "native_roundtrip"
                || e["assignment_count"].as_u64().unwrap_or(0) != 0
                || !e["allowed_values"]
                    .as_array()
                    .is_some_and(|a| a.len() == 2 && a[0] != a[1])
            {
                return None;
            }
            let key = inventory.scopes.get(&format!("h90/points/{}", r.id))?;
            Some((r.id.as_str(), key.as_str()))
        })
        .collect()
}

pub(super) fn propose(inventory: &Inventory) -> Result<DeviceProfile> {
    device_profile::require_live()?;
    propose_from(inventory, device_profile::current("h90")?)
}

pub(super) fn propose_from(inventory: &Inventory, mut p: DeviceProfile) -> Result<DeviceProfile> {
    p.revision = p.revision.checked_add(1).context("H90 revision overflow")?;
    let mut found = false;
    for rule in p
        .sections
        .get_mut("domains")
        .context("H90 domains")?
        .as_array_mut()
        .context("H90 domains")?
    {
        rule.as_object_mut()
            .context("H90 domain")?
            .remove("display_input");
        if !matching(inventory, rule).is_empty() {
            rule["display_input"] = true.into();
            found = true;
        }
    }
    ensure!(
        found,
        "no reversed H90 position pairs with a native round trip and distinct displays"
    );
    p.validate()?;
    Ok(p)
}

pub(super) fn check(
    inventory: &Inventory,
    base: &DeviceProfile,
    remaining: &mut DeviceProfile,
    cases: &mut Vec<Value>,
) -> Result<BTreeSet<String>> {
    let mut approved = BTreeSet::new();
    let reviewed = base.sections["domains"].as_array().context("H90 domains")?;
    for rule in remaining
        .sections
        .get_mut("domains")
        .context("H90 domains")?
        .as_array_mut()
        .context("H90 domains")?
    {
        if rule["display_input"] != true {
            continue;
        }
        rule.as_object_mut()
            .context("H90 position")?
            .remove("display_input");
        let proofs = if reviewed.contains(rule) {
            matching(inventory, rule)
        } else {
            Vec::new()
        };
        let outcome = |example: Option<&str>| {
            json!({"operation":"measured_display","algorithm":rule["algorithm"],
            "index":rule["index"],"control":rule["label"],"passed":example.is_some(),
            "example":example,"reason":if example.is_some(){"exact_display_pair"}else{"requires_reviewed_pair"}})
        };
        if proofs.is_empty() {
            cases.push(outcome(None));
        }
        for (id, key) in proofs {
            approved.insert(key.to_owned());
            cases.push(outcome(Some(id)));
        }
    }
    Ok(approved)
}
