//! Offline diagnosis only. A later clean selection cannot repair a failed
//! first recall or issue an approval to leave the current working program.
use super::*;
use crate::h90::install::RecordedRecall;
use std::collections::BTreeMap;

type Address = [u32; 3];

fn first_read(report: &Value) -> Value {
    json!({
        "auditioned_controls_match":false, "edited_targets_match":report["edited_targets_match"],
        "other_saved_positions_different_since_save":0,
        "recall_differences":report["recall_differences"]
    })
}

impl LiveSaved<'_> {
    /// Diagnose the first failure offline without requiring or suggesting
    /// a second selection. Keep diagnostics outside the signed return proof.
    pub fn diagnose_recall(&self, first: &RecordedRecall) -> Result<Value> {
        let (mut report, _) =
            self.inspect_recall(&first.log, &first.read, &first.snapshot, &first.events)?;
        let reads = [first_read(&report)];
        let properties = self.properties(&reads, &report)?;
        let recovery = self.recovery(&reads, &properties);
        report["recall_comparison"] = json!({
            "reads":reads,"properties":properties,"recovery":recovery,
            "saved_program_unchanged":true,"independent_reads_proven":false,
            "recall_cause_verified":false,"recall_verified":false,"automatic_retry":false
        });
        report["device_writes"] = 0.into();
        Ok(report)
    }

    /// Replay one failed saved-edit recall and ordinary library selections
    /// of those same saved bytes. The caller supplies each journal explicitly.
    pub fn compare_recalls(
        &self,
        draft: &NativeDraft,
        library: &Library,
        first: &RecordedRecall,
        later: impl IntoIterator<Item = Result<RecordedRecall>>,
    ) -> Result<Value> {
        let (mut report, _) =
            self.inspect_recall(&first.log, &first.read, &first.snapshot, &first.events)?;
        let mut reads = vec![first_read(&report)];
        let mut seen = BTreeSet::new();
        for record in later {
            let RecordedRecall {
                log,
                read,
                snapshot,
                events,
            } = record?;
            let prior = &log.before;
            // Other programs may have been imported *between* selections.
            // Each selection still independently checks all 99 positions.
            ensure!(
                prior.profile == self.after.profile
                    && prior.list == self.after.list
                    && prior.name == self.after.name
                    && prior.entries.get(&self.slot) == self.after.entries.get(&self.slot),
                "different H90 device profile, playlist or saved program"
            );
            let plan = draft.library_selection(prior, self.slot)?;
            ensure!(
                plan.preview()["source_sha256"] == self.proof["draft_sha256"],
                "different H90 saved draft"
            );
            self.checked_selection(&plan, &log, &read, &snapshot, &events)?;
            ensure!(
                seen.insert((prior.fingerprint()?, log.after.fingerprint()?)),
                "duplicate H90 recall observations cannot establish a repeat"
            );
            let differences =
                wire_live::recall_changes(&self.session.current.working_data, &read.working_data)?;
            let matched = self.edited_targets_match(&read, &differences)?;
            let other = self
                .after
                .entries
                .iter()
                .filter(|(slot, entry)| prior.entries.get(slot) != Some(*entry))
                .count();
            reads.push(json!({
                "auditioned_controls_match":differences.is_empty(), "edited_targets_match":matched,
                "other_saved_positions_different_since_save":other, "recall_differences":differences
            }));
        }
        ensure!(reads.len() > 1, "expected a later H90 library recall");
        let properties = self.properties(&reads, &report)?;
        // Never suppress the exact failure if an optional new proposal cannot
        // be validated against the original pinned definition.
        let alternative = self.alternative(library, &properties).ok();
        let recovery = self.recovery(&reads, &properties);
        report["recall_comparison"] = json!({
            "recovery":recovery,
            "reads":reads, "properties":properties, "alternate_audition":alternative,
            "saved_program_unchanged":true, "independent_reads_proven":false,
            "recall_cause_verified":false, "recall_verified":false
        });
        report["device_writes"] = 0.into();
        Ok(report)
    }

    fn recovery(&self, reads: &[Value], properties: &[Value]) -> Option<Value> {
        let [p] = properties else {
            return None;
        };
        let address: Address = serde_json::from_value(p["address"].clone()).ok()?;
        if self.names.get(address[0] as usize)? == "VocalShift" && address[1..] == [6, 14] {
            return checked_delay(reads, p);
        }
        let (target, requested) = self
            .session
            .changed_settings()
            .ok()?
            .into_iter()
            .find(|(t, _)| t.address == address)?;
        let warning = recall_checks::precision(target, requested)?;
        let single = reads.len() == 1 && p["pattern"] == "single";
        if warning["check"] == "measured_position_mismatch" {
            return (p["field"] == "position"
                && (single || p["pattern"] == "repeated")
                && p["scalar_unchanged"] == true
                && p["display_unchanged"] == true
                && p["auditioned_position"] == warning["position"]
                && p["saved_scalar"] == warning["requested"]
                && p["observed"]
                    .as_array()?
                    .iter()
                    .all(|v| *v == warning["recalled_position"]))
            .then(|| {
                let finding = if single {
                    "measured_position_difference"
                } else {
                    "repeated_measured_position_difference"
                };
                json!({"finding":finding,
                    "first_recall_verified":false,"check":warning,"automatic_retry":false})
            });
        }
        if p["field"] != "scalar"
            || !single && p["pattern"] != "repeated"
            || p["position_unchanged"] != true
            || p["display_unchanged"] != true
            || p["saved_scalar"] != p["auditioned_scalar"]
            || !p["observed"]
                .as_array()?
                .iter()
                .all(|v| *v == warning["rescaled"])
            || !p["adjacent_float"].as_array()?.iter().all(|v| *v == true)
        {
            return None;
        }
        Some(
            json!({"finding":"matches_single_precision_position_roundtrip",
            "first_recall_verified":false,"check":warning,"automatic_retry":false}),
        )
    }

    fn properties(&self, reads: &[Value], report: &Value) -> Result<Vec<Value>> {
        let rows = wire_live::rows(&self.session.current.working_data)?;
        let settings = self.session.changed_settings()?;
        let mut result = Vec::new();
        let changes = series(reads)?;
        for (&(address, property), series) in &changes {
            let row = rows
                .iter()
                .find(|r| r.address == address)
                .context("missing auditioned H90 knob")?;
            let side = if address[0] == 0 { "A" } else { "B" };
            let saved = report["working"]["knobs"]["sides"][side]["controls"]
                .as_array()
                .and_then(|controls| controls.iter().find(|c| c["address"] == json!(address)));
            let name = match (property, row.widget) {
                (0, _) => "scalar",
                (1, _) => "position",
                (2, 42) => "subdivision",
                _ => "display",
            };
            let unchanged = |key| !changes.contains_key(&(address, key));
            let mut item = json!({
                "side":side, "address":address, "control":row.name, "object":row.object,
                "edited":settings.iter().any(|(t,_)| t.address == address),
                "property":property, "field":name, "pattern":series.pattern(),
                "auditioned":series.before, "observed":series.values,
                "auditioned_scalar":row.value, "saved_scalar":saved.map(|s| &s["saved"]),
                "auditioned_display":row.display, "auditioned_position":row.position,
                "scalar_unchanged":unchanged(0),
                "position_unchanged":row.position.map(|_| unchanged(1)),
                "display_unchanged":row.display.as_ref().map(|_| unchanged(if row.widget == 42 { 3 } else { 2 }))
            });
            if name == "subdivision" {
                item["tempo_sync"] = row.tempo.into();
                if let Some(linked) = saved.and_then(|s| s["linked"].as_object()) {
                    item["saved_subdivision_present"] = linked.contains_key("subdivision").into();
                }
            } else if name == "scalar" && row.float {
                item["adjacent_float"] = json!(
                    series
                        .values
                        .iter()
                        .map(|v| {
                            let observed = v.as_f64().map(|n| (n as f32).to_bits());
                            observed == Some(row.value.next_up().to_bits())
                                || observed == Some(row.value.next_down().to_bits())
                        })
                        .collect::<Vec<_>>()
                );
            }
            result.push(item);
        }
        Ok(result)
    }

    // Propose leaving the affected controls at their original recalled
    // settings only for an isolated, repeated edited scalar discrepancy.
    // Position and display can move with that scalar. Never choose a nearby
    // scalar, edit an unrelated knob or use the failed save as the baseline.
    fn alternative(&self, library: &Library, properties: &[Value]) -> Result<Value> {
        let changes = self.session.changed_settings()?;
        let mut omit = Vec::new();
        for p in properties {
            ensure!(
                p["pattern"] == "repeated"
                    && p["edited"] == true
                    && p["field"] != "subdivision"
                    && properties
                        .iter()
                        .any(|q| q["address"] == p["address"] && q["field"] == "scalar"),
                "not an isolated repeated H90 scalar difference"
            );
            if p["field"] == "scalar" {
                let (t, accepted) = changes
                    .iter()
                    .find(|(t, _)| json!(t.address) == p["address"])
                    .context("missing edited H90 target")?;
                omit.push(json!({"side":t.side,"control":t.control,
                    "original":t.current,"accepted":accepted}));
            }
        }
        let mut tone = self.session.tone()?["definition"].clone();
        let settings = tone["settings"]
            .as_array_mut()
            .context("missing H90 live settings")?;
        settings.retain(|s| {
            !omit
                .iter()
                .any(|t| t["side"] == s["side"] && t["control"] == s["control"])
        });
        ensure!(
            !omit.is_empty() && settings.len() + omit.len() == changes.len(),
            "unexpected H90 settings"
        );
        let parsed = LiveTone::parse(&serde_json::to_vec(&tone)?)?;
        let proposal = self.session.plan(&self.session.tone_request(&parsed)?)?;
        let preview = proposal.preview_with_saving(self.session, library)?;
        let projection = &preview["save_projection"];
        ensure!(
            matches!(
                projection["status"].as_str(),
                Some("unchanged" | "native_roundtrip")
            ) && projection["net_changes"] == parsed.settings().len()
                && projection.get("recall_checks").is_none(),
            "alternate H90 settings failed native projection"
        );
        Ok(json!({
            "basis":"original_pinned_program", "leave_original":omit,
            "settings":parsed.settings(), "save_projection":projection,
            "auditioned":false, "recall_verified":false
        }))
    }
}

/// Isolate the one unstored, inactive subdivision. Require an unchanged
/// saved value, active controls and edited targets on every selection.
/// Later matches are separate observations, never a repaired first recall.
fn checked_delay(reads: &[Value], p: &Value) -> Option<Value> {
    if p["object"] != "DelayC-obj"
        || p["control"] != "Delay C"
        || p["edited"] != false
        || p["field"] != "subdivision"
        || p["tempo_sync"] != false
        || p["saved_subdivision_present"] != false
        || p["scalar_unchanged"] != true
        || p["position_unchanged"] != true
        || p["display_unchanged"] != true
        || !p["saved_scalar"].is_number()
        || p["saved_scalar"] != p["auditioned_scalar"]
        || reads.is_empty()
        || reads[0]["auditioned_controls_match"] != false
        || !reads.iter().all(|r| r["edited_targets_match"] == true)
    {
        return None;
    }
    let exact = reads
        .iter()
        .enumerate()
        .skip(1)
        .filter_map(|(i, r)| (r["auditioned_controls_match"] == true).then_some(i + 1))
        .collect::<Vec<_>>();
    Some(json!({"finding":"isolated_inactive_unstored_subdivision",
        "first_recall_verified":false,"later_exact_selections":exact,
        "automatically_reselected":false,"stored_correction_available":false,
        "requires_separate_selection_review":true}))
}

struct Series {
    before: Value,
    values: Vec<Value>,
}

impl Series {
    fn pattern(&self) -> &'static str {
        // JSON numeric equality folds signed zeros. Compare the exact parsed
        // float images here, just as the underlying wire comparison does.
        let same = |a: &Value, b: &Value| {
            if let (Some(a), Some(b)) = (a.as_f64(), b.as_f64()) {
                a.to_bits() == b.to_bits()
            } else {
                a == b
            }
        };
        if self.values.len() == 1 {
            return "single";
        }
        let first = &self.values[0];
        if same(first, &self.before) {
            "later_only"
        } else if self.values.iter().any(|v| same(v, &self.before)) {
            "intermittent"
        } else if self.values.iter().all(|v| same(v, first)) {
            "repeated"
        } else {
            "variable"
        }
    }
}

fn series(reads: &[Value]) -> Result<BTreeMap<(Address, u32), Series>> {
    let mut result = BTreeMap::new();
    for (i, read) in reads.iter().enumerate() {
        for row in read["recall_differences"]
            .as_array()
            .context("missing H90 differences")?
        {
            let address: Address = serde_json::from_value(row["address"].clone())?;
            for change in row["changes"]
                .as_array()
                .context("missing H90 properties")?
            {
                let property = serde_json::from_value(change["property"].clone())?;
                // Every read passed the same full property comparison against
                // the audition. A missing delta therefore means exact equality.
                result
                    .entry((address, property))
                    .or_insert_with(|| Series {
                        before: change["before"].clone(),
                        values: vec![change["before"].clone(); reads.len()],
                    })
                    .values[i] = change["after"].clone();
            }
        }
    }
    Ok(result)
}

#[test]
fn exact_property_patterns_keep_signed_zeros_and_dormant_subdivisions() -> Result<()> {
    let row = |changes: Value| {
        json!({"recall_differences":[{
            "address":[1,6,1],"tempo_sync":false,"changes":changes
        }]})
    };
    let first = row(json!([
        {"property":0,"before":-0.0,"after":0.0},
        {"property":2,"before":7,"after":5}
    ]));
    let second = row(json!([{"property":0,"before":-0.0,"after":0.0}]));
    let properties = series(&[first, second])?;
    assert_eq!(properties[&([1, 6, 1], 0)].pattern(), "repeated");
    let linked = &properties[&([1, 6, 1], 2)];
    assert_eq!(linked.pattern(), "intermittent");
    assert_eq!(linked.values, [json!(5), json!(7)]);
    Ok(())
}

#[test]
fn unchanged_inactive_delay_can_isolate_but_never_verify_a_failed_selection() {
    let p = json!({"object":"DelayC-obj","control":"Delay C","edited":false,
        "field":"subdivision","tempo_sync":false,"saved_subdivision_present":false,
        "scalar_unchanged":true,"position_unchanged":true,"display_unchanged":true,
        "saved_scalar":17.,"auditioned_scalar":17.});
    let reads = [
        json!({"edited_targets_match":true,"auditioned_controls_match":false}),
        json!({"edited_targets_match":true,"auditioned_controls_match":true}),
    ];
    let single = checked_delay(&reads[..1], &p).unwrap();
    assert_eq!(single["first_recall_verified"], false);
    assert_eq!(single["later_exact_selections"], json!([]));
    let diagnosis = checked_delay(&reads, &p).unwrap();
    assert_eq!(diagnosis["first_recall_verified"], false);
    assert_eq!(diagnosis["later_exact_selections"], json!([2]));
    for key in [
        "edited",
        "tempo_sync",
        "saved_subdivision_present",
        "scalar_unchanged",
        "position_unchanged",
        "display_unchanged",
    ] {
        let mut changed = p.clone();
        changed[key] = json!(!p[key].as_bool().unwrap());
        assert!(checked_delay(&reads, &changed).is_none());
    }
}
