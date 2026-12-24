//! Synthetic end-to-end routing evidence. Every successful reopen needs
//! a full working session, a verified save, and two newer observations.
use super::*;
use crate::tone::catalog_session::Session;

fn sample(kind: &str) -> Result<(Session, Draft, Catalog)> {
    match kind {
        "Normal" | "Split" => Session::stereo_save_sample(kind == "Split"),
        "sidechain" => Session::sidechain_save_sample(),
        _ => Session::structural_save_sample(kind),
    }
}

fn drift(kind: &str, grid: &mut CreatedGrid) -> Result<()> {
    mutate(grid, |p| match kind {
        "Normal" | "Split" => {
            p.chains[2].splitter[0].params[1].param_values[7] =
                ParamValue::from_float(f32::from(kind == "Normal"))
        }
        "sidechain" => p.chains[0].models[0].sidechain_source_flag = Some(false),
        "transfer" => p.chains[2].models[3].hash = 0,
        "collapse" => p.chains[2].split_control_points[0].split = 1,
        "unlink" => p.chains[0].out_portid = 0,
        _ => unreachable!(),
    })
}

fn open_route(kind: &str) -> Result<(Catalog, Draft, Reopened)> {
    let (session, draft, catalog) = sample(kind)?;
    let evidence = saved_reads(&session)?;
    let read = fresh(&evidence.recalled, 55);
    let (saved, review) =
        SavedTone::from_save(session, &draft, Isolation::default(), evidence, &catalog)
            .with_context(|| format!("saving {kind}"))?;
    assert_eq!(review["checked_route"], saved.receipt()["checked_route"]);
    if matches!(kind, "transfer" | "collapse" | "unlink") {
        assert_eq!(saved.last_structure, Some(kind));
    }
    let visit = saved.reopen(&draft, &catalog, &read, fresh(&read, 56))?;
    assert_eq!(visit.status()?["checked_route"], review["checked_route"]);
    assert_eq!(visit.preview_cached(&draft, &catalog)?["request_count"], 0);
    assert_eq!(visit.status()?["permits_routing"], false);
    Ok((catalog, draft, visit))
}

fn saved_again(kind: &str) -> Result<SavedTone> {
    let (session, draft, book) = sample(kind)?;
    let evidence = saved_reads(&session)?;
    Ok(SavedTone::from_save(session, &draft, Isolation::default(), evidence, &book)?.0)
}

#[test]
fn full_route_must_survive_creation_recall_and_reopen() -> Result<()> {
    for kind in [
        "Normal",
        "Split",
        "sidechain",
        "transfer",
        "collapse",
        "unlink",
    ] {
        let (session, draft, _) = sample(kind)?;
        let mut reads = saved_reads(&session)?;
        let plan = CatalogSavePlan::new(session, &draft, Isolation::default())
            .with_context(|| format!("planning {kind}"))?;
        assert!(
            plan.authorize(plan.review()["start_id"].as_str().unwrap())
                .is_err()
        );
        assert_eq!(plan.review()["overwrite"], false);
        assert_eq!(plan.review()["grid_edits"], false);
        assert_eq!(plan.review()["create_count"], 1);
        let good = fresh(&reads.created, 52);
        drift(kind, &mut reads.created)?;
        assert!(plan.verify(&reads).is_err(), "{kind} CREATE");
        reads.created = good;
        drift(kind, &mut reads.recalled)?;
        assert!(plan.verify(&reads).is_err(), "{kind} recall");

        let (catalog, draft, visit) = open_route(kind)?;
        let saved = saved_again(kind)?.with_visit(&visit, &catalog)?;
        assert_eq!(saved.visit_edits, Some(0));
        assert!(saved.with_visit(&visit, &catalog).is_err());
        let other = if kind == "Split" { "Normal" } else { "Split" };
        assert!(saved_again(other)?.with_visit(&visit, &catalog).is_err());
        let mut changed = fresh(visit.current(), 57);
        changed.state.dirty = true;
        drift(kind, &mut changed)?;
        assert!(
            visit.preview(&draft, &catalog, changed).is_err(),
            "{kind} drift"
        );
    }
    Ok(())
}

#[test]
fn reopened_numeric_edit_and_variation_retain_the_exact_route() -> Result<()> {
    for kind in ["Split", "sidechain", "transfer", "collapse", "unlink"] {
        let (catalog, draft, visit) = open_route(kind)?;
        let (cell, row, col) = if kind == "Split" {
            ("R3C3", 2, 2)
        } else {
            ("R1C1", 0, 0)
        };
        let revised = draft.revise(&catalog, cell, "DISTORTION", None, json!(7))?;
        let before = fresh(visit.current(), 57);
        let update = visit.preview(&revised, &catalog, fresh(&before, 57))?;
        assert_eq!(update.review()["request_count"], 1);
        let mut after = fresh(&before, 59);
        after.state.dirty = true;
        mutate(&mut after, |p| {
            p.chains[row].models[col].params[0]
                .param_values
                .fill(ParamValue::from_float(0.7))
        })?;
        let id = update.review()["preview_id"].as_str().unwrap().to_owned();
        let (visit, _) = update.verify(
            &id,
            |i| Ok(fresh(if i == 0 { &before } else { &after }, 58 + i as u64)),
            fresh(&after, 60),
        )?;
        assert_eq!(
            visit.preview_cached(&revised, &catalog)?["request_count"],
            0
        );
        let saved = saved_again(kind)?.with_visit(&visit, &catalog)?;
        assert_eq!(saved.visit_edits, Some(1));
        let mut inventory = crate::inventory::Builder::new(Some(&catalog))?;
        inventory.add_qc_save(&saved)?;
        let report = inventory.finish()?;
        assert_eq!(report.summary()["qc"]["reopened_examples"], 1);
        assert_eq!(report.summary()["qc"]["reopened_edited_examples"], 1);
        let mut evidence = variation_reads(&visit)?;
        let plan = VariationPlan::new(visit, &revised, &catalog, ALT, TITLE, Isolation::default())?;
        let receipt = plan.verify(&evidence)?;
        assert_eq!(
            receipt["checked_route"].is_object(),
            matches!(kind, "sidechain" | "Split"),
            "explicit selector check for {kind}"
        );
        assert_eq!(plan.review()["checked_route"], receipt["checked_route"]);
        let recall = fresh(&evidence.recalled, 67);
        drift(kind, &mut evidence.recalled)?;
        assert!(plan.verify(&evidence).is_err());
        evidence.recalled = fresh(&recall, 66);
        let alt = Draft::parse(receipt["saved_yaml"].as_str().unwrap().as_bytes(), &catalog)?;
        let saved = plan.saved_tone(evidence)?;
        // A copy preserves the route but does not repeat the structural action.
        assert_eq!(saved.last_structure, None);
        assert_eq!(saved.variation_source, Some("reopened"));
        let next = saved.reopen(&alt, &catalog, &recall, fresh(&recall, 68))?;
        assert_eq!(next.preview_cached(&alt, &catalog)?["request_count"], 0);
    }
    Ok(())
}

#[test]
fn opening_a_route_never_approves_changing_it() -> Result<()> {
    for (kind, at, key, target) in [
        ("Normal", "R3.combined_splitter", "STEREO", "Split"),
        ("Split", "R3.combined_splitter", "STEREO", "Normal"),
        ("sidechain", "R1C3", "sidechain", "Off"),
    ] {
        let (catalog, draft, visit) = open_route(kind)?;
        let route = visit.status()?["checked_route"].clone();
        assert_eq!(route["control"], key);
        assert_eq!(
            route["value"],
            if kind == "sidechain" { "R1C1" } else { kind }
        );
        let changed = draft.revise(&catalog, at, key, None, json!(target))?;
        assert!(visit.preview_cached(&changed, &catalog).is_err());
    }
    Ok(())
}
