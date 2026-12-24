//! A native trial never establishes the physical signal path or repeatability.
use super::*;
use crate::capture::NativeObservation;

impl Builder {
    /// Only a replay of the independent observations can create this type.
    /// A legacy count-only receipt can document a control, never a positive match.
    pub fn add_native_scene(&mut self, observed: &NativeObservation, receipt: &[u8]) -> Result<()> {
        let report = observed.report();
        let bound = crate::capture::check_scene_receipt(report, receipt)?;
        let key = report["observation_sha256"]
            .as_str()
            .context("missing native evidence")?;
        ensure!(
            self.native_scenes.len() < 99,
            "too many native scene trials"
        );
        ensure!(
            self.native_scenes.insert(key.to_owned()),
            "repeated native scene trial"
        );
        let id = format!("native_scene/{:02}", self.native_scenes.len());
        self.scopes
            .insert(id.clone(), profile::hash(&(key, bound))?);
        self.rows.push(observation(id, report, bound));
        Ok(())
    }
}

fn observation(id: String, report: &Value, bound: bool) -> Row {
    let configured = report["native_qc_midi"] == true;
    let moved = report["h90_changed_to_target"] == true;
    let pc = &report["midi_observation"]["comparison"]["status"];
    let matched = pc == "single_expected_pc";
    let (live, reason) = match (configured, bound, matched, moved) {
        (false, _, _, _) if !moved && pc == "no_pc_or_cc" => (Unverified, "silent_control"),
        (false, _, _, _) => (Blocked, "unexpected_control_activity"),
        (true, false, _, _) => (Unverified, "legacy_receipt"),
        (true, true, true, true) => (Partial, "matching_pc_and_transition"),
        (true, true, true, false) => (Blocked, "pc_without_transition"),
        (true, true, false, true) => (Blocked, "transition_without_single_pc"),
        (true, true, false, false) => (Blocked, "no_matching_pair"),
    };
    let stages = Stages {
        understand: Supported,
        author: NotApplicable,
        live,
        scene: Supported,
        reverse: NotApplicable,
        save: NotApplicable,
        recall: NotApplicable,
        ..Default::default()
    };
    Row::new(
        id,
        "native_scene",
        "QC to H90",
        if report["source"] == "physical_footswitch" {
            "Physical footswitch"
        } else {
            "QC scene request"
        },
        stages,
        reason,
        json!({
            "configured_pc":configured, "receipt_binds_observations":bound,
            "qc_scene_changed":true, "h90_changed_to_target":moved, "midi_status":pc,
            "h90_program_changes_from_host":0, "saved_files_unchanged":true,
            "qc_grid_and_directory_unchanged":true, "din_path_verified":false,
            "native_midi_cause_verified":false, "repeatability_verified":false
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_scene_evidence_without_publishing_map_or_input() {
        for (configured, bound, pc, moved, reason) in [
            (false, true, false, false, "silent_control"),
            (false, true, true, true, "unexpected_control_activity"),
            (true, false, true, true, "legacy_receipt"),
            (true, true, false, false, "no_matching_pair"),
            (true, true, true, false, "pc_without_transition"),
            (true, true, false, true, "transition_without_single_pc"),
            (true, true, true, true, "matching_pc_and_transition"),
        ] {
            let sample = json!({"native_qc_midi":configured,"source":"physical_footswitch",
                "midi_observation":{"comparison":{"status":if pc {"single_expected_pc"}else{"no_pc_or_cc"}}},
                "h90_changed_to_target":moved,"program":"Secret","monitor":{"input_sha256":"Secret"}});
            let row = observation("demo".into(), &sample, bound);
            assert_eq!(row.reason, reason);
            assert_ne!(row.stages.live, Supported);
            assert_eq!(
                row.stages.live == Partial,
                configured && bound && pc && moved
            );
            assert!(!serde_json::to_string(&row).unwrap().contains("Secret"));
            assert_eq!(row.evidence["din_path_verified"], false);
            assert_eq!(row.evidence["repeatability_verified"], false);
        }
    }
}
