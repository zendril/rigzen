//! Synthetic selected preset. Treat the two drive blocks as licensed plugins,
//! and give only the local level controls evidence on the selected unit.
use super::*;
use crate::tone::catalog_session::Session as CatalogSession;

fn mixed() -> Result<(Catalog, CreatedGrid)> {
    let (_, mut grid) = independent()?;
    mutate(&mut grid, |p| {
        for (row, col) in [(0, 0), (2, 7)] {
            let block = &mut p.chains[row].models[col];
            block.sidechain_source_flag = Some(false);
            block.sidechain_sink_flag = Some(false);
        }
    })?;
    grid.catalog = CatalogSession::plugin_routing_target()?;
    let mut c = Catalog::from_target(&grid.catalog)?;
    c.add_observations(
        &c.target_sha()?,
        grid.device(),
        [(
            37,
            Measurement {
                defaults: [(LEVEL.into(), json!({"index":0,"insertion_normalized":0.25}))].into(),
                settings: [(LEVEL.into(), json!({"index":0}))].into(),
                bypass: false,
            },
        )]
        .into(),
    )?;
    Ok((c, grid))
}

fn visit() -> Result<(Catalog, Reopened)> {
    let (c, grid) = mixed()?;
    let other = fresh(&grid, 56);
    let s = Reopened::adopt(&c, POS, grid, other)?;
    Ok((c, s))
}

fn level(g: &mut CreatedGrid, row: usize, value: f32) -> Result<()> {
    g.state.dirty = true;
    mutate(g, |p| {
        p.chains[row].models[1].params[0]
            .param_values
            .fill(ParamValue::from_float(value))
    })
}

#[test]
fn measured_shared_edit_and_inverse_preserve_each_plugin_and_never_authorize_save() -> Result<()> {
    let (c, s) = visit()?;
    let status = s.status()?;
    assert_eq!(status["protected_plugins"], json!({"R1C1":10,"R3C8":10}));
    assert_eq!(status["shared_local_numeric_only"], true);
    assert_eq!(status["licenses_confirmed"], false);
    assert_eq!(status["requires_identical_native_catalog"], true);
    assert_eq!(status["permits_variation"], false);
    assert_eq!(status["source_recall_verified"], false);
    for at in ["R1C1", "R3C8"] {
        let block = &status["definition"]["blocks"][at];
        assert_eq!(block["id"], 10);
        assert!(block.get("controls").is_none() && block.get("bypass").is_none());
    }
    let d = Draft::parse(s.draft().yaml()?.as_bytes(), &c)?;
    assert_eq!(s.preview_cached(&d, &c)?["request_count"], 0);
    assert!(d.reviewed_definition().is_err());
    assert!(crate::tone::DraftGrid::default().preview(&d).is_err());
    assert!(d.verified_structural_operations(&c).is_empty());
    assert!(
        d.chain(&c, &json!({"operation":"move","at":"R3C2","to":"R3C3"}))
            .is_err()
    );
    assert!(d.revise(&c, "R1C1", "TONE", None, json!(2)).is_err());
    assert!(d.revise(&c, "R3C2", LEVEL, Some('C'), json!(-3)).is_err());
    assert!(s.resolve_sound(&d.id()?).is_err());
    let updated = d.revise(&c, "R3C2", LEVEL, None, json!(-6))?;
    let prior = fresh(s.current(), 57);
    let edit = s.preview(&updated, &c, fresh(&prior, 57))?;
    assert_eq!(edit.count(), 1);
    let mut changed = fresh(&prior, 59);
    level(&mut changed, 2, 0.0625)?;
    let id = edit.review()["preview_id"].as_str().unwrap().to_owned();
    let (s, receipt) = edit.verify(
        &id,
        |n| Ok(fresh(if n == 0 { &prior } else { &changed }, 58 + n as u64)),
        fresh(&changed, 60),
    )?;
    assert_eq!(receipt["request_count"], 1);
    assert_eq!(receipt["preset_switched"], false);
    assert_eq!(s.preview_cached(&updated, &c)?["request_count"], 0);
    assert_eq!(s.preview_cached(&d, &c)?["request_count"], 1);
    assert!(VariationPlan::new(s, &updated, &c, ALT, TITLE, Isolation::default()).is_err());
    Ok(())
}

#[test]
fn no_unlock_reorder_new_field_or_bypass_even_with_a_valid_catalog() -> Result<()> {
    let (c, s) = visit()?;
    for issue in [
        "unlock",
        "partial",
        "missing",
        "replace",
        "move",
        "plugin",
        "bypass",
        "scene",
        "local bypass",
        "label",
        "lane",
        "remove control",
    ] {
        let mut d = s.status()?["definition"].take();
        match issue {
            "unlock" => {
                d.as_object_mut().unwrap().remove("protected_plugins");
            }
            "partial" => {
                d["protected_plugins"]
                    .as_object_mut()
                    .unwrap()
                    .remove("R3C8");
            }
            "missing" => {
                d["blocks"].as_object_mut().unwrap().remove("R1C1");
            }
            "replace" => {
                d["blocks"]["R1C1"]["id"] = 37.into();
            }
            "move" => {
                d["blocks"]["R1C2"] = d["blocks"].as_object_mut().unwrap().remove("R1C1").unwrap();
                d["protected_plugins"]["R1C2"] = d["protected_plugins"]
                    .as_object_mut()
                    .unwrap()
                    .remove("R1C1")
                    .unwrap();
            }
            "plugin" => d["blocks"]["R3C8"]["controls"]["TONE"] = 1.into(),
            "bypass" => d["blocks"]["R1C1"]["bypass"] = true.into(),
            "scene" => d["blocks"]["R3C2"]["controls"][LEVEL] = json!({"A":-3}),
            "local bypass" => d["blocks"]["R3C2"]["bypass"] = true.into(),
            "label" => d["scenes"]["A"] = "Another".into(),
            "lane" => d["lanes"][MIX]["PAN B"] = 1.into(),
            _ => {
                d["blocks"]["R4C2"]
                    .as_object_mut()
                    .unwrap()
                    .remove("controls");
            }
        }
        assert!(
            Draft::parse(&serde_json::to_vec(&d)?, &c)
                .and_then(|d| s.preview_cached(&d, &c))
                .is_err(),
            "{issue}"
        );
    }
    Ok(())
}

#[test]
fn protect_opaque_bytes_bypass_directory_and_unedited_fields_through_verification() -> Result<()> {
    for issue in [
        "plugin",
        "bypass",
        "label",
        "mixer",
        "catalog",
        "directory",
        "preflight",
        "post",
        "final",
    ] {
        let (c, s) = visit()?;
        let d = s.draft().revise(&c, "R3C2", LEVEL, None, json!(-6))?;
        let prior = fresh(s.current(), 57);
        let mut changed = fresh(&prior, 59);
        level(&mut changed, 2, 0.0625)?;
        let mut drift = fresh(
            if matches!(issue, "post" | "final") {
                &changed
            } else {
                &prior
            },
            57,
        );
        drift.state.dirty = true;
        match issue {
            "catalog" => drift.catalog.push(0),
            "directory" => insert(&mut drift, ALT, TITLE),
            "label" => mutate(&mut drift, |p| p.scene_labels[6] = "Drift".into())?,
            "mixer" => pan(&mut drift)?,
            "bypass" => mutate(&mut drift, |p| {
                p.bypass[2].columns[7].scenes[5].bypass ^= true
            })?,
            _ => mutate(&mut drift, |p| {
                p.chains[0].models[0].params[0]
                    .dynamic_icons
                    .push("private".into())
            })?,
        }
        if !matches!(issue, "preflight" | "post" | "final") {
            assert!(s.preview(&d, &c, drift).is_err(), "{issue}");
            continue;
        }
        let edit = s.preview(&d, &c, fresh(&prior, 57))?;
        let id = edit.review()["preview_id"].as_str().unwrap().to_owned();
        let result = edit.verify(
            &id,
            |i| {
                Ok(match (i, issue) {
                    (0, "preflight") => fresh(&drift, 58),
                    (0, _) => fresh(&prior, 58),
                    (_, "post") => fresh(&drift, 59),
                    _ => fresh(&changed, 59),
                })
            },
            fresh(if issue == "final" { &drift } else { &changed }, 60),
        );
        assert!(result.is_err(), "{issue}");
    }
    Ok(())
}

#[test]
fn local_conflict_blocks_and_unrelated_measured_edits_stay_pending() -> Result<()> {
    for row in [2, 3] {
        let (c, s) = visit()?;
        let d = s.draft().revise(&c, "R3C2", LEVEL, None, json!(-6))?;
        let mut g = fresh(s.current(), 57);
        level(&mut g, row, 0.5625)?;
        let edit = s.preview(&d, &c, g)?;
        assert_eq!(edit.review()["can_apply"], row != 2);
        assert_eq!(edit.count(), usize::from(row != 2));
        if row == 3 {
            assert_eq!(edit.review()["pending_manual_changes"][0]["control"], LEVEL);
        }
    }
    Ok(())
}

#[test]
fn unsupported_protected_layout_and_missing_trials_fail_closed() -> Result<()> {
    let (c, g) = mixed()?;
    let unmeasured = Catalog::from_target(&g.catalog)?;
    assert!(Reopened::adopt(&unmeasured, POS, fresh(&g, 55), fresh(&g, 56)).is_err());
    for issue in [
        "bypass",
        "parameter",
        "count",
        "expression",
        "mixer",
        "sidechain",
    ] {
        let mut a = fresh(&g, 55);
        mutate(&mut a, |p| match issue {
            "bypass" => {
                p.bypass[2].columns[7].scenes.pop();
            }
            "parameter" => {
                p.chains[0].models[0].params[0].param_values.pop();
            }
            "count" => {
                p.chains[0].models[0].params.pop();
            }
            "expression" => p.chains[0].models[0].params[0].expression = Some(1),
            "mixer" => p.chains[2].mix_bypass[0].bypass = true,
            _ => p.chains[0].models[0].sidechain_source_flag = Some(true),
        })?;
        let b = fresh(&a, 56);
        assert!(Reopened::adopt(&c, POS, a, b).is_err(), "{issue}");
    }
    Ok(())
}

#[test]
fn even_identical_declarations_cannot_replace_the_exact_native_catalog() -> Result<()> {
    let (c, g) = mixed()?;
    let mut second = fresh(&g, 56);
    second.catalog[4] ^= 1; // Only the gzip timestamp changes.
    assert_eq!(
        Catalog::from_target(&second.catalog)?.target_sha()?,
        c.target_sha()?
    );
    let error = Reopened::adopt(&c, POS, g, second)
        .err()
        .context("different native catalog accepted")?
        .to_string();
    assert!(
        error.contains("byte-identical") && error.contains("R1C1") && error.contains("R3C2"),
        "{error}"
    );
    Ok(())
}

#[test]
fn protected_plugin_visit_preserves_midi_and_returns_every_byte_with_the_inverse() -> Result<()> {
    let (c, mut g) = mixed()?;
    mutate(&mut g, |p| {
        p.midi_messages[0] = crate::qc::preset::MidiMessage {
            kind: 3,
            channel: 1,
            param1: u32::MAX,
            param2: u32::MAX,
            param3: 2,
        }
    })?;
    let s = Reopened::adopt(&c, POS, fresh(&g, 55), fresh(&g, 56))?;
    let d = s.draft().clone();
    let next = d.revise(&c, "R3C2", LEVEL, None, json!(-6))?;
    let mut changed = fresh(&g, 59);
    level(&mut changed, 2, 0.0625)?;
    let mut s = s;
    for (start, definition, before, after) in [(57, &next, &g, &changed), (61, &d, &changed, &g)] {
        let edit = s.preview(definition, &c, fresh(before, start))?;
        assert_eq!(edit.review()["preserved_on_load"]["program_change"], 2);
        assert_eq!(edit.count(), 1);
        let id = edit.review()["preview_id"].as_str().unwrap().to_owned();
        (s, _) = edit.verify(
            &id,
            |n| {
                Ok(fresh(
                    if n == 0 { before } else { after },
                    start + 1 + n as u64,
                ))
            },
            fresh(after, start + 3),
        )?;
    }
    assert_eq!(s.current().working_grid(), g.working_grid());
    assert!(!s.current().dirty());
    let mut drift = fresh(&g, 65);
    drift.state.dirty = true;
    mutate(&mut drift, |p| p.midi_messages[0].param3 = 3)?;
    assert!(s.preview(&next, &c, drift).is_err());
    Ok(())
}
