//! Verify every selected address independently on a disconnected row.
//! Reuse a single insertion for the controls on that block. Each reversal
//! retains only the assignments already checked on the same block.
use super::*;
use crate::qc::source::repository::Trial;

impl VerificationPlan {
    /// A bounded group of generated controls on alternating, verified blanks.
    pub fn scene_batch(
        source: VacantGrid,
        spare: u8,
        ids: &[u32],
        kind: &str,
        isolation: Isolation,
    ) -> Result<Self> {
        Self::build_scene_batch(source, spare, ids, kind, isolation, None, 8)
    }

    /// Verify only active numeric dependents and safe static choices with
    /// exact shared-mode evidence. Ordinary scene batch probes stay unchanged.
    pub fn dependent_scene_batch(
        source: VacantGrid,
        spare: u8,
        ids: &[u32],
        isolation: Isolation,
        measurements: &Catalog,
    ) -> Result<Self> {
        Self::build_scene_batch(
            source,
            spare,
            ids,
            "dependent",
            isolation,
            Some(measurements),
            8,
        )
    }

    /// Exercise every eligible numeric address using the measured insertion
    /// and exact tested step from this unit, including nonstandard defaults.
    pub fn measured_scene_batch(
        source: VacantGrid,
        spare: u8,
        ids: &[u32],
        isolation: Isolation,
        measurements: &Catalog,
    ) -> Result<Self> {
        Self::build_scene_batch(
            source,
            spare,
            ids,
            "measured",
            isolation,
            Some(measurements),
            8,
        )
    }

    /// Select only controls with prior shared proof, bound to the same
    /// device and exact initial settings on execution and replay.
    pub fn shared_scene_batch(
        source: VacantGrid,
        spare: u8,
        ids: &[u32],
        kind: &str,
        isolation: Isolation,
        measurements: &Catalog,
    ) -> Result<Self> {
        ensure!(
            matches!(
                kind,
                "shared-bypass"
                    | "shared"
                    | "activated"
                    | "sync"
                    | "sync-group"
                    | "parent-switch"
                    | "alternate-parent"
                    | "fixed-parents"
                    | "cabinet-phi"
                    | "hidden-room"
                    | "hidden-effects"
            ),
            "unsupported shared QC scene batch"
        );
        let profile = if kind == "shared" && ids.iter().all(|&id| measurements.cabinet_verified(id))
        {
            "cabinet"
        } else {
            kind
        };
        Self::build_scene_batch(
            source,
            spare,
            ids,
            profile,
            isolation,
            Some(measurements),
            8,
        )
    }

    fn build_scene_batch(
        source: VacantGrid,
        spare: u8,
        ids: &[u32],
        kind: &str,
        isolation: Isolation,
        measured: Option<&Catalog>,
        numeric_profile: u8,
    ) -> Result<Self> {
        ensure!(
            (1..=16).contains(&ids.len()),
            "choose 1 to 16 distinct QC models"
        );
        ensure!(
            matches!(
                (kind, measured.is_some()),
                ("numeric" | "switches" | "all" | "bypass", false)
                    | (
                        "dependent"
                            | "measured"
                            | "shared-bypass"
                            | "shared"
                            | "activated"
                            | "sync"
                            | "sync-group"
                            | "cabinet"
                            | "parent-switch"
                            | "alternate-parent"
                            | "fixed-parents"
                            | "cabinet-phi"
                            | "hidden-room"
                            | "hidden-effects",
                        true
                    )
            ),
            "unknown scene batch"
        );
        let hidden = matches!(kind, "hidden-room" | "hidden-effects");
        let parent = matches!(kind, "parent-switch" | "alternate-parent");
        let cabinet = kind == "cabinet";
        let kind = if cabinet { "shared" } else { kind };
        let mut plan = if kind == "bypass" {
            // Reuse v9's shared prerequisites. A scene batch additionally
            // requires generated models, including on evidence replay.
            Self::bypass_only(source, spare, ids, isolation)?
        } else {
            Self::for_schema(source, spare, ids, 0, false, isolation, numeric_profile)?
        };
        let catalog = Catalog::from_target(plan.source.target_data().1)?;
        if let Some(book) = measured {
            book.check_trial_device(plan.source.device())?;
            ensure!(
                book.target_sha()? == catalog.target_sha()?,
                "QC scene trial declarations differ"
            );
        }
        let mut controls = 0;
        let mut details = Vec::new();
        for trial in &mut plan.trials {
            let spec = catalog.spec(trial.id)?;
            if kind == "shared-bypass" {
                let book = measured.context("missing shared evidence")?;
                ensure!(
                    !matches!(spec.category, 13 | 14 | 27 | 29)
                        && spec.assets.is_none()
                        && !matches!(trial.id,13000..=13008 | 14000 | 14001 | 27000 | 29001..=29008),
                    "use an ordinary QC model for shared bypass assignment"
                );
                let start = book.measured_bypass_start(trial.id)?;
                trial.probes.clear();
                trial.bypass_test = true;
                trial.bypass = Some(start);
                let mut detail = bypass::review(trial)?;
                detail["initial_bypassed"] = start.into();
                details.push(detail);
                controls += 1;
                continue;
            }
            ensure!(
                hidden
                    || parent
                    || matches!(kind, "shared" | "sync-group")
                    || (spec.generated() && !matches!(spec.category, 13 | 14 | 27 | 29)),
                "use ordinary generated QC models for a scene batch"
            );
            if kind == "bypass" {
                details.push(bypass::review(trial)?);
                controls += 1;
                continue;
            }
            let mut details_for_trial = json!({"model":trial.id, "plugin":trial.plugin});
            if let Some(book) = measured {
                if hidden {
                    details_for_trial["shared_plan"] = book
                        .hidden_scene_probes(trial, kind == "hidden-room")?
                        .into();
                } else if kind == "cabinet-phi" {
                    details_for_trial =
                        book.cabinet_polarity_probes(trial, plan.source.observed_us())?;
                } else if cabinet {
                    book.cabinet_scene_probes(trial)?;
                } else if kind == "shared" {
                    book.shared_scene_probes(trial)?;
                } else if kind == "measured" {
                    book.measured_scene_probes(trial)?;
                } else {
                    let (children, approval) = if kind == "fixed-parents" {
                        book.fixed_parent_probes(trial.id)?
                    } else if parent {
                        book.parent_switch_probes(trial.id, kind == "alternate-parent")?
                    } else if kind == "sync-group" {
                        book.sync_group_probes(trial.id)?
                    } else if kind == "sync" {
                        book.sync_scene_probes(trial.id)?
                    } else if kind == "activated" {
                        book.activated_scene_probes(trial.id)?
                    } else {
                        book.dependent_scene_probes(trial.id)?
                    };
                    trial.probes = children;
                    details_for_trial["shared_v6_plan"] = approval.into();
                }
            } else {
                if kind == "switches" {
                    trial.probes.clear();
                }
                if kind != "numeric" {
                    trial.probes.extend(catalog.standalone_switches(trial.id)?);
                }
            }
            trial.bypass_test = false;
            ensure!(
                !trial.probes.is_empty(),
                "no eligible {kind} scene controls on {}",
                trial.id
            );
            let count = if parent || matches!(kind, "sync" | "sync-group") {
                1
            } else {
                trial.probes.len()
            };
            controls += count;
            ensure!(controls <= 192, "use fewer models per scene batch");
            let mut grid = rehearse::blank();
            let blank = grid.encode_to_vec();
            Step::Insert { model: trial.id }.packet(u64::MAX, &blank)?;
            let mut block = rehearse::synthetic(trial);
            for gate in trial.probes.iter().filter_map(|p| p.gate.as_ref()) {
                block.params[gate.index]
                    .param_values
                    .fill(crate::qc::preset::ParamValue::from_float(gate.initial));
            }
            grid.chains[2].models[0] = block;
            let insertion = grid.encode_to_vec();
            compare::inserted(&blank, &insertion, trial)?;
            changes(trial, insertion, kind, |task, old, _| {
                task.packet(u64::MAX, old)?;
                Ok(())
            })?;
            details_for_trial["controls"] = json!(trial.probes[..count]);
            if parent || matches!(kind, "sync" | "sync-group") {
                details_for_trial["preserve_shared"] =
                    json!(trial.probes[1..].iter().map(|p| {
                    json!({"index":p.index,"key":p.key,"measured_start":p.measured_start})
                }).collect::<Vec<_>>());
            }
            details.push(details_for_trial);
        }
        let version = if kind == "alternate-parent" {
            26
        } else if kind == "cabinet-phi" {
            25
        } else if kind == "fixed-parents" {
            24
        } else if kind == "parent-switch" {
            23
        } else if hidden {
            22
        } else if kind == "sync-group" {
            20
        } else if kind == "sync" {
            16
        } else if matches!(kind, "shared" | "activated") {
            13
        } else if kind == "shared-bypass" {
            12
        } else if kind == "bypass" {
            4
        } else if plan.trials.iter().any(Trial::has_band_gains) {
            3
        } else {
            2
        };
        let mut review = json!({
            "format":FORMAT,"version":version,"firmware":crate::firmware::COROS,
            "model_ids":ids,"kind":kind,"trials":details,"controls":controls,
            "start":plan.source.report(false)?,"alternate":spare,"isolation":isolation,
            "catalog_sha256":catalog.draft_sha(),"cell":"R3C1","disconnected_row":true,
            "grid_requests":ids.len()+3*controls,"scene":"A",
            "selection_requests":ids.len().next_multiple_of(2),
            "saved_preset_writes":0,"port_writes":0,"audio_playback":false,"looper_transport":false,
            "method":"Assign each listed setting, change A and reverse it. Check all scenes after each request. Clear the isolated block via the other blank and return to the clean start."
        });
        if matches!(kind, "bypass" | "shared-bypass") {
            review["method"] = json!(
                "Assign block bypass to scenes, invert A alone and restore it. Check the entire grid after every request. Clear each temporary assignment through the other blank and return to the clean start."
            );
            if kind == "shared-bypass" {
                review["requires_shared_reversal"] = true.into();
                review["requires_matching_initial_bypass"] = true.into();
            }
            review["bypass_assignments"] = ids.len().into();
            review["bypass_writes"] = (2 * ids.len()).into();
        } else if hidden {
            review["requires_shared_reversal"] = true.into();
            review["shared_version"] = if kind == "hidden-room" { 17 } else { 19 }.into();
            review["measured_values_only"] = true.into();
            review["asset_selection"] = false.into();
            review["audio_verified"] = false.into();
            review["method"] = json!(
                "Require the exact shared trial for each model and verify all measured starting values. Assign each listed hidden setting, apply its tested value on A and restore it exactly. Preserve B through H and all unrelated bytes. Clear the assignments through the other verified blank."
            );
        } else if cabinet {
            review["cabinet_scope"] = true.into();
            review["requires_shared_reversal"] = true.into();
            review["asset_selection"] = false.into();
            review["method"] = json!(
                "Require the exact v11 cabinet or IR loader reversal. Assign only independent measured controls. Change and restore A, preserving the other seven scenes and all selectors, paths and file names. Clear the assignment through the other verified blank."
            );
        } else if kind == "shared" {
            review["requires_shared_reversal"] = true.into();
            review["asset_selection"] = false.into();
            review["method"] = json!(
                "Require the exact measured insertion and shared reversal for each static choice, reviewed switch or loader number. Assign one setting at a time, change only scene A and reverse it. No file or mode dependency changes."
            );
        } else if kind == "measured" {
            review["measured_numeric"] = true.into();
            review["method"] = json!(
                "Require all measured insertion values. Assign each numeric setting, repeat its verified shared step on A and reverse it. Check every scene and return through the other blank."
            );
        } else if kind == "cabinet-phi" {
            review["requires_shared_reversal"] = true.into();
            review["asset_selection"] = false.into();
            review["room_writes"] = 0.into();
            review["method"] = json!(
                "Require matching v6 and v11 cabinet insertions on this QC. Recheck the whole cell and bypass mask before assigning either polarity switch. Invert and restore A on each separately. Preserve B through H, microphones, room and every unrelated byte. Return to the original blank."
            );
        } else if kind == "fixed-parents" {
            review["requires_shared_reversal"] = true.into();
            let mut parents = None;
            for trial in &plan.trials {
                let count = trial
                    .probes
                    .iter()
                    .filter_map(|p| p.gate.as_ref().map(|g| g.index))
                    .collect::<std::collections::BTreeSet<_>>()
                    .len();
                ensure!(
                    matches!(count, 1 | 2) && *parents.get_or_insert(count) == count,
                    "review one fixed-parent layout type per batch"
                );
            }
            let count = parents.context("missing fixed parent")?;
            review["fixed_shared_parents"] = count.into();
            review["shared_parent_writes"] = 0.into();
            review["asset_selection"] = false.into();
            review["method"] = if count == 1 {
                json!(
                    "Require the shared parent and every listed switch from one complete v6 trial on this QC. Keep the parent fixed. Assign each switch, invert A and reverse it exactly. Check every grid and return through the other blank."
                )
            } else {
                json!(
                    "Require both shared parents and each active child from one complete v6 trial on this QC. Leave both parents shared at insertion. Assign each listed child, change A and reverse it exactly. Check every grid and return through the other blank."
                )
            };
        } else if parent {
            review["requires_shared_reversal"] = true.into();
            review["shared_parent_writes"] = 0.into();
            review["shared_child_writes"] = 0.into();
            review["asset_selection"] = false.into();
            review["method"] = json!(
                "Require the same unit's complete v6 parent reversal. Check every dependent at its measured shared value. Assign only the parent, invert A, then reverse it exactly. Check all scenes and unrelated bytes and return to the original clean blank."
            );
            if kind == "alternate-parent"
                && plan
                    .trials
                    .iter()
                    .any(|t| t.probes[0].parent_choices().is_some())
            {
                review["measured_values_only"] = true.into();
                review["method"] = json!(
                    "Require the same QC's complete v6 reversal. Pin all companions at the measured shared values. Assign only the parent, repeat its verified step on A and reverse it exactly. Check every scene and unrelated byte and return to the original clean blank."
                );
            }
        } else if kind == "sync-group" {
            review["requires_shared_reversal"] = true.into();
            review["asset_selection"] = false.into();
            review["shared_parent_writes"] = 0.into();
            review["shared_child_writes"] = 0.into();
            review["method"] = json!(
                "Use the same unit's complete v6 SYNC reversal. Require each shared time, rate, note and companion mode to match its measured value. Assign only SYNC, invert scene A and restore it. Verify every grid and return to the original clean blank."
            );
        } else if kind == "sync" {
            review["requires_shared_reversal"] = true.into();
            review["asset_selection"] = false.into();
            review["shared_parent_writes"] = 0.into();
            review["shared_child_writes"] = 0.into();
            review["method"] = json!(
                "Require the same complete v6 trial for SYNC, the note and the time or rate. Verify all three shared insertion values. Assign only SYNC, invert A and restore it. Check both shared settings, all other scenes and every unrelated byte after each request. Return through the other verified blank."
            );
        } else if kind == "activated" {
            review["grid_requests"] = (ids.len() + 5 * controls).into();
            review["shared_parent_writes"] = (2 * controls).into();
            review["method"] = json!(
                "Verify each measured v6 parent and child. Activate the shared parent, assign only its child, change scene A, reverse that change and restore the parent. Check all scenes after every step and return to the initial clean blank."
            );
        } else if kind == "dependent" {
            review["fixed_shared_parent"] = true.into();
            review["method"] = json!(
                "Confirm the v6 parent and child insertion values. Keep the parent shared and fixed. Assign the child, change A and reverse it. Check every byte at each step and return through the other blank."
            );
        }
        plan.complete_trial(review)
    }
}

fn changes(
    trial: &Trial,
    mut grid: Vec<u8>,
    kind: &str,
    mut check: impl FnMut(Step, &[u8], &[u8]) -> Result<()>,
) -> Result<Vec<u8>> {
    if trial.bypass_test {
        return bypass::cycle(trial, &grid, check);
    }
    let activate = kind == "activated";
    // Validate the whole group before sending the first assignment.
    trial.check_room(&grid, 2, 0, true)?;
    for (ordinal, p) in trial.probes.iter().enumerate() {
        let table = compare::numeric_table(&grid, 2, 0, trial.id, p.index, false)?;
        if p.measured_start.is_some() {
            table.require_shared(&grid)?;
        }
        if kind != "sync"
            && let Some(gate) = &p.gate
        {
            let parent = compare::numeric_table(&grid, 2, 0, trial.id, gate.index, false)?;
            parent.require_shared(&grid)?;
            ensure!(
                gate.index != p.index
                    && (gate.initial.to_bits() != gate.required.to_bits()) == activate
                    && parent.values[0].to_bits() == gate.initial.to_bits()
                    && p.measured_start.map(f32::to_bits) == Some(table.values[0].to_bits()),
                "QC dependent scene trial requires unchanged shared parent and child values"
            );
        }
        ensure!(
            p.measured_start.map_or_else(
                || p.matches_insertion(table.values[0]),
                |raw| raw.to_bits() == table.values[0].to_bits()
            ) && if matches!(kind, "sync-group" | "parent-switch" | "alternate-parent")
                && ordinal > 0
            {
                p.measured_start == Some(p.target)
            } else {
                table.values[0] != p.target
            },
            "scene batch starting value differs for {} {}",
            trial.id,
            p.key
        );
    }
    // Parent trials carry read-only dependencies after the switch.
    // No dependency gets a packet or a scene receipt.
    let edits = if matches!(kind, "parent-switch" | "alternate-parent") {
        ensure!(
            (2..=if kind == "alternate-parent" { 8 } else { 7 }).contains(&trial.probes.len())
                && trial.probes[0].target != trial.probes[0].expected,
            "incomplete QC parent switch group"
        );
        &trial.probes[..1]
    } else if kind == "sync-group" {
        ensure!(
            (3..=6).contains(&trial.probes.len()) && trial.probes[0].key == "SYNC",
            "incomplete QC SYNC group"
        );
        &trial.probes[..1]
    } else if kind == "sync" {
        ensure!(trial.probes.len() == 3, "missing QC SYNC insertion checks");
        &trial.probes[..1]
    } else {
        &trial.probes[..]
    };
    for p in edits {
        let gate = if activate {
            let gate = p
                .gate
                .as_ref()
                .context("missing scene activation requirement")?;
            let (from, changed) = compare::scalar(&grid, trial.id, gate.index, gate.required)?;
            ensure!(
                from.to_bits() == gate.initial.to_bits(),
                "changed QC parent before activation"
            );
            check(
                Step::SharedParent {
                    index: gate.index,
                    bits: gate.required.to_bits(),
                },
                &grid,
                &changed,
            )?;
            grid = changed;
            Some(gate)
        } else {
            None
        };
        grid = cycle(trial.id, p.index, p.target, &grid, &mut check)
            .with_context(|| format!("scene trial {} {}", trial.id, p.key))?;
        if let Some(gate) = gate {
            let (from, restored) = compare::scalar(&grid, trial.id, gate.index, gate.initial)?;
            ensure!(
                from.to_bits() == gate.required.to_bits(),
                "changed QC parent before reversal"
            );
            check(
                Step::SharedParent {
                    index: gate.index,
                    bits: gate.initial.to_bits(),
                },
                &grid,
                &restored,
            )?;
            grid = restored;
        }
    }
    Ok(grid)
}

pub(super) fn exercise(
    plan: &VerificationPlan,
    mut execute: impl FnMut(Step, u8, &[u8], bool) -> Result<Vec<u8>>,
) -> Result<Value> {
    let start = plan.source.position();
    let mut at = start;
    let mut grid = plan.source.working_grid().to_vec();
    let mut alternate = None;
    let mut verified = Vec::new();
    let kind = plan.review()["kind"]
        .as_str()
        .context("missing QC scene trial kind")?;
    for (number, trial) in plan.trials.iter().enumerate() {
        let inserted = execute(Step::Insert { model: trial.id }, at, &grid, false)?;
        compare::inserted(&grid, &inserted, trial)?;
        if kind == "cabinet-phi" {
            let reviewed = &plan.review()["trials"][number];
            ensure!(
                reviewed["model"] == trial.id
                    && reviewed["cell_and_mask_sha256"]
                        == json!(compare::cabinet_start(&inserted)?),
                "QC polarity trial cabinet or bypass mask differs from both prior insertions"
            );
        }
        let assigned = changes(trial, inserted, kind, |task, old, expected| {
            ensure!(
                execute(task, at, old, true)? == expected,
                "QC scene trial changed an unexpected value or scope"
            );
            Ok(())
        })?;
        let position = if at == start { plan.spare } else { start };
        grid = execute(Step::Select { position }, at, &assigned, true)?;
        strict::blank(plan, position, &grid)?;
        at = position;
        if at == start {
            ensure!(
                grid == plan.source.working_grid(),
                "scene batch clean start changed"
            );
        } else if trial.bypass_test
            || matches!(
                kind,
                "sync"
                    | "sync-group"
                    | "parent-switch"
                    | "alternate-parent"
                    | "fixed-parents"
                    | "cabinet-phi"
                    | "hidden-room"
                    | "hidden-effects"
            )
        {
            ensure!(
                *alternate.get_or_insert_with(|| grid.clone()) == grid,
                "QC scene trial alternate blank changed"
            );
        }
        verified.push(if trial.bypass_test {
            json!({"model":trial.id,"keys":["bypass"],"assignment_index":trial.measured_bypass_index()?})
        } else if kind == "sync" {
            json!({"model":trial.id,"keys":["SYNC"],"shared_dependencies_preserved":2})
        } else if matches!(kind,"sync-group"|"parent-switch"|"alternate-parent") {
            json!({"model":trial.id,"keys":[trial.probes[0].key],"shared_dependencies_preserved":trial.probes.len()-1})
        } else {
            json!({"model":trial.id,"keys":trial.probes.iter().map(|p|&p.key).collect::<Vec<_>>()})
        });
    }
    if at != start {
        grid = execute(Step::Select { position: start }, at, &grid, false)?;
    }
    ensure!(
        grid == plan.source.working_grid(),
        "scene batch did not restore the clean start"
    );
    Ok(
        json!({"format":"rigzen.qc.scene-control.result","version":plan.review()["version"],"plan_id":plan.approval,
        "verified":verified,"controls":plan.review()["controls"],"changed_scene":"A",
        "other_scenes_preserved":7,"value_restored":true,"clean_blank":true,"returned_to_start":true,
        "directory_unchanged":true,"saved_preset_writes":0,"audio_playback":false}),
    )
}

pub(super) fn replay(
    catalog: &mut Catalog,
    source: VacantGrid,
    preview: &Value,
    journal: &[u8],
    read: impl FnMut(usize) -> Result<Vec<u8>>,
) -> Result<()> {
    let ids = serde_json::from_value::<Vec<u32>>(preview["model_ids"].clone())?;
    let spare = serde_json::from_value(preview["alternate"].clone())?;
    let isolation = serde_json::from_value(preview["isolation"].clone())?;
    let kind = preview["kind"]
        .as_str()
        .context("missing scene batch scope")?;
    // V2 never assigned the symbolic gain addresses. Reconstruct its
    // original scope before checking the approval and every receipt.
    let profile = if preview["version"] == 2 { 4 } else { 8 };
    let measured = matches!(
        kind,
        "dependent"
            | "measured"
            | "shared-bypass"
            | "shared"
            | "activated"
            | "sync"
            | "sync-group"
            | "parent-switch"
            | "alternate-parent"
            | "fixed-parents"
            | "cabinet-phi"
            | "hidden-room"
            | "hidden-effects"
    )
    .then_some(&*catalog);
    // Original v13 approvals must replay with their original scope even
    // when the caller supplies newer v11 evidence for the same models.
    let scope = if kind == "shared" && preview["cabinet_scope"] == true {
        "cabinet"
    } else {
        kind
    };
    let plan = VerificationPlan::build_scene_batch(
        source, spare, &ids, scope, isolation, measured, profile,
    )?;
    let digest = catalog.target_sha()?;
    ensure!(
        plan.review()["catalog_sha256"] == digest,
        "QC scene trial declarations differ"
    );
    let mut log = strict::Replay::new(&plan, preview, journal, read)?;
    let result = exercise(&plan, |task, pos, old, dirty| {
        log.step(task, pos, old, dirty)
    })?;
    log.finish(result)?;
    for trial in &plan.trials {
        if matches!(kind, "parent-switch" | "alternate-parent") {
            catalog.record_parent_scene(&digest, plan.source.device(), trial)?;
            continue;
        }
        if kind == "sync-group" {
            catalog.record_sync_group(&digest, plan.source.device(), trial)?;
            continue;
        }
        if kind == "sync" {
            catalog.record_sync_scene(&digest, plan.source.device(), trial)?;
            continue;
        }
        if trial.bypass_test {
            catalog.record_scene_bypass(&digest, plan.source.device(), trial)?;
        }
        for p in &trial.probes {
            catalog.record_scene_trial(&digest, plan.source.device(), trial.id, p.index)?;
        }
        if matches!(kind, "hidden-room" | "hidden-effects") {
            catalog.record_hidden_scenes(trial)?;
        }
    }
    Ok(())
}
