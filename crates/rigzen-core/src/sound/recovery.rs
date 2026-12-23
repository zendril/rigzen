//! Offline dependencies and review-only migration. A plan can describe a
//! declaration change. It cannot re-sign a definition or authorize a write.
use super::*;
use crate::device_profile::{self, DeviceProfile};
use qc::source::AssetKind as Kind;
use std::collections::BTreeSet;

mod assets;
pub use assets::Assets;
mod manifest;
mod migration;
#[cfg(test)]
mod tests;

/// Source profiles are the same immutable selection that validated the inputs.
/// Proposed profiles and catalogs are data only. They are never activated.
#[derive(Default)]
pub struct Review<'a> {
    pub qc_target: Option<&'a DeviceProfile>,
    pub h90_target: Option<&'a DeviceProfile>,
    pub catalog: Option<&'a qc::Catalog>,
    pub target_catalog: Option<&'a qc::Catalog>,
    pub assets: Option<&'a Assets>,
}

#[derive(Default)]
struct Needs {
    models: BTreeSet<u32>,
    cells: BTreeSet<u32>,
    algorithms: BTreeSet<String>,
    pairs: BTreeSet<[String; 2]>,
    assets: BTreeSet<(Kind, String, u32)>,
    members: BTreeMap<String, Value>,
}

#[derive(Default)]
struct Plan {
    incompatible: BTreeSet<&'static str>,
    blockers: BTreeSet<String>,
    changes: Vec<Value>,
}

/// Decisions are retained separately from their serialized explanation.
pub(super) struct Assessment {
    pub report: Value,
    pub devices: BTreeSet<&'static str>,
    pub incompatible: BTreeSet<&'static str>,
    pub blockers: BTreeSet<String>,
    pub migration: bool,
}

impl Plan {
    fn block(&mut self, message: String) {
        self.blockers.insert(message);
    }

    fn change(&mut self, kind: &str, at: &str, before: Value, after: Value, action: &str) {
        self.changes
            .push(json!({"kind":kind,"at":at,"before":before,"after":after,"action":action}));
    }
}

impl Review<'_> {
    /// The deployment resolver checks each external PC against a logical
    /// program before delegating the rest of the dependency checks here.
    pub(super) fn deployment<'a>(
        &self,
        members: impl Iterator<Item = &'a SoundDefinition>,
    ) -> Result<Assessment> {
        let mut needs = Needs::default();
        let mut plan = Plan::default();
        for sound in members {
            needs.add(sound, self.catalog, &mut plan, true)?;
        }
        // A device-scoped plan may reuse the rig's startup inputs. Do
        // not introduce dependencies on the unselected device.
        let mut selected = Self { ..*self };
        if needs.models.is_empty() {
            selected.qc_target = None;
            selected.catalog = None;
            selected.target_catalog = None;
            selected.assets = None;
        }
        if needs.algorithms.is_empty() {
            selected.h90_target = None;
        }
        selected.finish(needs, plan, Value::Null)
    }

    pub fn sound(&self, sound: &SoundDefinition) -> Result<Value> {
        let mut needs = Needs::default();
        let mut plan = Plan::default();
        needs.add(sound, self.catalog, &mut plan, false)?;
        Ok(self.finish(needs, plan, Value::Null)?.report)
    }

    /// Resolve the complete index first, including unreferenced programs.
    /// Keep the original member spelling for inherited defaults and digest
    /// checks. Never reread a member after validation.
    pub fn collection(
        &self,
        bytes: &[u8],
        mut read: impl FnMut(&str) -> Result<Vec<u8>>,
    ) -> Result<Value> {
        let mut raw = BTreeMap::new();
        let mut total = bytes.len();
        let checked = source::resolve_collection(bytes, None, |name| {
            let data = read(name)?;
            crate::check_size(&data)?;
            total += data.len();
            ensure!(total <= 64 * 1024 * 1024, "collection inputs exceed 64 MiB");
            raw.insert(name.to_owned(), data.clone());
            Ok(data)
        })?;
        let mut needs = Needs::default();
        let mut plan = Plan::default();
        let index = checked.report;
        for group in ["presets", "programs"] {
            for (key, row) in index[group]
                .as_object()
                .context("missing collection group")?
            {
                let file = row["file"].as_str().context("missing member file")?;
                let data = raw.remove(file).context("missing checked member")?;
                let sound = SoundDefinition::parse(&format!("{group}/{key}"), &data)?;
                needs.add(&sound, self.catalog, &mut plan, true)?;
            }
        }
        ensure!(raw.is_empty(), "unaccounted collection member");
        Ok(self.finish(needs, plan, index)?.report)
    }

    fn finish(&self, needs: Needs, mut plan: Plan, index: Value) -> Result<Assessment> {
        let mut devices = BTreeMap::new();
        if !needs.models.is_empty() {
            devices.insert("qc", migration::qc(self, &needs, &mut plan)?);
        } else {
            ensure!(
                self.qc_target.is_none() && self.catalog.is_none() && self.target_catalog.is_none(),
                "this input has no QC dependencies"
            );
        }
        if !needs.algorithms.is_empty() {
            devices.insert("h90", migration::h90(self, &needs, &mut plan)?);
        } else {
            ensure!(
                self.h90_target.is_none(),
                "this input has no H90 dependencies"
            );
        }
        let assets = self.assets.unwrap_or(&Assets::default()).report(
            &needs,
            self.target_catalog.and_then(qc::Catalog::library),
            &mut plan,
        );
        let mut report = json!({
            "format":"rigzen.recovery-review","version":1,
            "manifest":{"devices":devices,"members":needs.members,"assets":assets,"collection":index},
            "proposal":{"changes":plan.changes,"review_required":!plan.changes.is_empty(),
                "originals_preserved":true,"applied":false},
            "blockers":plan.blockers,
            "offline_only":true,"device_access":false,"device_writes":0,"hardware_ready":false,
            "device_write_allowed":false,"saved":false,"recall_verified":false
        });
        report.sort_all_objects();
        report["review_sha256"] = json!(fingerprint("recovery-v1", &report)?);
        Ok(Assessment {
            report,
            devices: devices.keys().copied().collect(),
            incompatible: plan.incompatible,
            blockers: plan.blockers,
            migration: !plan.changes.is_empty(),
        })
    }
}
