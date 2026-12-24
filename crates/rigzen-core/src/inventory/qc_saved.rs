//! Verified original and variation saves have distinct sources. Keep catalog,
//! unit and duplicate checks private, and publish only catalog model data.
use super::*;
use crate::tone::catalog_session::SavedTone;

pub(super) struct Scope {
    declarations: Option<String>,
    unit: Option<String>,
    saves: BTreeSet<String>,
    observations: BTreeSet<String>,
}

impl Scope {
    pub(super) fn new(book: &Catalog) -> Result<Self> {
        let (declarations, unit) = book.inventory_scope()?;
        Ok(Self {
            declarations,
            unit: unit.map(str::to_owned),
            saves: BTreeSet::new(),
            observations: BTreeSet::new(),
        })
    }

    pub(super) fn count(&self) -> usize {
        self.saves.len()
    }
}

// Receipts come from SavedTone, never user-supplied summaries. Report only
// the active operation, omitting the player's cells and route endpoints.
fn active_route(route: &Value) -> Option<&'static str> {
    if route["matched_scenes"] != 8 {
        return None;
    }
    match (route["control"].as_str()?, route["value"].as_str()?) {
        ("STEREO", "Split") if route["shared"] == true => Some("stereo"),
        ("STEREO", "Normal") if route["shared"] == true => Some("normal"),
        ("sidechain", value)
            if !value.is_empty()
                && value != "Off"
                && route["dynamic_menu_verified"] == true
                && route["source_and_sink_checked"] == true
                && route["upstream_cell"] == value =>
        {
            Some("sidechain")
        }
        _ => None,
    }
}

#[test]
fn saved_routes_require_active_complete_matches() {
    let mut route = json!({"matched_scenes":8,"control":"sidechain","value":"R1C2",
        "upstream_cell":"R1C2","dynamic_menu_verified":true,"source_and_sink_checked":true});
    assert_eq!(active_route(&route), Some("sidechain"));
    route["value"] = "Off".into();
    assert_eq!(active_route(&route), None);
    let mut split = json!({"matched_scenes":8,"control":"STEREO","value":"Split","shared":true});
    assert_eq!(active_route(&split), Some("stereo"));
    split["value"] = "Normal".into();
    assert_eq!(active_route(&split), Some("normal"));
    split["matched_scenes"] = 7.into();
    assert_eq!(active_route(&split), None);
    assert_eq!(active_route(&Value::Null), None);
}

impl Builder {
    /// Accept only a replayed, bound save. Authoring and isolated trial rows
    /// retain their original scope, even when a saved block uses that model.
    pub fn add_qc_save(&mut self, saved: &SavedTone) -> Result<()> {
        ensure!(
            saved.variation_source.is_none()
                && saved.receipt()["format"] == "rigzen.qc.catalog-saved",
            "expected an original QC catalog save"
        );
        self.saved_example(saved)
    }

    /// Count only the new destination of a fully verified variation.
    pub fn add_qc_variation(&mut self, saved: &SavedTone) -> Result<()> {
        let proof = saved.receipt();
        ensure!(
            saved.variation_source.is_some()
                && proof["format"] == "rigzen.qc.variation-saved"
                && proof["original_working_bytes_restored"] == true
                && proof["source_position"] != proof["destination"],
            "expected a QC variation with its original preset restored"
        );
        self.saved_example(saved)
    }

    fn saved_example(&mut self, saved: &SavedTone) -> Result<()> {
        let scope = self
            .qc_scope
            .as_mut()
            .context("include a QC catalog before a saved example")?;
        let (declarations, unit) = saved.inventory_scope()?;
        ensure!(
            Some(&declarations) == scope.declarations.as_ref()
                && scope.unit.as_deref().is_none_or(|id| id == unit),
            "different QC inventory catalog or unit"
        );
        let proof = saved.receipt();
        let paired = proof.get("paired_h90");
        let format_verified = match paired {
            None => proof["version"] == 1,
            Some(pair) => {
                saved.variation_source.is_some()
                    && proof["version"] == 2
                    && pair["on_load_preserved"] == true
                    && pair["active_slot_matched"] == true
                    && pair["saved_positions_unchanged"] == 99
                    && pair["h90_configuration_writes"] == 0
                    && pair["midi_transmission_verified"] == false
                    && pair["observed_us"]
                        .as_array()
                        .is_some_and(|reads| reads.len() == 4)
            }
        };
        ensure!(
            format_verified
                && proof["saved"] == true
                && proof["create_count"] == 1
                && proof["selection_count"] == 2
                && proof["persisted_across_recall"] == true
                && proof["working_settings_match"] == true
                && proof["unrelated_records_unchanged"] == 255
                && proof["all_records_unchanged_during_recall"] == 256,
            "requires a verified QC save, departure and recall"
        );
        let id = proof["save_id"].as_str().context("missing QC save ID")?;
        let reads = proof["evidence_sha256"]
            .as_str()
            .context("missing QC recall evidence")?;
        ensure!(
            scope.count() < 99 && !scope.saves.contains(id) && !scope.observations.contains(reads),
            "duplicate or excessive QC saves"
        );
        let mut blocks: Vec<_> = saved.inventory_blocks().collect();
        ensure!(!blocks.is_empty(), "empty saved QC example");
        // Include repeated instances without publishing their grid order.
        blocks.sort_unstable();
        let n = scope.count() + 1;
        let stages = Stages {
            author: Supported,
            live: Supported,
            scene: NotApplicable,
            save: Supported,
            recall: Supported,
            ..Stages::default()
        };
        let mut evidence = json!({"save_example":n,"blocks":blocks.len(),"departure_verified":true,
                "working_settings_match":true,"unrelated_records_unchanged":255,
                "active_route":active_route(&proof["checked_route"]),
                "last_structure":saved.last_structure,
                "variation_source":saved.variation_source,
                "all_records_unchanged_during_recall":256,"independent_saved_bytes_verified":false});
        if paired.is_some() {
            evidence["paired_h90"] = json!({
                "on_load_preserved":true, "full_target_reads":4,
                "active_slot_matched":true, "saved_positions_unchanged":99,
                "midi_transmission_verified":false, "h90_configuration_writes":0
            });
        }
        if let Some(count) = saved.visit_edits {
            evidence["reopened"] = json!({"verified_setting_requests":count,
                "repeat_preview_requests":0, "route_preserved":true});
        }
        self.rows.push(Row::new(
            format!("qc/saved/{n:02}"),
            "qc_save",
            "Quad Cortex",
            match saved.variation_source {
                Some("adopted") => "Variation of an adopted preset",
                Some(_) => "Variation of a reopened preset",
                None => "Catalog session",
            },
            stages,
            "verified_working_recall",
            evidence,
        ));
        for (i, (id, model)) in blocks.into_iter().enumerate() {
            self.rows.push(Row::new(
                format!("qc/saved/{n:02}/block/{:02}", i + 1),
                "qc_saved_block",
                model,
                &format!("Model {id}"),
                stages,
                "verified_working_recall",
                json!({"save_example":n,"model_id":id,"working_settings_match":true}),
            ));
        }
        self.scopes.insert(
            format!("qc/saved/{n:02}"),
            profile::hash(&(id, reads, unit, declarations))?,
        );
        scope.unit.get_or_insert_with(|| unit.to_owned());
        scope.saves.insert(id.to_owned());
        scope.observations.insert(reads.to_owned());
        Ok(())
    }
}
