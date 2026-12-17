//! Capabilities of the exact compiled definition. These file-only reports
//! must stay useful when a firmware or construction check blocks installation.
use super::*;
mod summary;
use crate::firmware::Target;
use qc::source::install::capabilities as qc_view;

fn base(compact: bool) -> Value {
    json!({"format":"rigzen.source-capabilities","version":1,"compact":compact,
        "offline_only":true,"device_write_allowed":false,"hardware_ready":false,
        "physical_verification_of_this_source":false,"source_rebuilt":true,
        "readback_scope":"prior_windows_operation_on_profile",
        "profile":{"coros":crate::firmware::COROS,"h90":crate::firmware::H90}})
}

impl Source {
    pub(super) fn capabilities(&self, compiled: &Value, compact: bool) -> Result<Value> {
        let mut report = base(compact);
        report["definition_sha256"] = compiled["definition_sha256"].clone();
        report["firmware"] = json!(Target::default().source_review(compiled, self.qc.as_ref()));
        report["pairings"] = json!(self.pairings);
        if let Some(q) = &self.qc {
            report["qc"] = qc_view(q, self.pairings.is_some(), compact)?;
        }
        for (key, side) in [("h90", &self.h90), ("manual_h90", &self.manual_h90)] {
            if let Some(d) = side {
                report[key] = d.capabilities(compact)?;
            }
        }
        Ok(report)
    }
}

impl CollectionReview {
    pub fn capabilities(&self, compact: bool) -> Result<Value> {
        let mut report = base(compact);
        report["collection_sha256"] = self.report["collection_sha256"].clone();
        report["firmware"] = json!(self.compatibility(&Target::default())?);
        for section in ["presets", "programs"] {
            let mut group = BTreeMap::new();
            for (id, member) in self.report[section]
                .as_object()
                .context("missing collection group")?
            {
                let file = member["candidate"]["file"]
                    .as_str()
                    .context("missing candidate")?;
                let bytes = self
                    .files
                    .get(file)
                    .context("missing compiled definition")?;
                let mut view = if section == "presets" {
                    let d = qc::source::Definition::read(bytes)?;
                    let mut v = qc_view(&d, !member["pairings"].is_null(), compact)?;
                    v["pairings"] = member["pairings"].clone();
                    v
                } else {
                    let mut v = h90::source::Definition::read(bytes)?.capabilities(compact)?;
                    v["users"] = member["users"].clone();
                    v
                };
                view["definition_sha256"] = member["definition_sha256"].clone();
                group.insert(id, view);
            }
            report[section] = json!(group);
        }
        Ok(report)
    }
}
