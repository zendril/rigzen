//! Offline evidence only. Recreate the pinned plan and check the insertion
//! snapshots and per-control journal in sequence. A stopped batch contributes
//! only the complete prefix that returned to verified blank grids.
use super::*;
use crate::qc::{Catalog, source::repository::Measurement};
use std::collections::BTreeMap;

// Scalar journals name every transition. Recompute its intent and
// readback from the model and insertion, accepting only recorder metadata.
fn expect(events: &[Value], at: &mut usize, expected: &Value) -> Result<()> {
    let mut row = events.get(*at).context("truncated QC gated trial")?.clone();
    let fields = row.as_object_mut().context("invalid QC gated event")?;
    fields.remove("sequence");
    fields.remove("file");
    ensure!(row == *expected, "unexpected QC gated trial event");
    *at += 1;
    Ok(())
}

impl Catalog {
    // A single insertion can expose many additional defaults. These are
    // observations only, even when the values agree.
    pub(super) fn insertion_defaults(
        &self,
        id: u32,
        grid: &[u8],
    ) -> Result<BTreeMap<String, Value>> {
        let mut defaults = BTreeMap::new();
        for p in self.trial(id)?.probes {
            if let Ok((actual, _)) = compare::scalar(grid, id, p.index, p.target) {
                defaults.insert(
                    p.key,
                    json!({"index":p.index,"unit":p.unit,
                    "declared_display":p.declared,"expected_normalized":p.expected,
                    "insertion_normalized":actual,
                    "matches_declaration":(actual-p.expected).abs()<=0.000002}),
                );
            }
        }
        Ok(defaults)
    }

    pub fn with_trials(
        mut self,
        source: VacantGrid,
        preview: &[u8],
        journal: &[u8],
        mut read_grid: impl FnMut(usize) -> Result<Vec<u8>>,
    ) -> Result<Self> {
        crate::check_size(preview)?;
        ensure!(journal.len() <= 16 * 1024 * 1024, "oversized QC journal");
        let review: Value = serde_json::from_slice(preview)?;
        // Replays consume the catalog. A failed replay cannot expose this entry.
        // The checked plan and events also bind the original grid and readbacks.
        self.bind_review(preview, journal);
        if review["format"] == plan::coupled::FORMAT {
            plan::coupled::replay(&mut self, source, &review, journal, read_grid)?;
            return Ok(self);
        }
        if review["format"] == plan::looper::FORMAT {
            plan::looper::replay(&mut self, source, &review, journal, read_grid)?;
            return Ok(self);
        }
        if review["format"] == scene_control::FORMAT
            || review["format"] == scene_control::TWO_SWITCH
        {
            scene_control::replay(&mut self, source, &review, journal, read_grid)?;
            return Ok(self);
        }
        if review["format"] == microphones::FORMAT {
            microphones::replay(&mut self, source, &review, journal, read_grid)?;
            return Ok(self);
        }
        if review["format"] == structure::FORMAT {
            structure::replay(&mut self, source, &review, journal, read_grid)?;
            return Ok(self);
        }
        ensure!(
            review["format"] == "rigzen.qc.verification",
            "expected a model trial plan"
        );
        let plan = if review["version"] == 7 {
            VerificationPlan::numeric_subset(
                source,
                serde_json::from_value(review["alternate"].clone())?,
                &serde_json::from_value::<Vec<u32>>(review["model_ids"].clone())?,
                serde_json::from_value(review["isolation"].clone())?,
                serde_json::from_value(review["numeric_keys"].clone())?,
                review
                    .get("measured_start_bits")
                    .cloned()
                    .map(serde_json::from_value)
                    .transpose()?
                    .unwrap_or_default(),
            )?
        } else {
            VerificationPlan::for_schema(
                source,
                serde_json::from_value(review["alternate"].clone())?,
                &serde_json::from_value::<Vec<u32>>(review["model_ids"].clone())?,
                serde_json::from_value(review["per_model"].clone())?,
                serde_json::from_value(review["discard_existing"].clone())?,
                serde_json::from_value(review["isolation"].clone())?,
                serde_json::from_value(review["version"].clone())?,
            )?
        };
        ensure!(
            review["plan_id"] == plan.approval,
            "QC trial and backup differ"
        );
        let gated = plan.records_scalar_grids();
        if gated {
            ensure!(
                review == serde_json::from_slice::<Value>(&serde_json::to_vec(plan.review())?)?,
                "changed QC gated trial review"
            );
        }
        let mut events = Vec::new();
        for line in journal.split(|&b| b == b'\n').filter(|l| !l.is_empty()) {
            let row: Value = serde_json::from_slice(line)?;
            ensure!(
                events.len() < 65536 && row["sequence"] == events.len() + 1,
                "invalid QC journal sequence"
            );
            if gated && let Some(file) = row.get("file") {
                ensure!(
                    file == &format!("grid-{:06}.pb", events.len() + 1),
                    "invalid QC observation file"
                );
            }
            events.push(row);
        }
        ensure!(
            events.first().is_some_and(|e| e["observed"] == "before"
                && e["sha256"] == crate::digest(plan.source.working_grid())),
            "QC starting grid differs"
        );
        if gated {
            ensure!(
                events[0]["plan_id"] == plan.approval
                    && read_grid(1)? == plan.source.working_grid(),
                "QC gated trial started with a different review or snapshot"
            );
        }
        if matches!(review["version"].as_u64(), Some(9 | 11 | 12 | 17 | 19)) {
            let outputs: crate::qc::sweep::Outputs =
                serde_json::from_value(events[0]["output_state"].clone())?;
            outputs.guard(plan.isolation)?;
        }
        let mut position = plan.source.position();
        let mut blank = plan.source.working_grid().to_vec();
        let mut current = if plan.source.dirty() {
            ensure!(
                events
                    .get(2)
                    .is_some_and(|e| e["observed"] == "clean_blank" && e["position"] == plan.spare),
                "missing clean starting observation"
            );
            3
        } else {
            1
        };
        let mut rows = BTreeMap::new();
        let mut active_pairs = Vec::new();
        let mut activated_pairs = Vec::new();
        let mut two_switch_starts = Vec::new();
        let mut sync_starts = BTreeMap::new();
        let mut parent_starts = BTreeMap::new();
        let mut polarity_starts = BTreeMap::new();
        for t in &plan.trials {
            let Some(last) = events[current..]
                .iter()
                .position(|e| e["observed"] == "clean_blank")
            else {
                break;
            };
            let step = &events[current..=current + last];
            ensure!(
                step.len() >= 5
                    && step[0]["intent"] == "insert"
                    && step[0]["model"] == t.id
                    && step[1]["observed"] == "insertion_readback"
                    && step[1]["model"] == t.id,
                "missing QC insertion record for {}",
                t.id
            );
            let grid = read_grid(current + 2)?;
            let hash = crate::digest(&grid);
            ensure!(step[1]["sha256"] == hash, "QC insertion evidence differs");
            if gated {
                ensure!(
                    step[0]["position"] == position && step[0]["before"] == crate::digest(&blank),
                    "QC gated trial insertion started from a different position or grid"
                );
                compare::inserted(&blank, &grid, t)?;
            }
            let actual = crate::qc::decode_binary(&grid)?;
            ensure!(
                actual
                    .chains
                    .get(2)
                    .and_then(|r| r.models.first())
                    .is_some_and(|c| c.hash == t.id && c.params.len() == t.count + 1),
                "wrong QC insertion or layout"
            );
            let mut settings = BTreeMap::new();
            let mut at = 2;
            let mut passed = std::collections::BTreeSet::new();
            for (ordinal, p) in t.probes.iter().enumerate() {
                if gated {
                    use plan::gated::{Exercise, exercise};
                    match exercise(t, ordinal, &grid, &passed)? {
                        Exercise::Skip(reason) => expect(step, &mut at, &reason)?,
                        Exercise::Test {
                            initial,
                            writes,
                            receipt,
                        } => {
                            for w in writes {
                                expect(step, &mut at, &w.intent)?;
                                expect(step, &mut at, &w.readback)?;
                                ensure!(
                                    read_grid(current + at)? == w.expected,
                                    "altered QC trial observation for {} {}",
                                    t.id,
                                    p.key
                                );
                            }
                            expect(step, &mut at, &receipt)?;
                            passed.insert(p.index);
                            if review["version"] == 6
                                && let Some(gate) = &p.gate
                                && passed.contains(&gate.index)
                            {
                                let pair = (t.id, gate.index, p.index);
                                if gate.initial.to_bits() == gate.required.to_bits() {
                                    active_pairs.push(pair);
                                } else {
                                    activated_pairs.push(pair);
                                }
                            }
                            settings.insert(p.key.clone(),json!({"index":p.index,"unit":p.unit,
                                "insertion_normalized":initial,"tested_display":p.tested_value(),"tested_normalized":p.target}));
                        }
                    }
                    continue;
                }
                let e = step.get(at).context("truncated QC evidence")?;
                ensure!(e["model"] == t.id, "mismatched QC evidence");
                if e["skipped"].is_string() {
                    ensure!(e["index"] == p.index, "mismatched skipped QC index");
                    at += 1;
                    continue;
                }
                let (from, edited) = compare::scalar(&grid, t.id, p.index, p.target)?;
                let entries = step
                    .get(at..at + 3)
                    .context("missing QC reversal evidence")?;
                let restore = &entries[1];
                let done = &entries[2];
                ensure!(
                    e["intent"] == "probe"
                        && e["from_bits"] == from.to_bits()
                        && e["probe"]["index"] == p.index
                        && e["probe"]["key"] == p.key
                        && e["probe"]["target"]
                            .as_f64()
                            .is_some_and(|x| (x as f32).to_bits() == p.target.to_bits())
                        && (review["version"] != 5 || e["probe"] == serde_json::to_value(p)?)
                        && p.matches_insertion(from)
                        && from != p.target
                        && restore["intent"] == "restore"
                        && restore["model"] == t.id
                        && restore["index"] == p.index
                        && restore["observed_sha256"] == crate::digest(&edited)
                        && done["verified"] == "shared_scalar"
                        && done["model"] == t.id
                        && done["insertion_bits"] == from.to_bits()
                        && done["probe"] == e["probe"]
                        && done["restored_sha256"] == hash,
                    "inconsistent QC evidence for {} {}",
                    t.id,
                    p.key
                );
                settings.insert(p.key.clone(),json!({"index":p.index,"unit":p.unit,
                    "insertion_normalized":from,"tested_display":p.tested_value(),"tested_normalized":p.target}));
                at += 3;
            }
            if t.bypass_test && matches!(review["version"].as_u64(), Some(9 | 12)) {
                let (from, changed) = compare::bypass(&grid, 0, t.id)?;
                // Historical generated v9 trials allowed either initial state.
                // Registered v9 trials have always required an active insertion.
                ensure!(
                    if review["version"] == 12 {
                        from
                    } else {
                        !from || crate::qc::models::model(t.id).is_none()
                    },
                    "QC trial started with the wrong bypass state"
                );
                for (before, value, after) in [(&grid, !from, &changed), (&changed, from, &grid)] {
                    expect(
                        step,
                        &mut at,
                        &json!({"intent":"bypass","model":t.id,"value":value,"before":crate::digest(before)}),
                    )?;
                    expect(
                        step,
                        &mut at,
                        &json!({"observed":"shared_bypass","model":t.id,"sha256":crate::digest(after)}),
                    )?;
                    ensure!(
                        read_grid(current + at)? == *after,
                        "QC shared bypass readback changed"
                    );
                }
                expect(
                    step,
                    &mut at,
                    &json!({"verified":"shared_bypass","model":t.id,"initial":from,"restored_sha256":hash}),
                )?;
            } else if t.bypass_test {
                let log = step
                    .get(at..at + 3)
                    .context("missing shared bypass checks")?;
                let (from, changed) = compare::bypass(&grid, 0, t.id)?;
                ensure!(
                    log.iter().all(|e| e["model"] == t.id)
                        && log[0]["intent"] == "bypass"
                        && log[0]["value"] == !from
                        && log[0]["before"] == hash
                        && log[1]["intent"] == "bypass"
                        && log[1]["value"] == from
                        && log[1]["before"] == crate::digest(&changed)
                        && log[2]["verified"] == "shared_bypass"
                        && log[2]["initial"] == from
                        && log[2]["restored_sha256"] == hash,
                    "invalid QC shared bypass evidence"
                );
                at += 3;
            }
            ensure!(
                at + 3 == step.len()
                    && step[at]["verified"] == "model"
                    && step[at]["model"] == t.id
                    && step[at]["tested"] == settings.len()
                    && step[at + 1]["intent"] == "select_verified_blank"
                    && step[at + 1]["from_sha256"] == hash
                    && step[at + 1]["position"] == step[at + 2]["position"],
                "missing completed QC trial"
            );
            if gated {
                position = if position == plan.spare {
                    plan.source.position()
                } else {
                    plan.spare
                };
                blank = read_grid(current + step.len())?;
                let returned = crate::qc::decode_binary(&blank)?;
                ensure!(
                    step[at + 1]["dirty"] == true
                        && step[at + 2]["position"] == position
                        && step[at + 2]["sha256"] == crate::digest(&blank)
                        && (position != plan.source.position()
                            || blank == plan.source.working_grid())
                        && returned.chains.len() == 4
                        && returned.chains[2].in_portid == 0
                        && returned.chains[2].out_portid == 0
                        && returned
                            .chains
                            .iter()
                            .all(|r| r.models.len() == 8 && r.models.iter().all(|m| m.hash == 0)),
                    "missing verified blank after gated QC trial"
                );
            }
            if review["version"] == 6 {
                two_switch_starts.extend(self.two_switch_starts(t, &passed, &grid)?);
                sync_starts.extend(self.sync_starts(t, &passed, &grid));
                parent_starts.extend(self.parent_starts(t, &passed, &grid));
            }
            if let Some(version @ (6 | 11)) = review["version"].as_u64() {
                polarity_starts.extend(self.polarity_observation(t, &passed, &grid, version as u8));
            }
            // This method consumes the catalog. Failed or incomplete v9/v11
            // journals cannot publish observations or qualify a v21 preview.
            if let Some(version @ (9 | 11)) = review["version"].as_u64() {
                self.note_mic_start(
                    t.id,
                    version as u8,
                    &plan.approval,
                    plan.source.observed_us(),
                    &grid,
                )?;
            }
            let defaults = self.insertion_defaults(t.id, &grid)?;
            if let Ok((from, _)) = compare::bypass(&grid, 0, t.id) {
                self.record_inserted_bypass(t.id, from);
            }
            rows.insert(
                t.id,
                Measurement {
                    settings,
                    defaults,
                    bypass: t.bypass_test,
                },
            );
            current += step.len();
        }
        ensure!(!rows.is_empty(), "no completed QC model trials in journal");
        let complete_batch = rows.len() == plan.trials.len();
        if matches!(review["version"].as_u64(), Some(9..=12 | 17 | 19)) {
            let verified = plan.trials.iter().map(|t| t.probes.len()).sum::<usize>();
            ensure!(
                complete_batch
                    && plan
                        .trials
                        .iter()
                        .all(|t| rows[&t.id].settings.len() == t.probes.len())
                    && completed_shared_run(
                        &plan,
                        &events[current..],
                        current,
                        position,
                        &blank,
                        &mut read_grid,
                    )?
                    && events.last().is_some_and(|e| e["shared_bypass_verified"]
                        == if matches!(review["version"].as_u64(), Some(9 | 12)) {
                            plan.trials.len()
                        } else {
                            0
                        }
                        && e["shared_parameters_verified"] == verified
                        && e["audio_playback"] == false),
                "incomplete shared bypass or cabinet trial"
            );
        }
        // A malformed or incomplete older batch may still contribute its
        // original shared prefix. Never count that prefix toward v25.
        let polarity_complete = !polarity_starts.is_empty()
            && complete_batch
            && !plan.source.dirty()
            && events.last().is_some_and(|e| {
                e["shared_bypass_verified"] == 0
                    && e["shared_parameters_verified"]
                        == rows.values().map(|m| m.settings.len()).sum::<usize>()
                    && e["audio_playback"] == false
            });
        self.add_observations(
            plan.review()["catalog_sha256"]
                .as_str()
                .context("missing QC digest")?,
            plan.source.device(),
            rows,
        )?;
        if review["version"] == 11 {
            self.record_cabinet_trials(&plan.trials);
            if polarity_complete {
                self.record_polarity_starts(
                    11,
                    &plan.approval,
                    plan.source.observed_us(),
                    polarity_starts,
                )?;
            }
        } else if review["version"] == 6
            && polarity_complete
            && matches!(
                completed_shared_run(
                    &plan,
                    &events[current..],
                    current,
                    position,
                    &blank,
                    &mut read_grid
                ),
                Ok(true)
            )
        {
            self.record_polarity_starts(
                6,
                &plan.approval,
                plan.source.observed_us(),
                polarity_starts,
            )?;
        } else if let Some(version @ (17 | 19)) = review["version"].as_u64() {
            self.record_hidden_trials(version as u8, &plan.approval, &plan.trials);
        }
        // A completed prefix can still contribute ordinary shared settings.
        // A new scene trial needs both addresses from the very same v6 run,
        // with the clean starting blank restored and the final result present.
        if !(active_pairs.is_empty()
            && activated_pairs.is_empty()
            && two_switch_starts.is_empty()
            && sync_starts.is_empty()
            && parent_starts.is_empty())
            && complete_batch
            && !plan.source.dirty()
            && completed_shared_run(
                &plan,
                &events[current..],
                current,
                position,
                &blank,
                &mut read_grid,
            )?
        {
            self.record_active_pairs(&plan.approval, active_pairs);
            self.record_activated_pairs(&plan.approval, activated_pairs);
            self.record_two_switch_starts(&plan.approval, two_switch_starts);
            self.record_sync_starts(&plan.approval, sync_starts);
            self.record_parent_starts(&plan.approval, parent_starts);
        }
        Ok(self)
    }
}

fn completed_shared_run(
    plan: &VerificationPlan,
    tail: &[Value],
    current: usize,
    position: u8,
    blank: &[u8],
    read_grid: &mut impl FnMut(usize) -> Result<Vec<u8>>,
) -> Result<bool> {
    let start = plan.source.position();
    let result = match tail {
        [result] if position == start && blank == plan.source.working_grid() => result,
        [select, returned, result]
            if position != start
                && select["intent"] == "select_verified_blank"
                && select["position"] == start
                && select["dirty"] == false
                && select["from_sha256"] == crate::digest(blank)
                && returned["observed"] == "clean_blank"
                && returned["position"] == start
                && returned["sha256"] == crate::digest(plan.source.working_grid())
                && read_grid(current + 2)? == plan.source.working_grid() =>
        {
            result
        }
        _ => return Ok(false),
    };
    Ok(result["format"] == "rigzen.qc.verification.result"
        && result["version"] == plan.review()["version"]
        && result["plan_id"] == plan.approval
        && result["catalog_sha256"] == plan.review()["catalog_sha256"]
        && result["models_inserted"] == plan.trials.len()
        && result["returned_to_start"] == true
        && result["clean_blank"] == true
        && result["directory_unchanged"] == true
        && result["saved_preset_writes"] == 0)
}
