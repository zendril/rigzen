use super::*;
use crate::h90::install::{LiveSaved, RecordedRecall};

impl Builder {
    /// Saved examples have their own population. Never join these to other
    /// selections using only an algorithm, address or display label.
    pub fn add_h90_save(
        &mut self,
        saved: &LiveSaved<'_>,
        library: &Library,
        record: &RecordedRecall,
        reconstructed: bool,
    ) -> Result<()> {
        ensure!(
            self.h90.is_some(),
            "include an H90 selection before a saved example"
        );
        ensure!(
            self.library_id.as_ref() == Some(&saved.inventory_id(library)?),
            "different H90 inventory library"
        );
        let RecordedRecall {
            log,
            read,
            snapshot,
            events,
        } = record;
        let mut outcome = match saved.recalled(log, read, snapshot, events) {
            Ok((verified, _)) => verified,
            Err(strict) => {
                saved
                    .inspect_recall(log, read, snapshot, events)
                    .with_context(|| {
                        format!("could not validate the H90 difference after {strict}")
                    })?
                    .0
            }
        };
        if let Some(diff) = outcome["recall_differences"].as_array() {
            let matched = saved.matches_by_change(read, diff)?;
            outcome["matched_changes"] = json!(matched);
        }
        outcome["reconstructed_from_observations"] = reconstructed.into();
        self.record_save(saved.receipt(), &outcome)
    }

    fn record_save(&mut self, receipt: &Value, recall: &Value) -> Result<()> {
        let id = receipt["save_id"].as_str().context("missing H90 save ID")?;
        ensure!(
            self.saves.len() < 99 && !self.saves.contains(id),
            "duplicate or excessive H90 saves"
        );
        let live = &receipt["live"];
        let changes = live["changes"]
            .as_array()
            .context("missing H90 saved changes")?;
        ensure!(
            receipt["saved_readback_verified"] == true
                && receipt["working_edit_preserved"] == true
                && receipt["other_slots_unchanged"] == 98
                && receipt["original_slot_unchanged"] == true
                && live["matching_revision_writes"] == 0
                && !changes.is_empty()
                && recall["save_id"] == id
                && recall["saved_playlist_unchanged"] == true,
            "incomplete H90 saved example"
        );
        let exact = recall["recall_verified"] == true;
        let differences = recall["recall_differences"].as_array().map_or(0, Vec::len);
        ensure!(
            (exact && differences == 0 && recall["auditioned_controls_match"] == true)
                || (recall["recall_verified"] == false
                    && differences > 0
                    && recall["auditioned_controls_match"] == false),
            "inconsistent H90 recall evidence"
        );
        let targets = exact || recall["edited_targets_match"] == true;
        if !exact {
            let flags: Vec<bool> = serde_json::from_value(recall["matched_changes"].clone())?;
            ensure!(
                flags.len() == changes.len() && flags.iter().all(|m| *m) == targets,
                "H90 per-control recall evidence disagrees"
            );
        }
        let reason = if exact {
            "exact_recall"
        } else if targets {
            "other_recall_difference"
        } else {
            "edited_target_difference"
        };
        let n = self.saves.len() + 1;
        let mut rows = Vec::new();
        let mut names = BTreeMap::new();
        for (i, item) in changes.iter().enumerate() {
            let side = item["side"].as_str().context("missing saved side")?;
            let name = item["algorithm"]
                .as_str()
                .context("missing saved algorithm")?;
            let control = item["control"].as_str().context("missing saved field")?;
            ensure!(
                matches!(side, "A" | "B") && names.insert(side, name).is_none_or(|v| v == name),
                "conflicting H90 saved changes"
            );
            let matched = exact || recall["matched_changes"][i] == true;
            let (status, field_reason) = if exact {
                (Supported, reason)
            } else if matched {
                (Partial, "matched_in_inexact_recall")
            } else {
                (Blocked, "edited_target_difference")
            };
            rows.push(Row::new(format!("h90/saved/{n:02}/{side}/{i}"), "h90_saved_control",
                name,control, Stages {understand:Supported,author:Supported,live:Supported,
                    scene:NotApplicable,save:Supported,recall:status,..Stages::default()},field_reason,
                json!({"save_example":n,"side":side,"unit":item["unit"],"all_edited_targets_matched":targets,
                    "edited_target_matched":matched,"full_recall":exact,"other_slots_preserved":98})));
        }
        let label = names.values().copied().collect::<Vec<_>>().join(" + ");
        rows.push(Row::new(
            format!("h90/saved/{n:02}"),
            "h90_save",
            &label,
            "Edited effects",
            Stages {
                author: Supported,
                live: Supported,
                scene: NotApplicable,
                save: Supported,
                recall: if exact { Supported } else { Blocked },
                ..Stages::default()
            },
            reason,
            json!({"save_example":n,"changes":changes.len(),"other_slots_preserved":98,
                "matching_revision_planned_writes":0,"all_edited_targets_matched":targets,
                "reconstructed_from_observations":recall["reconstructed_from_observations"],
                "recall_differences":differences,"full_recall":exact}),
        ));
        self.scopes.insert(
            format!("h90/saved/{n:02}"),
            profile::hash(&(&self.library_id, id))?,
        );
        self.saves.insert(id.to_owned());
        self.rows.extend(rows);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_saved_edit_is_not_an_exact_recall_or_a_general_knob_claim() -> Result<()> {
        let mut b = Builder::default();
        let mut receipt = json!({
            "save_id":"synthetic","saved_readback_verified":true,"other_slots_unchanged":98,
            "original_slot_unchanged":true,"working_edit_preserved":true,
            "live":{"matching_revision_writes":0,"changes":[{"algorithm":"Demo","side":"B","control":"Depth","to":1}]}
        });
        let mut outcome = json!({"save_id":"synthetic","saved_playlist_unchanged":true,
            "recall_verified":false,"auditioned_controls_match":false,
            "edited_targets_match":true,"matched_changes":[true],"recall_differences":[{"index":7}]});
        b.record_save(&receipt, &outcome)?;
        assert!(b.record_save(&receipt, &outcome).is_err());
        receipt["save_id"] = "different".into();
        assert!(b.record_save(&receipt, &outcome).is_err());
        outcome["save_id"] = "different".into();
        outcome["recall_verified"] = true.into();
        outcome["auditioned_controls_match"] = true.into();
        assert!(b.record_save(&receipt, &outcome).is_err());
        outcome["recall_differences"] = json!([]);
        b.record_save(&receipt, &outcome)?;
        receipt["save_id"] = "mixed".into();
        receipt["live"]["changes"]
            .as_array_mut()
            .unwrap()
            .push(json!({"algorithm":"Demo","side":"B","control":"Pitch","to":2}));
        let mut mixed = json!({"save_id":"mixed","saved_playlist_unchanged":true,
            "recall_verified":false,"auditioned_controls_match":false,
            "edited_targets_match":false,"matched_changes":[true,true],
            "recall_differences":[{"index":8}]});
        assert!(b.record_save(&receipt, &mixed).is_err());
        mixed["matched_changes"][1] = false.into();
        b.record_save(&receipt, &mixed)?;
        let result = b.finish()?;
        let drift = result.query(Query {
            kind: Some("h90_saved_control"),
            stage: Some("recall"),
            state: Some("blocked"),
            ..Default::default()
        })?;
        assert_eq!(drift["matches"], 1);
        assert_eq!(drift["rows"][0]["control"], "Pitch");
        assert_eq!(result.header["totals"]["h90_save"]["save"]["supported"], 3);
        assert_eq!(
            result.header["totals"]["h90_save"]["recall"]["supported"],
            1
        );
        assert_eq!(result.header["totals"]["h90_save"]["recall"]["blocked"], 2);
        assert_eq!(
            result.header["totals"]["h90_saved_control"]["recall"]["partial"],
            2
        );
        assert!(result.header["totals"].get("h90_knob").is_none());
        Ok(())
    }
}
