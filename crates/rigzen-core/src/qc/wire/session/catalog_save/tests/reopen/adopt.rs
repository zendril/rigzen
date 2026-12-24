use super::*;

mod paired;
mod plugins;

// Give the source its own directory, saved title, custom scene labels and
// opaque scene colors. No Rigzen save journal describes these settings.
fn independent() -> Result<(Catalog, CreatedGrid)> {
    let (catalog, _, _, mut read) = source()?;
    read.listing = listing(true);
    mutate(&mut read, |p| {
        p.name = NAME.into();
        p.scene_labels[0] = "Warm".into();
        p.scene_colors = vec![3; 8];
        p.chains[0].output_control[0]
            .expression_bypass_info
            .push(Default::default());
    })?;
    Ok((catalog, read))
}

fn adopted() -> Result<(Catalog, Reopened)> {
    let (catalog, read) = independent()?;
    let second = fresh(&read, 56);
    let session = Reopened::adopt(&catalog, read.position(), read, second)?;
    Ok((catalog, session))
}

fn capture(g: &CreatedGrid) -> Result<crate::capture::Qc> {
    let fw = crate::firmware::COROS;
    let mut qc = crate::qc::parse_binary(g.working_grid())?;
    qc.active_scene = Some('A');
    qc.firmware = Some(fw.into());
    let (directory, binding) = crate::qc::wire::Directory::read_listing(
        &g.listing,
        u32::from(g.position()),
        &qc.name,
        g.device().into(),
        g.observed_us(),
    )?;
    let report = json!({"source":"live_working_grid","qc":qc,
        "session":{"device":"Quad Cortex","firmware":fw,"active_scene":0,"position":g.position(),
        "directory":directory,"binding":binding,"dirty":g.dirty()}});
    crate::capture::Qc::decode(
        digest(b"target"),
        &serde_json::to_vec(&report)?,
        g.working_grid(),
    )?
    .with_target(&g.listing, &g.catalog)
}

#[test]
fn target_projection_keeps_archives_read_only_and_unverified() -> Result<()> {
    let (c, s) = independent()?;
    let first = capture(&s)?;
    let mut next = fresh(&s, 56);
    let second = capture(&next)?;
    let review = |other: &crate::capture::Qc, raw: &[u8]| {
        Reopened::inspect_targets(&c, POS, [(&first, &s.catalog), (other, raw)])
    };
    let result = review(&second, &s.catalog)?;
    assert_eq!(result["device_access"], false);
    assert_eq!(result["requires_live_check"], true);
    assert_eq!(result["source_recall_verified"], false);
    assert_eq!(result["archived_targets_only"], true);
    assert!(review(&first, &s.catalog).is_err());
    assert!(review(&second, &verification_catalog()).is_err());
    next.state.dirty = true;
    assert!(review(&capture(&next)?, &s.catalog).is_err());
    Ok(())
}

#[test]
fn existing_serial_loader_requires_this_units_library_and_exact_file_selectors() -> Result<()> {
    use crate::qc::preset::Split;
    let repo = loader_catalog();
    let mut catalog = Catalog::from_target(&repo)?;
    let library = AssetLibrary::new(
        identity(),
        catalog.target_sha()?,
        vec![Asset {
            kind: Kind::CaptureV1,
            name: "One".into(),
            key: "a".repeat(64),
            factory: true,
        }],
    )?;
    catalog.add_observations(
        &catalog.target_sha()?,
        &identity(),
        [(
            14000,
            Measurement {
                bypass: true,
                ..Default::default()
            },
        )]
        .into(),
    )?;
    let mut p = tone(true)?;
    p.name = NAME.into();
    for r in [0, 2] {
        p.chains[r].split_control_points = vec![Split { split: -1, mix: -1 }];
    }
    let mut g = CreatedGrid {
        state: obs(55, POS, false),
        preset: p.encode_to_vec(),
        listing: listing(true),
        catalog: repo,
    };
    let read = |c: &Catalog, s: &CreatedGrid| Reopened::adopt(c, POS, fresh(s, 55), fresh(s, 56));
    assert!(read(&catalog, &g).is_err());
    let catalog = catalog.with_library(&library.encode()?)?;
    let session = read(&catalog, &g)?;
    let status = session.status()?;
    let result = session.resolve_sound(&session.draft().id()?)?;
    assert!(result.yaml.is_none());
    assert_eq!(
        result.reconstruction.status,
        crate::sound::Status::RequiresAssets
    );
    assert_eq!(
        result.reconstruction.requirements[0].path,
        "/blocks/R1C1/assets/0"
    );
    assert!(!serde_json::to_string(&result)?.contains(&"a".repeat(64)));
    assert_eq!(
        status["definition"]["blocks"]["R1C1"]["assets"],
        json!(["One"])
    );
    assert!(!status.to_string().contains(&"a".repeat(64)));
    mutate(&mut g, |p| {
        p.chains[0].models[0].params[5].param_values[7] = ParamValue::from_text("Other".into())
    })?;
    assert!(read(&catalog, &g).is_err());
    Ok(())
}

#[test]
fn adopted_lane_with_opaque_metadata_stays_editable_without_exporting_it() -> Result<()> {
    let (c, mut first) = independent()?;
    mutate(&mut first, |p| {
        p.chains[0].output_control[0].params[0]
            .dynamic_icons
            .push("synthetic-private".into());
    })?;
    let second = fresh(&first, 56);
    let session = Reopened::adopt(&c, POS, first, second)?;
    let draft = session.draft();
    let result = session.resolve_sound(&draft.id()?)?;
    assert!(result.yaml.is_none());
    assert!(
        result
            .reconstruction
            .requirements
            .iter()
            .any(|r| r.path.starts_with("/qc/rows/0/output/controls/")
                && r.reason.contains("dynamic_icons"))
    );
    assert!(!serde_json::to_string(&result)?.contains("synthetic-private"));
    assert_eq!(session.preview_cached(draft, &c)?["request_count"], 0);
    Ok(())
}

#[test]
fn adopts_named_parallel_grid_without_save_proof() -> Result<()> {
    let (catalog, session) = adopted()?;
    let status = session.status()?;
    let result = session.resolve_sound(&session.draft().id()?)?;
    assert!(result.yaml.is_some(), "{:?}", result.reconstruction);
    assert_eq!(serde_json::to_value(&result)?["saved_on_device"], false);
    assert_eq!(session.status()?, status);
    assert_eq!(status["source_recall_verified"], false);
    assert_eq!(status["adopted_working_grid"], true);
    assert_eq!(status["saved"], false);
    assert_eq!(status["permits_save"], false);
    assert_eq!(
        status["definition"]["blocks"]["R4C2"]["controls"][LEVEL],
        json!(-6)
    );
    assert_eq!(status["definition"]["scenes"]["A"], "Warm");
    assert_eq!(
        status["definition"]["lanes"][MIX]["LEVEL A (dB)"]
            .as_object()
            .unwrap()
            .len(),
        8
    );
    assert_eq!(status["name"], NAME);
    assert!(status.get("insertion_defaults").is_none());
    let d = Draft::parse(session.draft().yaml()?.as_bytes(), &catalog)?;
    assert_eq!(session.preview_cached(&d, &catalog)?["request_count"], 0);
    let new_assignment = d.revise(&catalog, MIX, "LEVEL B (dB)", Some('B'), json!(-4))?;
    assert!(session.preview_cached(&new_assignment, &catalog).is_err());
    assert!(VariationPlan::new(session, &d, &catalog, ALT, TITLE, Isolation::default()).is_err());
    Ok(())
}

#[test]
fn adoption_requires_independent_clean_reads_with_matching_identity() -> Result<()> {
    let (c, sample) = independent()?;
    for issue in [
        "position",
        "dirty",
        "device",
        "scene",
        "old",
        "different",
        "listing",
        "catalog",
        "blank",
        "title",
        "invalid header",
    ] {
        let mut first = fresh(&sample, 55);
        let mut second = fresh(&sample, 56);
        match issue {
            "position" => first.state.position = ALT,
            "dirty" => {
                first.state.dirty = true;
                second.state.dirty = true;
            }
            "device" => second.state.device = digest(b"other"),
            "scene" => first.state.active_scene = 1,
            "old" => second.state.observed_us = 55,
            "different" => pan(&mut second)?,
            "listing" => insert(&mut second, ALT, TITLE),
            "catalog" => second.catalog.push(0),
            "blank" => first.listing = listing(false),
            "title" => mutate(&mut first, |p| p.name = "Another".into())?,
            _ => first.preset.extend([18, 0]),
        }
        assert!(Reopened::adopt(&c, POS, first, second).is_err(), "{issue}");
    }
    let second = fresh(&sample, 56);
    assert!(Reopened::adopt(&c, ALT, sample, second).is_err());
    Ok(())
}

#[test]
fn adoption_rejects_unsupported_grids_even_when_reads_match() -> Result<()> {
    let (c, sample) = independent()?;
    for issue in [
        "unknown model",
        "midi",
        "partial",
        "stomp",
        "expression",
        "sidechain",
        "split",
        "output",
        "hidden scene",
        "wrong default",
        "length",
        "mixer",
    ] {
        let mut grid = fresh(&sample, 55);
        mutate(&mut grid, |p| match issue {
            "unknown model" => p.chains[2].models[1].hash = u32::MAX,
            "midi" => p.midi_messages[0].kind = 3,
            "partial" => {
                p.midi_messages_general_v2.pop();
            }
            "stomp" => p.stomp_mode_assignments.push(Default::default()),
            "expression" => p.chains[2].models[1].params[0].expression = Some(1),
            "sidechain" => p.chains[2].models[1].sidechain_sink_flag = Some(true),
            "split" => p.chains[2].split_control_points[0].mix = 0,
            "output" => p.chains[3].out_portid = 19,
            "hidden scene" => {
                p.chains[2].models[1].params[0].param_values[7] = ParamValue::from_float(0.5)
            }
            "wrong default" => p.default_scene = Some(1),
            "length" => p.chains[2].models[1].params.push(Default::default()),
            _ => p.chains[2].mix_bypass[0].bypass = true,
        })?;
        let second = fresh(&grid, 56);
        assert!(Reopened::adopt(&c, POS, grid, second).is_err(), "{issue}");
    }
    Ok(())
}

#[test]
fn adopted_baseline_detects_conflicts_and_protects_unrepresented_fields() -> Result<()> {
    for issue in ["conflict", "manual", "hidden"] {
        let (c, s) = adopted()?;
        let mut g = fresh(s.current(), 57);
        g.state.dirty = true;
        pan(&mut g)?;
        let collision = issue == "conflict";
        if issue == "hidden" {
            mutate(&mut g, |p| p.scene_colors[4] = 2)?;
        }
        let d = if collision {
            s.draft().revise(&c, MIX, "PAN B", None, json!(4))?
        } else {
            s.draft().revise(&c, "R3C2", LEVEL, None, json!(-6))?
        };
        let change = s.preview(&d, &c, g);
        if issue == "hidden" {
            assert!(change.is_err());
            continue;
        }
        let change = change?;
        assert_eq!(change.review()["can_apply"], !collision);
        assert_eq!(change.count(), usize::from(!collision));
        if !collision {
            assert_eq!(
                change.review()["pending_manual_changes"][0]["control"],
                "PAN B"
            );
        }
    }
    Ok(())
}

#[test]
fn adopted_variation_rechecks_the_complete_original_and_recalled_settings() -> Result<()> {
    for (pos, name) in [(POS, TITLE), (ALT, NAME), (3, TITLE), (ALT, TITLE)] {
        let (c, s) = adopted()?;
        let (d, s) = edit_mixer(&c, &s.draft().clone(), s)?;
        let mut e = variation_reads(&s)?;
        let plan = VariationPlan::new(s, &d, &c, pos, name, Isolation::default());
        if pos != ALT || name != TITLE {
            assert!(plan.is_err());
            continue;
        }
        let plan = plan?;
        assert_eq!(plan.review()["source_recall_verified"], false);
        assert_eq!(plan.review()["overwrite"], false);
        let receipt = plan.verify(&e)?;
        assert_eq!(receipt["original_working_bytes_restored"], true);
        assert_eq!(receipt["persisted_across_recall"], true);
        mutate(&mut e.original, |p| p.scene_colors[3] = 2)?;
        assert!(plan.verify(&e).is_err());
        mutate(&mut e.original, |p| p.scene_colors[3] = 3)?;
        mutate(&mut e.recalled, |p| p.scene_colors[3] = 2)?;
        assert!(plan.verify(&e).is_err());
        mutate(&mut e.recalled, |p| p.scene_colors[3] = 3)?;
        let alt = Draft::parse(receipt["saved_yaml"].as_str().unwrap().as_bytes(), &c)?;
        let first = fresh(&e.recalled, 67);
        let saved = plan.saved_tone(e)?;
        let mut inventory = crate::inventory::Builder::new(Some(&c))?;
        assert_eq!(saved.variation_source, Some("adopted"));
        assert!(inventory.add_qc_save(&saved).is_err());
        inventory.add_qc_variation(&saved)?;
        let report = inventory.finish()?.query(crate::inventory::Query {
            kind: Some("qc_save"),
            ..Default::default()
        })?;
        assert_eq!(report["matches"], 1);
        assert_eq!(report["rows"][0]["evidence"]["variation_source"], "adopted");
        assert!(!report.to_string().contains(TITLE));
        let reopened = saved.reopen(&alt, &c, &first, fresh(&first, 68))?;
        let status = reopened.status()?;
        assert_eq!(status["source_recall_verified"], true);
        assert_eq!(status["adopted_working_grid"], false);
        assert_eq!(status["requires_original_session"], true);
        assert!(status.get("insertion_defaults").is_none());
        assert_eq!(reopened.preview_cached(&alt, &c)?["request_count"], 0);
    }
    Ok(())
}

#[test]
fn preserves_only_strictly_validated_primary_latches() -> Result<()> {
    use crate::qc::preset::Stomp;
    let (c, sample) = independent()?;
    for case in [
        "latch",
        "missing",
        "empty",
        "shared",
        "momentary",
        "label",
        "mode",
        "legacy",
    ] {
        let mut g = fresh(&sample, 55);
        mutate(&mut g, |p| {
            let a = Stomp {
                row: 2,
                column: 1,
                stomp_index: 2,
                kind: Some(0),
            };
            p.stomp_mode_assignments.push(a.clone());
            if case != "missing" {
                p.stomp_is_momentary.insert(2, case == "momentary");
            }
            match case {
                "empty" => p.stomp_mode_assignments[0].column = 3,
                "shared" => p.stomp_mode_assignments.push(Stomp { row: 3, ..a }),
                "label" => {
                    p.stomp_labels.insert(2, "Stage".into());
                }
                "mode" => p.stomp_mode_assignments[0].kind = Some(1),
                "legacy" => p.legacy_stomp_mode_stomp_data.push(Default::default()),
                _ => {}
            }
        })?;
        let next = fresh(&g, 56);
        let session = Reopened::adopt(&c, POS, g, next);
        if case != "latch" {
            assert!(session.is_err(), "{case}");
            continue;
        }
        let session = session?;
        assert_eq!(session.status()?["preserved_primary_latches"]["count"], 1);
        let (draft, session) = edit_mixer(&c, &session.draft().clone(), session)?;
        let mut e = variation_reads(&session)?;
        let plan = VariationPlan::new(session, &draft, &c, ALT, TITLE, Isolation::default())?;
        assert_eq!(
            plan.verify(&e)?["preserved_primary_latches"]["editable"],
            false
        );
        mutate(&mut e.recalled, |p| p.stomp_mode_assignments.clear())?;
        assert!(plan.verify(&e).is_err());
    }
    Ok(())
}
