//! A named derivative on a separately supplied placement. Only the
//! routing ports and placement provenance come from the second source.
//! Never use this as a migration, a statement about device defaults or
//! permission to adopt a running working grid.
use super::*;

fn check_models(d: &Definition, placement: bool) -> Result<()> {
    let gaps = d.installation_layout_gaps();
    ensure!(gaps.is_empty(), "unverified QC layout: {gaps:?}");
    let mut unsupported = Vec::new();
    d.visit_layout(|at, m, _| {
        if m.sidechain_sink == Some(true)
            || m.sidechain_source == Some(true)
            || (placement && !start::simple(m))
        {
            unsupported.push(at);
        }
    });
    ensure!(
        unsupported.is_empty(),
        "unsupported QC models at {unsupported:?}"
    );
    Ok(())
}

pub(super) fn check_template(template: &Definition, allow_parallel: bool) -> Result<()> {
    let profile = crate::firmware::COROS;
    let tags = &template.firmware;
    ensure!(
        tags.created == profile && tags.modified == profile && tags.oldest_compatible == profile,
        "expected a QC placement for the supported firmware"
    );
    let s = &template.stomps;
    ensure!(
        template.midi.is_empty()
            && s.assignments.is_empty()
            && s.labels.is_empty()
            && s.single_labels.is_empty()
            && s.momentary.is_empty()
            && template.default_scene == 'A',
        "placement must have no MIDI or stomps and use default Scene A"
    );

    check_models(template, true)?;
    let path = paths::audit(template);
    ensure!(
        path["status"] == "traced"
            && (path["profile"] == "single_row"
                || path["profile"] == "linked_serial"
                || (allow_parallel && path["profile"] == "linked_parallel")),
        "unsupported QC placement route"
    );
    let mut count = 0;
    for (i, b) in template.rows.iter().enumerate() {
        ensure!(
            b.mix_bypass.iter().chain(&b.split_bypass).all(|v| !v),
            "bypassed split or mix on row {}",
            i + 1
        );
        for (j, cell) in b.cells.iter().enumerate() {
            if let Some(c) = cell {
                count += 1;
                ensure!(
                    matches!(c.bypass, States::Shared(_))
                        && c.model.expression_bypass_info.is_empty()
                        && c.model.bypass_expression.len() <= 1
                        && c.model
                            .bypass_expression
                            .iter()
                            .all(super::super::states::unassigned),
                    "unsupported placement binding at R{}C{}",
                    i + 1,
                    j + 1
                );
            }
        }
    }
    ensure!(count > 0, "empty QC placement");
    Ok(())
}

fn check_placement(source: &Definition, template: &Definition) -> Result<()> {
    check_template(template, false)?;
    check_models(source, false)?;
    ensure!(
        !crate::firmware::check_qc_tags(&json!(source.firmware))?
            && source.firmware.oldest_compatible == crate::firmware::COROS,
        "use a current QC definition for the supported firmware"
    );
    ensure!(
        source.midi.is_empty() || sole_pc(source).is_some(),
        "unsupported QC MIDI settings"
    );
    ensure!(
        source.side_chain_follow_exists == template.side_chain_follow_exists
            && source.migration_flag == template.migration_flag,
        "unmatched QC global flags"
    );

    for (i, (a, b)) in source.rows.iter().zip(&template.rows).enumerate() {
        ensure!(
            a.split_points == b.split_points
                && a.split_bypass == b.split_bypass
                && a.mix_bypass == b.mix_bypass,
            "split or mix differs on row {}",
            i + 1
        );
    }
    Ok(())
}

pub(crate) fn adapt(
    source: &Definition,
    template: &Definition,
    name: &str,
    keep_notify: &[String],
) -> Result<(Definition, Value)> {
    check_placement(source, template)?;
    ensure!(
        !name.trim().is_empty()
            && name.trim() != source.name.trim()
            && name.trim() != template.name.trim()
            && name.len() <= 32
            && !name.chars().any(char::is_control),
        "choose a new QC name distinct from the source and the placement"
    );
    let mut target = source.clone();
    target.name = name.into();
    for (r, t) in target.rows.iter_mut().zip(&template.rows) {
        r.input_port = t.input_port;
        r.output_port = t.output_port;
    }
    target.firmware.clone_from(&template.firmware);
    target.layout_codes = template.layout_codes;
    target.recompile_codes = template.recompile_codes;
    // Compare every cell, lane role and split point. Never borrow a model,
    // a control, a scene or an assignment from the template.
    let layout = checkpoint::placements(&target, template);
    ensure!(
        layout.is_empty(),
        "QC placement mismatch: {}",
        Value::Array(layout)
    );
    let mut notify = BTreeMap::new();
    for at in keep_notify {
        let (r, c) = super::super::grid_address(at)?;
        let model = &mut target.rows[r].cells[c]
            .as_mut()
            .context("empty notify target")?
            .model;
        let other = &template.rows[r].cells[c]
            .as_ref()
            .context("empty placement target")?
            .model;
        ensure!(
            model.id == other.id
                && model.notify.is_some()
                && other.notify.is_some()
                && model.notify != other.notify,
            "expected different explicit notify flags at {at}"
        );
        notify.insert(
            at,
            json!({"model":model.id,"original":model.notify,"placement":other.notify}),
        );
        model.notify = other.notify;
    }
    let path = paths::audit(&target);
    ensure!(
        path["status"] == "traced",
        "unsupported resulting signal path"
    );
    let old_path = paths::audit(source);
    let issues = compute::target_issues(&target, &path);
    let models = compare_defaults(&target, template)?;
    let rehearsal = if issues.is_empty() {
        match rehearse(&target, template) {
            Ok(actions) => {
                json!({"status":"matched_except_name_and_midi","request_count":actions.len(),"changes":actions})
            }
            Err(e) => json!({"status":"blocked","reason":e.to_string()}),
        }
    } else {
        json!({"status":"blocked","issues":issues})
    };
    let metadata = |d: &Definition| {
        json!({"firmware":d.firmware,"layout_codes":d.layout_codes,
        "recompile_codes":d.recompile_codes})
    };
    let review = json!({"template_profile":path["profile"],"original_ports":old_path["ports_by_row"],
        "ports":path["ports_by_row"],"kept_placement_notify":notify,"original_route_status":old_path["status"],
        "original_placement":metadata(source),"new_placement":metadata(&target),
        "working_build_blockers":issues,"stomp_blockers":stomp::blockers(&target),
        "settings_rehearsal":rehearsal,"models":models,"simulated":true,
        "template_defaults_verified":false,"source_reconstruction_verified":false,
        "audio_verified":false});
    Ok((target, review))
}

pub(super) fn rehearse(target: &Definition, template: &Definition) -> Result<Vec<action::Action>> {
    let steps = compute::settings(target, template, true)?;
    let mut scene = 'A';
    for step in &steps {
        step.request(u64::MAX, scene)?;
        scene = step.scene_after(scene);
    }
    ensure!(scene == 'A', "QC settings would not return to Scene A");
    Ok(steps)
}

pub(super) fn compare_cell(
    target: &super::super::Cell,
    cell: &super::super::Cell,
    view: &Value,
) -> Result<Value> {
    let expected = target.model.encode()?;
    let found = cell.model.encode()?;
    ensure!(
        expected.hash == found.hash && expected.params.len() == found.params.len(),
        "study model or control count changed"
    );
    let mut defaults = Vec::new();
    let mut required = Vec::new();
    let mut writable = Vec::new();
    let mut blocked = Vec::new();
    for (i, (a, b)) in expected.params.iter().zip(&found.params).enumerate() {
        let control = &view["controls"][i];
        let expression = a.expression != b.expression
            || a.expression_min != b.expression_min
            || a.expression_max != b.expression_max;
        if a.encode_to_vec() == b.encode_to_vec() {
            defaults.push(i);
            if control["build"] == "match_default" {
                required.push(i);
            }
        } else if expression || control["build"] == "match_default" || control["build"].is_null() {
            blocked.push(
                json!({"index":i,"key":control["key"],"expression_changed":expression,
                        "reason":control["reason"]}),
            );
        } else {
            writable.push(i);
        }
    }
    let bypass_meta = expected.bypass_expression == found.bypass_expression
        && expected.expression_bypass_info == found.expression_bypass_info;

    let fields_match = expected.notify_flag == found.notify_flag
        && expected.sidechain_source_flag == found.sidechain_source_flag
        && expected.sidechain_sink_flag == found.sidechain_sink_flag;
    Ok(json!({"model":expected.hash,"matching_parameters":defaults,
                "matched_required_defaults":required,
                "parameters_with_encoder":writable,"protected_mismatches":blocked,
                "bypass_metadata_match":bypass_meta,"model_flags_match":fields_match,
                "bypass_matches":json!(target.bypass)==json!(cell.bypass),
                "bypass_encoder":view["bypass"]["build"],"source_bypass":target.bypass,
                "observed_bypass":cell.bypass}))
}

pub(super) fn compare_defaults(source: &Definition, observed: &Definition) -> Result<Value> {
    let details = capabilities(source, false, false)?;
    let mut models = BTreeMap::new();
    for (r, (row, actual)) in source.rows.iter().zip(&observed.rows).enumerate() {
        for (c, (requested, placed)) in row.cells.iter().zip(&actual.cells).enumerate() {
            let Some(target) = requested else {
                ensure!(placed.is_none(), "unexpected model on study grid");
                continue;
            };
            let at = format!("R{}C{}", r + 1, c + 1);
            let cell = placed.as_ref().context("missing inserted model")?;
            let change = compare_cell(target, cell, &details["models"][&at])?;
            models.insert(at, change);
        }
    }
    Ok(json!(models))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::qc::source::example_preset;
    use crate::source::{Load, Manual, Source};

    fn pair() -> Result<(Definition, Definition)> {
        let mut d = example_preset()?;
        d.rows[3].cells.fill(None);
        d.rows[2].split_points = vec![Split { split: -1, mix: -1 }];
        d.stomps.labels.clear();
        d.side_chain_follow_exists = true;
        let mut layout = d.clone();
        layout.name = "Placement".into();
        layout.midi.on_load.clear();
        layout.stomps.assignments.clear();
        layout.stomps.momentary.clear();
        layout.scenes.get_mut(&'G').unwrap().label = "Unused".into();
        for row in &mut layout.rows {
            for cell in row.cells.iter_mut().flatten() {
                cell.bypass = States::Shared(false);
                for p in &mut cell.model.parameters {
                    if let States::Scenes(v) = &p.values {
                        p.values = States::Shared(v[&'A'].clone());
                    }
                }
            }
        }
        d.name = "Older layout".into();
        d.rows[0].output_port = 19;
        d.rows[2].input_port = 1;
        d.firmware.created = "3.2.0".into();
        d.layout_codes = [7, 11];
        d.recompile_codes = [5, 9];
        Ok((d, layout))
    }

    #[test]
    fn defaults_compare_cells_across_positions_and_reject_conflicting_examples() -> Result<()> {
        let (mut target, layout) = pair()?;
        let mut moved = layout.clone();
        moved.name = "Another placement".into();
        moved.rows[0].cells.swap(1, 6);
        moved.rows[2].cells[7] = None;
        let mut bank = Defaults::default();
        bank.insert(&moved, "first")?;
        let one = bank.report([("lead", &target)])?;
        let q = &one["presets"]["lead"];
        assert_eq!(q["total_cells"], 3);
        assert_eq!(q["compared_cells"], 2);
        assert_eq!(q["cells"]["R1C2"]["status"], "compared");
        assert_eq!(q["cells"]["R3C8"]["status"], "missing");
        assert_eq!(one["models"]["46"][0]["origins"][0]["address"], "R1C7");
        assert_eq!(one["missing_models"], json!([16005]));
        assert!(bank.insert(&moved, "first").is_err());
        assert!(bank.insert(&target, "invalid").is_err());
        bank.insert(&layout, "second")?;
        let complete = bank.report([("lead", &target)])?;
        assert_eq!(complete["models_with_consistent_examples"], 3);
        assert_eq!(
            complete["models"]["46"][0]["origins"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        target.rows[2].cells[2].as_mut().unwrap().bypass =
            States::Scenes(SCENES.into_iter().map(|s| (s, s == 'E')).collect());
        moved.rows[0].cells[6].as_mut().unwrap().bypass = States::Shared(true);
        bank.insert(&moved, "third")?;
        let conflict = bank.report([("lead", &target), ("other", &layout)])?;
        assert_eq!(conflict["conflicting_models"], json!([46]));
        assert_eq!(conflict["models_with_consistent_examples"], 2);
        for key in ["lead", "other"] {
            let mismatch = &conflict["presets"][key]["cells"]["R1C2"];
            assert_eq!(mismatch["status"], "conflicting_examples");
            assert!(mismatch.get("parameters_with_encoder").is_none());
        }
        assert_eq!(
            conflict["presets"]["lead"]["cells"]["R3C3"]["bypass_writer_missing"],
            true
        );
        assert_eq!(
            conflict["presets"]["lead"]["blocked_cells"],
            json!(["R3C3"])
        );
        assert_eq!(conflict["presets"]["other"]["blocked_cells"], json!([]));
        assert_eq!(conflict["device_write_allowed"], false);
        assert_eq!(conflict["examples_authenticated"], false);
        Ok(())
    }

    #[test]
    fn adapt_uses_only_ports_and_placement_provenance_and_preserves_both_programs() -> Result<()> {
        let (base, layout) = pair()?;
        let data = |second| crate::h90::source::example_room(second, None).encode();
        let first = data(false)?;
        let other = data(true)?;
        let src = Source::draft(
            Some(&base.encode()?),
            Some(&first),
            Some(&other),
            Some(Load {
                slot: 1,
                channel: 6,
                first_pc: 0,
            }),
            Some(Manual {
                slot: 9,
                scene: 'G',
            }),
        )?;
        let current = src.build()?;
        let blank = Source::draft(Some(&layout.encode()?), None, None, None, None)?;
        let review = src
            .session(false)?
            .adapt_qc(blank.yaml()?.as_bytes(), "Serial sound")?;
        let built = Source::from_yaml(review.yaml.as_bytes())?.build()?;
        let mut expected = preset::Preset::decode(base.encode()?.as_slice())?;
        let selected = preset::Preset::decode(layout.encode()?.as_slice())?;
        expected.chains[0].out_portid = 16;
        expected.chains[2].in_portid = 7;
        expected.name = "Serial sound".into();
        expected.created_version = selected.created_version;
        expected.layout_code_1 = selected.layout_code_1;
        expected.layout_code_2 = selected.layout_code_2;
        expected.recompile_code_1 = selected.recompile_code_1;
        expected.recompile_code_2 = selected.recompile_code_2;
        assert_eq!(built.files["qc-offline.pb"], expected.encode_to_vec());
        for file in ["h90-offline.pgm90", "manual-h90-offline.pgm90"] {
            assert_eq!(current.files[file], built.files[file]);
        }
        assert_eq!(built.report["pairings"], current.report["pairings"]);
        let placement = &review.report["placement"];
        assert_eq!(placement["template_profile"], "linked_serial");
        assert_eq!(placement["original_route_status"], "unresolved");
        assert_eq!(
            placement["settings_rehearsal"]["status"],
            "matched_except_name_and_midi"
        );
        assert_eq!(review.report["device_write_allowed"], false);
        assert_eq!(placement["template_defaults_verified"], false);
        Ok(())
    }

    #[test]
    fn rehearsal_counts_only_required_model_writes_and_preserves_unknowns() -> Result<()> {
        let (original, layout) = pair()?;
        let (target, _) = adapt(&original, &layout, "New trial", &[])?;
        let mut bank = Defaults::with_placements();
        bank.insert(&layout, "observed")?;
        let mut unverified = original.clone();
        unverified.rows[0].cells[1].as_mut().unwrap().model.notify = Some(true);
        unverified.stomps.momentary.clear();
        let data = bank.report([
            ("changed", &target),
            ("same", &layout),
            ("blocked", &unverified),
        ])?;
        let p = &data["presets"];
        let changed = &p["changed"]["settings_rehearsal"];
        let h = &changed["windows_readbacks"];
        assert_eq!(h["grid_insertions"], 3);
        assert_eq!(h["missing_insertions"], json!([]));
        assert_eq!(h["non_model_requests"], json!({"select_scene":8,"label":1}));
        assert_eq!(h["physical_verification"], false);
        // The amplifier has an assignment readback but no scene-value
        // history at this address. The four changed scenes need evidence.
        let gaps = h["missing_setting_readbacks"].as_array().unwrap();
        assert_eq!(gaps.len(), 4);
        let letters = gaps
            .iter()
            .map(|g| {
                let step = g["step"].as_u64().unwrap() as usize;
                let op = &changed["changes"][step - 1]["change"];
                assert_eq!(g["model"], 1181);
                assert_eq!(g["index"], 1);
                assert_eq!(g["operation"], "scene");
                assert_eq!(g["address"], "R3C3");
                assert_eq!(op["op"], "value");
                assert_eq!(op["index"], 1);
                op["scene"].as_str().unwrap()
            })
            .collect::<Vec<_>>();
        assert_eq!(letters, ["C", "D", "G", "H"]);
        let total = changed["request_count"].as_u64().unwrap();
        assert_eq!(h["model_setting_requests"], total - 9);
        assert_eq!(h["with_prior_readback"], total - 9 - 4);
        let same = &p["same"];
        assert_eq!(
            same["settings_rehearsal"]["windows_readbacks"]["model_setting_requests"],
            0
        );
        assert_eq!(
            same["cells"]["R1C2"]["matched_required_defaults"],
            json!([3, 4])
        );
        let blocked = &p["blocked"]["settings_rehearsal"];
        assert_eq!(blocked["status"], "blocked");
        assert!(blocked.get("windows_readbacks").is_none());
        assert_eq!(blocked["matching_placements"], json!([]));
        let diff = &blocked["placement_differences"]["observed"];
        assert_eq!(diff["routing"].as_array().unwrap().len(), 2);
        assert_eq!(diff["metadata"]["recompile_codes"]["source"], json!([5, 9]));
        assert_eq!(diff["metadata"]["firmware"]["source"]["created"], "3.2.0");
        assert_eq!(
            diff["model_flags"]["R1C2"]["fields"]["notify"],
            json!({"source":true,"example":false})
        );
        assert_eq!(
            p["blocked"]["stomp_blockers"],
            json!(["switch[2].missing_mode"])
        );
        Ok(())
    }

    #[test]
    fn settings_rehearsal_requires_a_whole_consistent_placement() -> Result<()> {
        let (original, layout) = pair()?;
        let (target, check) = adapt(&original, &layout, "Fresh", &[])?;
        let mut moved = layout.clone();
        moved.rows[0].cells.swap(1, 6);
        let inspect = |bank: &Defaults, d: &Definition| -> Result<Value> {
            let view = bank.report([("lead", d)])?;
            Ok(view["presets"]["lead"]["settings_rehearsal"].clone())
        };
        let mut ordinary = Defaults::default();
        ordinary.insert(&layout, "original")?;
        assert!(inspect(&ordinary, &target)?.is_null());

        let mut samples = Defaults::with_placements();
        samples.insert(&moved, "outside")?;
        let report = samples.report([("lead", &target)])?;
        assert!(report["missing_models"].as_array().unwrap().is_empty());
        assert_eq!(report["presets"]["lead"]["blocked_cells"], json!([]));
        assert_eq!(
            inspect(&samples, &target)?["reason"],
            "no_matching_placement"
        );
        samples.insert(&layout, "first")?;
        let mut renamed = layout.clone();
        renamed.name = "New label".into();
        samples.insert(&renamed, "second")?;
        let ok = inspect(&samples, &target)?;
        assert_eq!(ok["matching_placements"], json!(["first", "second"]));
        assert_eq!(ok["status"], "matched_except_name_and_midi");
        assert_eq!(ok["changes"], check["settings_rehearsal"]["changes"]);
        assert_eq!(ok["includes_midi"], false);
        let mut wrong = target.clone();
        wrong.layout_codes[0] ^= 1;
        assert_eq!(inspect(&samples, &wrong)?["reason"], "settings_mismatch");
        let mut other = layout.clone();
        other.scenes.get_mut(&'C').unwrap().label = "Different".into();
        samples.insert(&other, "third")?;
        let blocked = inspect(&samples, &target)?;
        assert_eq!(blocked["reason"], "conflicting_placements");
        assert!(blocked.get("changes").is_none());
        moved.rows[0].cells[6].as_mut().unwrap().bypass = States::Shared(true);
        samples.insert(&moved, "conflict")?;
        assert_eq!(inspect(&samples, &target)?["reason"], "conflicting_models");

        let mut missing = Defaults::with_placements();
        moved.rows[2].cells[7] = None;
        missing.insert(&moved, "partial")?;
        assert_eq!(inspect(&missing, &target)?["reason"], "missing_models");
        assert_eq!(
            inspect(&missing, &original)?["reason"],
            "unsupported_source"
        );
        Ok(())
    }

    #[test]
    fn stored_port_derivative_needs_only_the_source_and_matching_insertion_defaults() -> Result<()>
    {
        let (mut original, mut layout) = pair()?;
        original.midi.on_load.clear();
        original.rows[0].output_port = 16;
        original.rows[1].output_port = 19;
        original.rows[3].output_port = 19;
        layout.recompile_codes = [0, 0];
        layout.rows[0].cells[1].as_mut().unwrap().model.notify = Some(true);
        let yaml =
            |d: &Definition| Source::draft(Some(&d.encode()?), None, None, None, None)?.yaml();
        let placement = yaml(&layout)?;
        let prepare = |source: &Definition, flags: &[String]| {
            Source::from_yaml(yaml(source)?.as_bytes())?
                .session(false)?
                .adapt_qc_stored_ports(placement.as_bytes(), "Trial", flags)
        };
        assert!(prepare(&original, &[]).is_err());
        let accept = ["R1C2".into()];
        let planned = prepare(&original, &accept)?;
        let result = Source::from_yaml(planned.yaml.as_bytes())?.build()?;
        let mut expected = original.clone();
        expected.name = "Trial".into();
        expected.layout_codes = layout.layout_codes;
        expected.recompile_codes = layout.recompile_codes;
        expected.firmware = layout.firmware.clone();
        expected.rows[0].cells[1].as_mut().unwrap().model.notify = Some(true);
        assert_eq!(result.files["qc-offline.pb"], expected.encode()?);
        let info = &planned.report["placement"];
        let trial = &info["stored_port_trial"];
        assert_eq!(info["ports"], info["original_ports"]);
        assert_eq!(
            trial["via_ports"],
            json!([[1, 16], [0, 0], [7, 19], [0, 0]])
        );
        assert_eq!(trial["final_ports"], info["ports"]);
        assert_eq!(trial["route_status"], "unresolved");
        assert_eq!(trial["request_count"], 3);
        assert_eq!(
            trial["changes"][2],
            json!({"operation":"ports","row":2,"input":1,"output":19})
        );
        assert_eq!(trial["save_supported"], false);
        let mut bank = Defaults::with_placements();
        bank.insert(&layout, "template")?;
        let confirmed = bank.report([("trial", &expected)])?;
        let rehearsal = &confirmed["presets"]["trial"]["settings_rehearsal"];
        assert_eq!(rehearsal["status"], "matched_except_name_and_midi");
        assert_eq!(rehearsal["stored_port_trial"], *trial);
        assert_eq!(rehearsal["changes"], info["settings_rehearsal"]["changes"]);
        let blocked = bank.report([("source", &original)])?;
        assert_eq!(
            blocked["presets"]["source"]["settings_rehearsal"]["reason"],
            "unsupported_source"
        );
        assert_eq!(
            planned.report["checkpoint"]["scope"],
            "serial_stage_before_final_ports"
        );
        for issue in 0..3 {
            let mut changed = original.clone();
            match issue {
                0 => changed.rows[1].output_port = 0,
                1 => changed.stomps.momentary.clear(),
                _ => changed.midi = pair()?.0.midi,
            }
            assert!(prepare(&changed, &accept).is_err());
        }
        Ok(())
    }

    #[test]
    fn adapt_notify_is_opt_in_at_an_exact_occupied_cell_and_never_sends_a_flag() -> Result<()> {
        let (base, mut layout) = pair()?;
        layout.rows[0].cells[1].as_mut().unwrap().model.notify = Some(true);
        let (preserved, blocked) = adapt(&base, &layout, "Default", &[])?;
        assert_eq!(
            preserved.rows[0].cells[1].as_ref().unwrap().model.notify,
            Some(false)
        );
        assert_eq!(blocked["settings_rehearsal"]["status"], "blocked");
        for at in [
            vec!["R1C1".into()],
            vec!["R3C3".into()],
            vec!["R1C2".into(), "R1C2".into()],
        ] {
            assert!(adapt(&base, &layout, "Bad", &at).is_err());
        }
        let (mut changed, ready) = adapt(&base, &layout, "Explicit", &["R1C2".into()])?;
        assert_eq!(
            ready["settings_rehearsal"]["status"],
            "matched_except_name_and_midi"
        );
        assert_eq!(
            ready["kept_placement_notify"]["R1C2"],
            json!({"model":46,"original":false,"placement":true})
        );
        let (expected, _) = adapt(&base, &layout, "Explicit", &[])?;
        changed.rows[0].cells[1].as_mut().unwrap().model.notify = Some(false);
        assert_eq!(changed.encode()?, expected.encode()?);
        Ok(())
    }

    #[test]
    fn adapt_blocks_a_mismatched_placement_and_reports_missing_writers_without_substitution()
    -> Result<()> {
        let (mut d, layout) = pair()?;
        for name in ["", d.name.as_str(), layout.name.as_str()] {
            assert!(adapt(&d, &layout, name, &[]).is_err());
        }
        for which in [
            "cell",
            "port",
            "split",
            "sidechain",
            "firmware",
            "stomp",
            "midi",
            "scene",
            "follow",
            "extra",
            "expression",
        ] {
            let mut t = layout.clone();
            match which {
                "cell" => t.rows[2].cells.swap(2, 3),
                "port" => t.rows[0].output_port = 19,
                "split" => t.rows[2].split_points[0].split = 0,
                "sidechain" => t.rows[2].input.sidechain_source = Some(true),
                "firmware" => t.firmware.created = "4.0.0".into(),
                "stomp" => t.stomps = d.stomps.clone(),
                "midi" => t.midi = d.midi.clone(),
                "scene" => t.default_scene = 'B',
                "follow" => t.side_chain_follow_exists = false,
                "extra" => t.rows[2].cells[6] = d.rows[2].cells[7].clone(),
                "expression" => {
                    t.rows[0].cells[1].as_mut().unwrap().model.parameters[0].expression =
                        Some(plain_expression())
                }
                _ => unreachable!(),
            }
            assert!(adapt(&d, &t, "Test", &[]).is_err(), "{which}");
        }
        d.rows[2].cells[2].as_mut().unwrap().bypass =
            States::Scenes(SCENES.into_iter().map(|c| (c, c == 'G')).collect());
        d.stomps.momentary.clear();
        let (derived, info) = adapt(&d, &layout, "Separate", &[])?;
        let issues = &info["working_build_blockers"];
        assert!(
            issues
                .as_array()
                .unwrap()
                .contains(&json!("R3C3.unverified_scene_bypass"))
        );
        assert_eq!(info["settings_rehearsal"]["status"], "blocked");
        assert_eq!(json!(derived.rows[2].cells[2]), json!(d.rows[2].cells[2]));
        assert!(derived.stomps.momentary.is_empty());
        Ok(())
    }
}
