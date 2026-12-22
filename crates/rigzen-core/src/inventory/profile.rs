//! Build a non-executable verification plan from revalidated inventory rows.
//! An exported plan is never an input to evidence checks or device operations.
use super::*;
use crate::device_profile::{self, DeviceProfile};
mod bindings;
pub mod qualification;
#[cfg(test)]
mod tests;

pub(super) fn hash<T: Serialize>(value: &T) -> Result<String> {
    Ok(crate::digest(&serde_json::to_vec(value)?))
}

fn stamp(p: &DeviceProfile) -> Value {
    json!({"device":p.device,"firmware":p.firmware,"revision":p.revision,"sha256":p.sha256()})
}

/// The immutable source selection is a prerequisite for using any journal.
/// The trial queue only includes unchanged bindings from the returned page.
/// Omit the query for a complete local export. MCP callers always page.
pub fn plan(
    inventory: &Inventory,
    reference: &DeviceProfile,
    target: Option<&DeviceProfile>,
    query: Option<Query<'_>>,
) -> Result<Value> {
    reference.validate()?;
    ensure!(
        device_profile::current(&reference.device)? == *reference,
        "inventory evidence requires the current device profile as its reference"
    );
    if let Some(other) = target {
        ensure!(
            other.device == reference.device,
            "choose profiles for the same device"
        );
        other.validate()?;
    }
    let target = target.unwrap_or(reference);
    let device = &reference.device;
    let before = bindings::Bindings::new(reference)?;
    let after = bindings::Bindings::new(target)?;
    let source = &inventory.header[device];
    let source_present = source.is_object();
    let firmware_matches = source["firmware"] == reference.firmware;
    let prefix = format!("{device}/");
    let inputs = inventory.rows.iter().filter(|r| r.id.starts_with(&prefix));
    let declared = bindings::declarations(target)?;
    let observed = inputs
        .clone()
        .filter(|r| firmware_matches && before.for_row(r) == after.for_row(r))
        .filter_map(address)
        .collect::<BTreeSet<_>>();
    let rows = inputs.map(|r| (r, false)).chain(
        declared
            .iter()
            .filter(|r| address(r).is_none_or(|k| !observed.contains(&k)))
            .map(|r| (r, true)),
    );
    let paged = query.is_some();
    let q = query.unwrap_or_default();
    ensure!(q.stage.is_none_or(|s| STAGES.contains(&s)), "unknown stage");
    ensure!(
        q.state
            .is_none_or(|s| q.stage.is_some() && LEGEND.iter().any(|(name, _)| *name == s)),
        "choose a stage and valid state"
    );
    ensure!(
        q.search.is_none_or(|v| !v.trim().is_empty()
            && v.len() <= 128
            && !v.chars().any(char::is_control)),
        "use 1 to 128 search bytes"
    );
    let term = q.search.map(|s| s.trim().to_lowercase());
    let mut counts = Counts::default();
    let mut cases = Vec::new();
    let mut matches = 0usize;
    let mut kinds = BTreeMap::new();
    let mut page = BTreeSet::new();
    for (row, profile_only) in rows {
        let old = before.for_row(row);
        let new = after.for_row(row);
        let stale = !profile_only && (!firmware_matches || old != new);
        let stages = if stale {
            Stages {
                discover: Unverified,
                scene: if row.stages.scene == NotApplicable {
                    NotApplicable
                } else {
                    Unverified
                },
                ..Stages::default()
            }
        } else {
            row.stages
        };
        counts.observe(row, profile_only, stale);
        *kinds.entry(row.kind).or_insert(0usize) += 1;
        if q.kind.is_some_and(|kind| row.kind != kind)
            || term.as_deref().is_some_and(|t| !row.search.contains(t))
        {
            continue;
        }
        if let Some(stage) = q.stage {
            let state = &serde_json::to_value(stages)?[stage];
            if q.state
                .map_or(*state == "not_applicable", |wanted| *state != wanted)
            {
                continue;
            }
        }
        matches += 1;
        if matches <= q.offset || (paged && cases.len() == 40) {
            continue;
        }
        let (status, scope) = if profile_only {
            ("declaration_only", "")
        } else {
            let input = inventory
                .scopes
                .get(&input_key(row)?)
                .context("missing inventory proof binding")?;
            (
                if stale {
                    "recheck_required"
                } else {
                    "current_inventory"
                },
                input.as_str(),
            )
        };
        let id = hash(&("rigzen.profile-case.v1", device, &row.id, scope))?;
        let scope_hash = hash(&(&id, new))?;
        if !stale && !profile_only {
            page.insert(row.id.as_str());
        }
        let (stage, trial, blocker) = next_trial(row, stale);
        cases.push(json!({
            "id":row.id,"case_id":id,"scope_sha256":scope_hash,
            "kind":row.kind,"model":row.model,"control":row.control,"status":status,
            "stages":stages,"reason":if stale{"profile_or_firmware_changed"}else{&row.reason},
            "prior_scope_sha256":if stale{Some(hash(&(&id,old))?)}else{None},
            "evidence":(!stale && !profile_only).then_some(&row.evidence),
            "declaration":profile_only.then_some(&row.evidence),
            "next":{"stage":stage,"trial":trial,"blocker":blocker}
        }));
    }
    ensure!(
        q.kind.is_none_or(|kind| kinds.contains_key(kind)),
        "unknown verification case kind"
    );
    ensure!(q.offset <= matches, "offset past last result");
    let end = q.offset + cases.len();
    Ok(json!({
        "format":"rigzen.profile-verification","version":1,"device":device,
        "reference":stamp(reference),"target":stamp(target),"inventory_available":source_present,
        "device_access":false,"device_writes":0,"executable":false,"hardware_authorized":false,
        "listening_verified":false,"review_required":true,
        "scope":"Counts cover this device. The queue covers only returned, current inventory rows. Eligibility alone establishes no observed change.",
        "procedure":{
            "offline":"Check units, endpoints, intermediate values and rejected inputs. Repeat an unchanged request.",
            "working":"Review a fresh isolated preview and its prerequisites. After separate authorization, compare readback, repeat with zero writes and verify exact restoration. Stop on a mismatch.",
            "persistence":"Review saving and recall separately. Preserve unrelated entries. A local round trip or working read never proves persistence.",
            "refresh":"Replay qualifying journals against the same inputs and compare each case and scope digest."
        },
        "counts":counts,"kinds":kinds,"stages":STAGES,
        "matches":matches,"offset":q.offset,"next":(end<matches).then_some(end),"cases":cases,
        "queue":queue(&inventory.header["queue"],&page)
    }))
}

fn input_key(row: &Row) -> Result<String> {
    if let Some(n) = row.evidence["save_example"].as_u64() {
        let device = if row.kind.starts_with("qc_") {
            "qc"
        } else {
            "h90"
        };
        return Ok(format!("{device}/saved/{n:02}"));
    }
    if row.kind.starts_with("qc_") {
        return Ok("qc".into());
    }
    if row.id.starts_with("h90/library/") {
        return Ok("h90/library".into());
    }
    let n = row.evidence["example"]
        .as_u64()
        .context("missing H90 example scope")?;
    Ok(format!("h90/{n:02}"))
}

fn address(row: &Row) -> Option<(&str, u64)> {
    let model = match row.kind {
        "qc_parameter" | "qc_other_parameter" | "qc_profile_control" => row.id.split('/').nth(1)?,
        "h90_knob" | "h90_profile_control" => row.model.as_str(),
        _ => return None,
    };
    Some((model, row.evidence["index"].as_u64()?))
}

#[derive(Default, Serialize)]
struct Counts {
    inventory_rows: usize,
    declaration_only: usize,
    recheck_required: usize,
    verified_reversals: usize,
    verified_save_examples: usize,
    verified_recall_examples: usize,
    recall_differences: usize,
    offline_save_probes: usize,
}

impl Counts {
    fn observe(&mut self, row: &Row, profile_only: bool, stale: bool) {
        if profile_only {
            self.declaration_only += 1;
            return;
        }
        self.inventory_rows += 1;
        if stale {
            self.recheck_required += 1;
            return;
        }
        self.verified_reversals += usize::from(row.stages.reverse == Supported);
        self.offline_save_probes +=
            usize::from(row.stages.save == Partial && row.reason == "native_roundtrip");
        if matches!(row.kind, "qc_save" | "h90_save") {
            self.verified_save_examples += usize::from(row.stages.save == Supported);
            self.verified_recall_examples += usize::from(row.stages.recall == Supported);
            self.recall_differences += usize::from(row.stages.recall == Blocked);
        }
    }
}

fn next_trial(row: &Row, stale: bool) -> (&'static str, &'static str, Option<&str>) {
    if stale {
        return (
            "discover",
            "revalidate_inputs",
            Some("profile_or_firmware_changed"),
        );
    }
    match row.kind {
        "qc_profile_control" => (
            "understand",
            "check_declared_domain",
            Some("requires_matching_catalog"),
        ),
        "h90_profile_control" if row.evidence["domain"].is_null() => (
            "understand",
            "resolve_domain",
            Some("requires_verified_range_or_menu"),
        ),
        "h90_profile_control" => (
            "understand",
            "check_declared_domain",
            Some("requires_clean_selection_and_side"),
        ),
        "qc_save" | "qc_saved_block" | "h90_save" | "h90_saved_control"
            if row.stages.recall != Supported =>
        {
            ("recall", "review_recall_difference", Some(&row.reason))
        }
        "qc_save" | "qc_saved_block" | "h90_save" | "h90_saved_control" => {
            ("recall", "retain_example_only", None)
        }
        "qc_bypass" if row.reason == "shared_trial_available" => ("reverse", "shared_bypass", None),
        "qc_bypass" if row.reason == "scene_trial_available" => ("scene", "scene_bypass", None),
        "qc_bypass" if row.evidence["scene_trial"] == true => {
            ("scene", "retain_bypass_scope", None)
        }
        "qc_block" if row.evidence["inserted"] != true => {
            ("live", "review_isolated_insertion", Some(&row.reason))
        }
        "h90_knob" if row.stages.reverse != Supported && row.evidence["exercise_only"] == true => {
            ("reverse", "selector_exercise_only", Some(&row.reason))
        }
        "h90_knob" if row.stages.reverse != Supported && row.evidence["position_trial"] == true => {
            ("reverse", "review_position_trial", Some(&row.reason))
        }
        "h90_knob" if !row.editable() && row.evidence["activation"].is_object() => {
            ("live", "confirm_selector_first", Some(&row.reason))
        }
        "qc_parameter"
            if row.reason == "requires_prerequisite_settings"
                && row.stages.reverse != Supported =>
        {
            ("reverse", "verify_prerequisites_first", Some(&row.reason))
        }
        "qc_group" if row.stages.reverse != Supported => {
            ("reverse", "review_complete_group", Some(&row.reason))
        }
        "qc_parameter" | "h90_knob" | "h90_effect"
            if row.editable() && row.stages.reverse != Supported =>
        {
            ("reverse", "change_repeat_restore", None)
        }
        "h90_knob" if row.editable() && row.stages.save != Partial => {
            ("save", "resolve_native_save_probe", Some(&row.reason))
        }
        _ if row.stages.reverse == Supported => ("reverse", "retain_observed_scope", None),
        _ if !row.editable() => ("live", "review_prerequisite", Some(&row.reason)),
        _ => ("live", "review_scoped_preview", None),
    }
}

fn queue(original: &Value, page: &BTreeSet<&str>) -> Value {
    let mut selected = json!({"review_required":true,"executable":false,"h90":{}});
    for key in ["qc_shared_bypass", "qc_scene_bypass"] {
        let ids = original[key]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|v| v.as_array().into_iter().flatten())
            .filter_map(Value::as_u64)
            .filter(|id| page.contains(format!("qc/{id}/bypass").as_str()))
            .collect::<Vec<_>>();
        selected[key] = json!(ids.chunks(16).collect::<Vec<_>>());
    }
    for (key, rows) in original["h90"].as_object().into_iter().flatten() {
        let ids = rows
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|id| page.contains(id))
            .collect::<Vec<_>>();
        selected["h90"][key] = json!(ids);
    }
    selected
}
