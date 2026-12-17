//! Source-side checks only. A selector or a protected value can survive
//! when the exact observed factory default agrees. Never simulate that
//! agreement by substituting the requested value into the starting grid.
use super::*;
use crate::capture::Qc;

pub(crate) fn sole_pc(d: &Definition) -> Option<MidiMessage> {
    let table = &d.midi;
    if table.on_load.len() != 1 || !table.general.is_empty() || !table.general_v2.is_empty() {
        return None;
    }
    let pc = *table.on_load.get(&0)?;
    on_load::check(pc).ok()?;
    Some(pc)
}

/// Compare a detached trial with a possible donor. Ignore only its title
/// and the remapped value of an otherwise identical bank-free program
/// change. Never reuse this relaxed comparison for verification after save.
fn same_settings(d: &Definition, observed: &Definition) -> Result<Value> {
    let mut candidate = observed.clone();
    let title_changed = d.name != observed.name;
    candidate.name.clone_from(&d.name);
    let mut remapped = false;
    if let (Some(goal), Some(actual)) = (sole_pc(d), sole_pc(observed))
        && goal.channel == actual.channel
        && goal.param3 != actual.param3
    {
        remapped = true;
        candidate.midi.on_load.insert(0, goal);
    }
    let equal = d.encode()? == candidate.encode()?;
    Ok(json!({
        "settings_match":equal,"title_changed":title_changed,"program_remapped":remapped,
        "exact_definition":equal && !title_changed && !remapped,
        "scope":"one_working_grid","independent_saved_bytes":false
    }))
}

/// These constraints belong to a paired installation. A source that
/// intentionally sends nothing can finish without the pedal or a detour.
pub(super) fn pairing_issues(d: &Definition, paired: bool) -> Vec<String> {
    let mut issues = Vec::new();
    if !paired {
        issues.push("qc_install_needs_declared_h90_load_role".into());
    }
    if sole_pc(d).is_none() {
        issues.push("qc_install_needs_one_bank_free_pc_at_index_zero".into());
    }
    issues
}

pub(crate) fn readiness(
    d: &Definition,
    capture: Option<&Qc>,
    paired: bool,
    blank: Option<&Definition>,
) -> Result<Value> {
    let path = paths::audit(d);
    let mut blockers = compute::target_issues(d, &path);
    let standalone = !paired && d.midi.is_empty();
    if !standalone {
        blockers.extend(pairing_issues(d, paired));
    }
    let mut protected = Vec::new();
    let mut expressions = Vec::new();
    let mut writable = 0usize;
    let mut scene_bypass = Vec::new();
    let mut bypass_expressions = Vec::new();
    // Exercise exactly the sparse encoder the builder uses, including
    // selector and range exclusions. Count values per scene independently.
    for op in Compiler::compile(d)? {
        match &op {
            Operation::Value {
                at,
                model,
                index,
                scene,
                ..
            } => {
                if sparse::one(u64::MAX, &op).is_ok() {
                    writable += 1;
                } else {
                    let (name, unit) = super::super::control_info(*model, *index);
                    protected.push(json!({"at":at,"model":model,"index":index,"name":name,
                        "unit":unit,"scene":scene}));
                }
            }
            Operation::Parameter {
                at,
                index,
                expression,
                ..
            } if expression != &plain_expression() => {
                expressions.push(json!({"at":at,"index":index}))
            }
            Operation::Insert {
                at,
                bypass_expression,
                expression_bypass_info,
                ..
            } if bypass_expression
                .iter()
                .any(|e| !matches!(e.expression, None | Some(0)))
                || !expression_bypass_info.is_empty() =>
            {
                bypass_expressions.push(json!(at))
            }
            Operation::AssignBypass {
                at,
                scene_assigned: true,
                ..
            } => scene_bypass.push(json!(at)),
            _ => {}
        }
    }
    let mut blank_check = Value::Null;
    if let Some(start) = blank {
        let current = json!(start);
        let goal = json!(d);
        let differences = [
            "volume",
            "pan",
            "tempo",
            "scene_tempo",
            "tempo_program",
            "firmware",
            "recompile_codes",
            "side_chain_follow_exists",
            "migration_flag",
        ]
        .into_iter()
        .filter(|k| current[*k] != goal[*k])
        .collect::<Vec<_>>();
        let attempt = compute::topology(d, start).and_then(|(routes, models)| {
            // An intermediate grid does not yet have the referenced cells.
            // Stop here instead of attaching a valid group to absent models.
            if !stomp::supported(d) {
                return Ok(json!({"routing_requests":routes.len(),"insertions":models.len()}));
            }
            let edits = compute::settings(d, start, routes.is_empty() && models.is_empty())?;
            Ok(
                json!({"routing_requests":routes.len(),"insertions":models.len(),
                "settings_on_existing_layout":edits.len()}),
            )
        });
        blank_check = match attempt {
            Ok(counts) if !stomp::supported(d) => json!({
                "initial_phase_supported":false,"reason":"stomp_creation_unsupported",
                "topology_only":counts,"protected_differences":differences,
                "inserted_defaults_checked":false}),
            Ok(counts) => json!({"initial_phase_supported":true,"request_counts":counts,
                "protected_differences":differences,"inserted_defaults_checked":false}),
            Err(e) => {
                blockers.push("initial_grid_incompatible".into());
                json!({"initial_phase_supported":false,"reason":e.to_string(),
                    "protected_differences":differences,"inserted_defaults_checked":false})
            }
        };
    }
    let layout = capture.and_then(|c| c.catalog_requirements(d));
    if let Some(data) = &layout {
        if data["listed_layouts_match"] != true {
            blockers.push("target_model_layout_mismatch".into());
        }
        if data.get("required_selector_changes").is_some() {
            blockers.push("selector_requires_nondefault_value".into());
        }
        if data["mic_selector_positions"] != data["mic_selectors_matching_catalog_default"] {
            blockers.push("mic_selector_requires_nondefault_value".into());
        }
    } else if capture.is_some() {
        blockers.push("target_catalog_unavailable".into());
    }
    let working = if let Some(c) = capture {
        let bytes = c.working_grid()?;
        match Definition::read(bytes) {
            Ok(observed) => same_settings(d, &observed)?,
            Err(_) => json!({"settings_match":null,"status":"unresolved_working_layout"}),
        }
    } else {
        Value::Null
    };
    let mut result = json!({
        "name":d.name,"blockers":blockers,"dependencies":d.dependencies()?,
        "routing":path,"row_inventory":paths::row_inventory(d),"default_scene":d.default_scene,"scene_bypass":scene_bypass,
        "stomp_assignments":d.stomps.assignments.len(),"target_catalog":layout,
        "sparse_value_requests_encodable":writable,
        "must_match_observed_defaults":{
            "parameter_values":protected,"parameter_expressions":expressions,
            "bypass_expression_metadata":bypass_expressions,
            "global_fields":["tempo","scene_tempo","volume","pan","firmware","recompile_codes","migration_flag","side_chain_follow_exists"]
        },
        "blank_comparison":blank_check,"working_comparison":working,"other_saved_positions_inspected":0,
        "stored_preset_absence_proven":false,"factory_defaults_verified":false
    });
    // Paired v1 reviews are part of the immutable combined session digest.
    if standalone {
        result["qc_only"] = json!({"active_midi_messages":0,"finish_without_h90":true,
            "combined_installer_applicable":false,"round_trip_via":false,"recall_verified":false});
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsupported_stomp_labels_are_reported_separately_from_the_starting_grid() -> Result<()> {
        let mut target = Definition::read(&crate::qc::source::tests::install_grid("Stomp"))?;
        let mut blank = Definition::read(&crate::qc::source::tests::neutral_grid()?)?;
        for row in &mut target.rows {
            row.input_port = 0;
            row.output_port = 0;
            row.split_points.clear();
        }
        target.rows[0].input_port = 1;
        target.rows[0].output_port = 19;
        blank.rows[0].input_port = 1;
        blank.rows[0].output_port = 19;
        let review = super::readiness(&target, None, true, Some(&blank))?;
        let b = &review["blank_comparison"];
        assert_eq!(b["initial_phase_supported"], false);
        assert_eq!(b["reason"], "stomp_creation_unsupported");
        assert_eq!(b["topology_only"]["insertions"], 2);
        let blockers = review["blockers"].as_array().unwrap();
        assert!(blockers.contains(&json!("stomp_creation_unsupported")));
        assert!(!blockers.contains(&json!("initial_grid_incompatible")));
        assert!(compute::check_target(&target).is_err());
        target.stomps.labels.clear();
        target.firmware.clone_from(&blank.firmware);
        target.default_scene = blank.default_scene;
        let checked = super::readiness(&target, None, true, Some(&blank))?;
        assert!(
            !checked["blockers"]
                .as_array()
                .unwrap()
                .contains(&json!("stomp_creation_unsupported"))
        );
        assert_eq!(
            checked["blank_comparison"]["initial_phase_supported"], true,
            "{checked}"
        );
        assert_eq!(
            checked["blank_comparison"]["request_counts"]["insertions"],
            2
        );
        Ok(())
    }

    #[test]
    fn matching_ignores_only_title_and_the_load_destination() -> Result<()> {
        let mut source = Definition::read(&crate::qc::source::tests::install_grid("New"))?;
        let pc = source.midi.on_load.remove(&5).unwrap();
        source.midi.on_load.insert(0, pc);
        let mut old = source.clone();
        old.name = "Older".into();
        old.midi.on_load.get_mut(&0).unwrap().param3 = 1;
        let observed = same_settings(&source, &old)?;
        assert_eq!(observed["settings_match"], true);
        assert_eq!(observed["exact_definition"], false);
        let mut other = old.clone();
        other.midi.on_load.get_mut(&0).unwrap().channel = 2;
        assert_eq!(same_settings(&source, &other)?["settings_match"], false);
        let mut other = old.clone();
        other.midi.on_load.clear();
        assert_eq!(same_settings(&source, &other)?["settings_match"], false);
        old.scenes.get_mut(&'G').unwrap().color += 1;
        assert_eq!(same_settings(&source, &old)?["settings_match"], false);
        Ok(())
    }
}
