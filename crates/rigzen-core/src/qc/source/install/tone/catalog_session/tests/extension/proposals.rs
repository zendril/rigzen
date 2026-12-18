use super::*;

#[test]
fn unsupported_connected_edits_identify_the_cells_and_both_offline_tools() -> Result<()> {
    let cat = measured("device", 0.25)?;
    let base = sound(&cat)?;
    let session = active(&cat, &base)?;
    let fresh = || read(10, 7, true, &mounted(&cat, 0.25, 2)?);
    for (edit, detail) in [
        (
            json!({"operation":"move","at":"R1C3","to":"R1C5"}),
            "move model 38 from R1C3 to R1C5",
        ),
        (
            json!({"operation":"remove","at":"R1C3"}),
            "remove model 38 at R1C3",
        ),
        (
            json!({"operation":"replace","at":"R1C3","block":{"id":37}}),
            "replace model 38 at R1C3 with model 37",
        ),
    ] {
        let (next, proposal) = base.chain_revision(&cat, &edit)?;
        assert_eq!(proposal["device_writes"], 0);
        if edit["operation"] == "move" {
            // Even this model with verified shared bypass cannot migrate.
            assert!(proposal.get("alternative").is_none());
        }
        // Both clients check the cached revision before opening a device.
        let message = session.preview_cached(&next, &cat).unwrap_err().to_string();
        for text in [
            detail,
            "tone chain (CLI)",
            "tone_chain (MCP)",
            "offline proposal",
        ] {
            assert!(message.contains(text), "{message}");
        }
        let extended = active(&cat, &base)?.extend(&next, &cat, fresh()?);
        let settings = active(&cat, &base)?.preview(&next, &cat, fresh()?);
        assert_eq!(extended.err().unwrap().to_string(), message);
        assert_eq!(settings.err().unwrap().to_string(), message);
    }
    assert_eq!(session.preview_cached(&base, &cat)?["request_count"], 0);
    Ok(())
}

#[test]
fn duplicating_yaml_keeps_manual_edits_only_at_the_original_cell() -> Result<()> {
    let cat = measured("device", 0.25)?;
    let next = enlarged(&cat)?;
    let update = inserted(&cat, &next, 0.0625, 0.25)?;
    assert_eq!(update.review()["request_count"], 0);
    let independent = read(14, 7, true, &added(&cat, 0.0625, 0.25, false)?)?;
    let session = update.verify(None, |_| panic!("unexpected writes"), independent)?;
    let status = session.status()?;
    assert_eq!(status["working"]["R1C1"]["controls"][LEVEL], -6.0);
    assert_eq!(status["working"]["R1C2"]["controls"][LEVEL], 0.0);
    assert!(session.into_save(&next).is_err());
    Ok(())
}

#[test]
fn bypass_proposals_respect_assignments_and_adjacent_occupancy() -> Result<()> {
    let cat = measured("device", 0.25)?;
    let edit = json!({"operation":"replace","at":"R1C3","block":{"id":37}});
    let right = draft(
        &cat,
        json!({"R1C3":{"id":38},"R1C4":{"id":37,"controls":{(LEVEL):-6}}}),
    )?;
    let proposal = right.chain(&cat, &edit)?;
    assert_eq!(proposal["alternative"]["insert_at"], "R1C2");
    let alternate = Draft::parse(
        proposal["alternative"]["yaml"].as_str().unwrap().as_bytes(),
        &cat,
    )?;
    assert_eq!(
        alternate.doc.blocks["R1C4"].controls,
        right.doc.blocks["R1C4"].controls
    );
    for at in ["R1C1", "R1C8"] {
        let adjacent = if at == "R1C1" { "R1C2" } else { "R1C7" };
        let blocked = draft(&cat, json!({(at):{"id":38},(adjacent):{"id":37}}))?;
        let change = json!({"operation":"replace","at":at,"block":{"id":37}});
        assert!(blocked.chain(&cat, &change)?.get("alternative").is_none());
    }
    let remove = json!({"operation":"remove","at":"R1C3"});
    let off = sound(&cat)?.revise(&cat, "R1C3", "bypass", None, json!(true))?;
    assert!(off.chain(&cat, &remove)?.get("alternative").is_none());
    let cat = Catalog::from_target(&crate::qc::source::repository::tests::scene_catalog())?;
    let assigned = draft(
        &cat,
        json!({"R1C1":{"id":10},"R1C3":{"id":10,"bypass":{"B":true}}}),
    )?;
    assert!(assigned.chain(&cat, &remove)?.get("alternative").is_none());
    Ok(())
}

#[test]
fn an_unexpected_occupant_blocks_both_insertion_and_bypass() -> Result<()> {
    let cat = measured("device", 0.25)?;
    let edit = json!({"operation":"replace","at":"R1C3","block":{"id":37}});
    let review = sound(&cat)?.chain(&cat, &edit)?;
    let proposal = &review["alternative"];
    assert_eq!(proposal["insert_at"], "R1C4");
    let alternate = Draft::parse(proposal["yaml"].as_str().unwrap().as_bytes(), &cat)?;
    // Someone inserted the same model manually after the draft was made.
    let mut changed = Preset::decode(added(&cat, 0.25, 0.25, false)?.as_slice())?;
    changed.chains[0].models.swap(1, 3);
    changed.bypass[0].columns.swap(1, 3);
    let occupied = |n| read(n, 7, true, &changed.encode_to_vec());
    let session = active(&cat, &sound(&cat)?)?;
    assert!(session.extend(&alternate, &cat, occupied(10)?).is_err());

    // Even with a clean preview, a collision before the first write stops it.
    let plan = extension(&cat, &alternate, 0.25)?;
    assert_eq!(plan.review()["known_setting_requests"], 1);
    let id = plan.review()["preview_id"].as_str().unwrap().to_owned();
    let mut permit = plan.authorize(&id)?;
    assert!(permit.begin(occupied(11)?).is_err());
    assert!(permit.request(1).is_err());
    Ok(())
}
