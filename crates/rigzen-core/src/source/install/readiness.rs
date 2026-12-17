//! A single file-only coverage review. No stage, executable plan ID, or
//! instruction bytes are returned. Distinguish preparing new programs from
//! a QC installation that can use already verified H90 programs.
use super::{Installer, Playlist};
use crate::{capture::Qc, h90, qc::source::install, source::Pairings};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

impl Installer {
    /// Inspect pre-existing targets and the original collection before
    /// choosing destinations for a separate trial. No candidate is selected.
    pub fn survey(&self, before: &Qc, check: &Qc, playlist: &Playlist) -> Result<Value> {
        let (channel, first_pc) = self
            .collection_map
            .context("use a complete collection for the inventory")?;
        ensure!(
            self.selection.is_none() && !self.presets.is_empty(),
            "survey a complete QC collection"
        );
        let qc = before.survey_positions(check)?;
        let reserved = self.programs.keys().copied().collect();
        let h90 = playlist.survey_slots(&reserved)?;
        let coverage = self.readiness(Some(check), Some(playlist), None)?;
        let detour = match install::WorkingPlan::survey_detour(check, playlist) {
            Ok(sample) => json!({"status":"checked","mapping":sample,
                "same_as_active":h90["inventory"]["working_slot"]==sample["h90_program"]}),
            Err(e) => json!({"status":"blocked","reason":e.to_string()}),
        };
        let mut blockers = Vec::new();
        if (channel, first_pc) != (1, 0) {
            blockers.push("unsupported_combined_midi_mapping");
        }
        if qc["blank_records"] == json!([]) {
            blockers.push("no_qc_blank_records");
        }
        if h90["known_unique_working_selection"] != true {
            blockers.push("unresolved_h90_working_state");
        }
        if h90["room_references_available"] != true {
            blockers.push("missing_room_effect_references");
        }
        if h90["has_same_template_pair"] != true {
            blockers.push("no_unclaimed_h90_pair");
        }
        if detour["status"] != "checked" {
            blockers.push("incompatible_qc_detour");
        }
        let mut report = json!({"format":"rigzen.rig-survey","version":1,"source_sha256":self.fingerprint,
            "firmware":self.firmware,"qc":qc,"h90":h90,"detour":detour,"target_blockers":blockers,
            "collection_mapping":{"channel":channel,"first_pc":first_pc},
            "detour_assumption":{"channel":1,"first_pc":0},"coverage":coverage,
            "source_settings_compared":true,"other_qc_working_grids_checked":false,
            "external_dependencies_verified":false,"device_write_allowed":false,
            "destinations_reserved":false,"hardware_acceptance_passed":false});
        report["survey_id"] = crate::digest(&serde_json::to_vec(&report)?).into();
        Ok(report)
    }

    pub fn readiness(
        &self,
        capture: Option<&Qc>,
        playlist: Option<&Playlist>,
        blank: Option<&crate::qc::wire::VacantGrid>,
    ) -> Result<Value> {
        ensure!(
            capture.is_none() || !self.presets.is_empty(),
            "QC capture without a preset"
        );
        ensure!(
            playlist.is_none() || !self.programs.is_empty(),
            "H90 playlist without a program"
        );
        let mut initial = Value::Null;
        let start = if let Some(grid) = blank {
            let pos = u8::try_from(
                grid.report(false)?["position"]
                    .as_u64()
                    .context("missing blank position")?,
            )?;
            let baseline = capture.context("blank comparison requires the preceding QC target")?;
            initial = install::blank_review(grid, baseline.check_vacant(grid, pos)?);
            ensure!(
                initial["structural_checks_passed"] == true && grid.working_title()?.is_empty(),
                "expected a clean, unnamed and structurally neutral QC working grid"
            );
            Some(install::decode_working(grid.working_grid())?)
        } else {
            None
        };
        let mut unsupported = BTreeSet::new();
        let mut programs = BTreeMap::new();
        let mut users = BTreeMap::<u8, Vec<Value>>::new();
        let mut presets = BTreeMap::new();
        let mut qc_blocked = 0usize;
        let mut complete_blocked = 0usize;
        for (&slot, d) in &self.programs {
            let mut blockers = Vec::new();
            if !h90::install::creation_supported(d) {
                unsupported.insert(slot);
                blockers.push("creation_requires_room_v3_into_thru_in_series");
            }
            programs.insert(
                slot,
                json!({"name":d.name,"dependencies":d.dependencies(),
                "creation_blockers":blockers,
                "saved_comparison":playlist.map(|p|p.existing_settings(d))}),
            );
        }
        for (key, d) in &self.presets {
            let roles: Option<Pairings> = serde_json::from_value(self.pairings[key].clone())?;
            let mut item = install::readiness(d, capture, roles.is_some(), start.as_ref())?;
            let mut missing = Vec::new();
            if let Some(r) = &roles {
                let mut reference = |slot, role| {
                    users
                        .entry(slot)
                        .or_default()
                        .push(json!({"preset":key,"role":role}));
                    if unsupported.contains(&slot) {
                        missing.push(slot);
                    }
                };
                reference(r.on_preset_load.slot, "on_preset_load");
                if let Some(m) = r.manual {
                    reference(m.slot, "manual");
                }
            }
            let blocked = item["blockers"] != json!([]);
            qc_blocked += usize::from(blocked);
            complete_blocked += usize::from(blocked || !missing.is_empty());
            item["pairings"] = json!(roles);
            item["blocked_h90_creations"] = json!(missing);
            presets.insert(key, item);
        }
        for (slot, p) in &mut programs {
            p["used_by"] = json!(users.remove(slot).unwrap_or_default());
        }
        ensure!(users.is_empty(), "undeclared program reference");
        let mut result = json!({
            "format":"rigzen.install-readiness","version":1,"source_sha256":self.fingerprint,
            "firmware":self.firmware,"offline_only":true,"device_write_allowed":false,"hardware_ready":false,
            "blank_observation":initial,"scope":"source_and_optional_archive_checks","hardware_acceptance_passed":false,
            "summary":{"presets":presets.len(),"programs":programs.len(),"qc_install_blocked":qc_blocked,
                "h90_creation_blocked":unsupported.len(),"presets_with_creation_blockers":complete_blocked},
            "presets":presets,"programs":programs,
            "unverified":["fresh_device_identity","destination_vacancy","licensed_models_and_assets",
                "working_defaults","playlist_mapping","absence_of_prior_sounds","independent_saved_state",
                "physical_pairings","preservation_after_write"]
        });
        self.annotate(&mut result);
        Ok(result)
    }
}
