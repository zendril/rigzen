//! Offline review of two validated profiles. Comparing data never selects
//! a profile and never grants a device operation or a migration approval.
use super::DeviceProfile;
use anyhow::{Context, Result, ensure};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

mod candidate;
mod observed;
mod rows;
#[cfg(test)]
mod tests;

pub use candidate::{candidate, candidate_profile};
pub use observed::observations;
use rows::Rows;

const OBSERVATIONS: &str = "rigzen.device-profile-observations";
const MAX_ROWS: usize = 128;
const MAX_ROW_BYTES: usize = 64 * 1024;

fn identity(profile: &DeviceProfile) -> Value {
    json!({"device":profile.device,"firmware":profile.firmware,
        "revision":profile.revision,"sha256":profile.sha256()})
}

fn check_pair(before: &DeviceProfile, after: &DeviceProfile) -> Result<()> {
    ensure!(
        before.device == after.device,
        "compare profiles for the same device family"
    );
    before.validate()?;
    after.validate()
}

fn array(value: &Value) -> Result<&Vec<Value>> {
    value.as_array().context("expected a declaration list")
}

fn object(value: &Value) -> Result<&Map<String, Value>> {
    value.as_object().context("expected a declaration object")
}

fn object_mut(value: &mut Value) -> Result<&mut Map<String, Value>> {
    value
        .as_object_mut()
        .context("expected a declaration object")
}

#[derive(Default)]
struct Changes {
    count: usize,
    counts: BTreeMap<&'static str, usize>,
    by_kind: BTreeMap<&'static str, BTreeMap<&'static str, usize>>,
    areas: BTreeSet<&'static str>,
    rows: Vec<Value>,
    bytes: usize,
}

impl Changes {
    fn record(&mut self, kind: &'static str, change: &'static str, mut row: Value) -> Result<()> {
        let impact = match kind {
            "model" | "algorithm" => "model_availability_and_matching",
            "control" | "setting" | "constant" => "control_validation_and_edit_scope",
            "layout" | "assignment" => "routing_and_assignments",
            "evidence" => "readback_coverage",
            _ => "catalog_eligibility",
        };
        self.areas.insert(impact);
        self.count += 1;
        *self.counts.entry(change).or_default() += 1;
        *self
            .by_kind
            .entry(kind)
            .or_default()
            .entry(change)
            .or_default() += 1;
        if self.rows.len() < MAX_ROWS {
            row["kind"] = json!(kind);
            row["change"] = json!(change);
            row["impact"] = json!(impact);
            let size = serde_json::to_vec(&row)?.len();
            if size <= MAX_ROW_BYTES - self.bytes {
                self.bytes += size;
                self.rows.push(row);
            }
        }
        Ok(())
    }

    fn report(mut self, format: &str, before: &DeviceProfile, after: &DeviceProfile) -> Value {
        let firmware_changed = before.firmware != after.firmware;
        if firmware_changed {
            self.areas.insert("all_firmware_specific_operations");
        }
        json!({
            "format":format,"version":1,"source":identity(before),"target":identity(after),
            "firmware_changed":firmware_changed,"change_count":self.count,
            "counts":self.counts,"by_kind":self.by_kind,
            "truncated":self.count > self.rows.len(),"omitted":self.count - self.rows.len(),
            "changes":self.rows,
            "eligibility_impact":{"requires_review": !self.areas.is_empty(),
                "affected":self.areas,"permissions_transferred":false,"readbacks_transferred":false},
            "offline_only":true,"migration_approved":false,"hardware_authorized":false,"device_writes":0
        })
    }
}

// A release label is part of profile identity. Changing it alone must not
// report every section as a new set of model declarations.
fn same_declarations(left: &Value, right: &Value) -> bool {
    if left == right {
        return true;
    }
    let (Some(a), Some(b)) = (left.as_object(), right.as_object()) else {
        return false;
    };
    a.iter()
        .filter(|(k, _)| *k != "firmware")
        .eq(b.iter().filter(|(k, _)| *k != "firmware"))
}

/// Compare exact releases, including structurally valid future releases.
/// Counts cover all changes even when the detailed list is truncated.
pub fn diff(before: &DeviceProfile, after: &DeviceProfile) -> Result<Value> {
    check_pair(before, after)?;
    let changed = before
        .sections
        .iter()
        .filter_map(|(name, old)| {
            (!after
                .sections
                .get(name)
                .is_some_and(|new| same_declarations(old, new)))
            .then_some(name.as_str())
        })
        .collect::<Vec<_>>();
    let a = Rows::index(before, &changed)?;
    let b = Rows::index(after, &changed)?;
    let mut changes = a.compare(&b)?;
    if !changed.is_empty() && changes.count == 0 {
        changes.record(
            "section",
            "changed",
            json!({"fields":changed, "scope":"order_or_metadata"}),
        )?;
    }
    let mut report = changes.report("rigzen.device-profile-diff", before, after);
    report["changed_sections"] = json!(changed);
    report["declarations_equal"] = json!(changed.is_empty());
    Ok(report)
}
