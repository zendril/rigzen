use super::*;
mod measured;

fn pair() -> Result<(Sample, String)> {
    let (mut s, mut xml) = sample(SWITCH_CAB)?;
    xml = xml.replace(
        &format!(r#"id="{SWITCH_CAB}" name="#),
        r#"hidden="true" id="12000" name="#,
    );
    let start = xml
        .find(r#"id="12000""#)
        .context("missing synthetic cabinet")?;
    let end = start + xml[start..].find("</Model>").unwrap() + "</Model>".len();
    for id in [12003, 12004] {
        xml.insert_str(end,&format!(r#"<Model clones="12000" id="{id}" name="Synthetic cabinet {id}"><Parameter defaultValue="{DEFAULT}" max="999" min="0" name="ir selector" replaces="1" steps="1000" type="string" units=""/><Parameter defaultValue="{THIRD}" max="999" min="0" name="ir selector" replaces="9" steps="1000" type="string" units=""/></Model>"#));
    }
    s.target = synthetic_repo(&xml);
    Ok((s, xml))
}

fn preview(s: &Sample, ids: &[u32]) -> Result<VerificationPlan> {
    VerificationPlan::mic_exchange(s.source()?, 8, ids, Isolation::default())
}

#[test]
fn exchange_needs_two_distinct_declared_factory_keys_on_each_cabinet() -> Result<()> {
    let (s, xml) = pair()?;
    for ids in [&[][..], &[12003, 12003], &[12000], &[12003; 17]] {
        assert!(preview(&s, ids).is_err());
    }
    for broken in [
        xml.replace(THIRD, DEFAULT),
        xml.replace(THIRD, "Other_Cab_C"),
        xml.replace(THIRD, "Series_Example_B.wav"),
        xml.replace(THIRD, "Series_Example_B_extra"),
        xml.replace(r#"steps="1000""#, r#"steps="999""#),
        xml.replace(r#"max="999""#, r#"dynamic="true" max="999""#),
    ] {
        let mut invalid = Sample::new()?;
        invalid.target = synthetic_repo(&broken);
        assert!(preview(&invalid, &[12003]).is_err());
    }
    Ok(())
}

#[test]
fn complete_exchange_replays_per_cabinet_and_binds_shared_drafts() -> Result<()> {
    let (s, _) = pair()?;
    for ids in [vec![12003], vec![12003, 12004]] {
        let p = preview(&s, &ids)?;
        assert_eq!(p.review()["version"], 18);
        assert_eq!(p.review()["grid_requests"], 5 * ids.len());
        assert_eq!(p.review()["selection_requests"], 2);
        let mut board = Cabinet::new(&s)?;
        board.exchanges = ids.clone();
        let mut log = Archive::default();
        let result = log.run(&mut board)?;
        assert_eq!(result["alternatives_verified"], 2 * ids.len());
        assert_eq!(result["audio_verified"], false);
        assert_eq!(board.inner.edits, 5 * ids.len());
        let book = log.replay(&s, s.catalog()?, p.review())?;
        assert_eq!(book.verified_mics(12004).is_empty(), ids.len() == 1);
        let view = book.tone_models(Some(12003))?;
        let row = &view["models"][0];
        assert_eq!(row["verified_mic_channels"], 2);
        assert_eq!(
            row["catalog_session"]["mic_keys"],
            json!(["IR SELECTOR [1]", "IR SELECTOR [9]"])
        );
        let fields = row["controls"].as_array().unwrap();
        for i in [1, 9] {
            let selector = fields
                .iter()
                .find(|f| f["index"] == i)
                .context("missing generated selector")?;
            assert_eq!(selector["selector"]["declared_pair_only"], true);
            assert_eq!(selector["scenes"], false);
            assert_eq!(selector["selector"]["choices"].as_array().unwrap().len(), 2);
        }
        let draft = crate::tone::Draft::parse(
            &serde_json::to_vec(
                &json!({"format":"rigzen.tone","version":1,"name":"Test","blocks":{"R1C1":{"id":12003}}}),
            )?,
            &book,
        )?;
        let revise = |v| draft.revise(&book, "R1C1", "IR SELECTOR [1]", None, v);
        let changed = revise(json!({"label":"C"}))?;
        let run = crate::tone::catalog_session::rehearse(&book, &draft, &changed)?;
        assert_eq!(run["revision_requests"], 1);
        assert_eq!(
            crate::tone::catalog_session::rehearse(&book, &changed, &changed)?["revision_requests"],
            0
        );
        assert!(revise(json!({"key":SECOND})).is_err());
        assert!(revise(json!({"A":{"key":THIRD}})).is_err());
        assert!(
            draft
                .revise(
                    &s.catalog()?,
                    "R1C1",
                    "IR SELECTOR [1]",
                    None,
                    json!({"key":THIRD})
                )
                .is_err()
        );
        let mut altered = p.review().clone();
        altered["cabinets"][0]["channels"]["1"]["default_key"] = THIRD.into();
        assert!(log.replay(&s, s.catalog()?, &altered).is_err());
        let mut receipt = log.clone();
        receipt.events.pop();
        assert!(receipt.replay(&s, s.catalog()?, p.review()).is_err());
        let mut damaged = log.clone();
        damaged.snapshots.remove(&5);
        assert!(damaged.replay(&s, s.catalog()?, p.review()).is_err());
    }
    Ok(())
}

#[test]
fn failed_exchange_never_advances_to_the_next_channel_or_cabinet() -> Result<()> {
    let (s, _) = pair()?;
    for (edit, fault) in [
        (1, Fault::WrongInitial),
        (1, Fault::SceneMode),
        (2, Fault::WrongChannel),
        (3, Fault::Drift),
        (4, Fault::Route),
        (5, Fault::Delivery),
    ] {
        let mut board = Cabinet::new(&s)?;
        board.exchanges = vec![12003, 12004];
        board.fault = Some((edit, fault));
        let mut log = Archive::default();
        assert!(log.run(&mut board).is_err());
        assert_eq!(board.inner.edits, edit);
        assert_eq!(board.inner.recalls, 0);
        assert!(
            log.replay(&s, s.catalog()?, preview(&s, &board.exchanges)?.review())
                .is_err()
        );
    }
    Ok(())
}
