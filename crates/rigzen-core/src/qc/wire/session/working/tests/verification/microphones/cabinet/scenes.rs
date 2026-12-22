//! Exercise each v11 address at its exact measured insertion value.
//! Changes to other scenes, selectors or channels must stop the trial.
use super::*;

struct Mics<'a> {
    board: Cabinet<'a>,
    drift: bool,
}
impl Transport for Mics<'_> {
    fn receive(&mut self, wait: Duration) -> Result<Option<[u8; 129]>> {
        self.board.receive(wait)
    }
    fn send(&mut self, report: &[u8; 129]) -> Result<()> {
        let end = 3 + usize::from(report[1]) - 8;
        if u16::from_le_bytes([report[end], report[end + 1]]) != GRID || self.board.inner.edits == 0
        {
            return self.board.send(report);
        }
        let raw = &report[3..end];
        let request = Request::decode(raw)?;
        let body = &raw[request.encoded_len()..];
        let n = self.board.inner.edits - 1;
        self.board.inner.edits += 1;
        let id = self.board.scalars.unwrap();
        let (index, value) = write(id, n / 3 * 2 + usize::from(n % 3 == 2));
        let params = &mut self.board.inner.grid.chains[2].models[0].params;
        if n.is_multiple_of(3) {
            assert_eq!(
                body,
                &[
                    26,
                    14,
                    90,
                    12,
                    42,
                    8,
                    18,
                    4,
                    32,
                    1,
                    48,
                    index as u8,
                    40,
                    0,
                    112,
                    2
                ]
            );
            assert!(!params[index].scene_mode);
            params[index].scene_mode = true;
        } else {
            assert_eq!(&body[..11], &[26, 19, 90, 17, 42, 13, 18, 9, 42, 5, 21]);
            assert_eq!(&body[11..15], &value.to_le_bytes());
            assert_eq!(&body[15..], &[48, index as u8, 40, 0, 112, 2]);
            assert!(params[index].scene_mode);
            params[index].param_values[0] = ParamValue::from_float(value);
            if self.drift {
                params[index].param_values[7] = ParamValue::from_float(value);
            }
        }
        Ok(())
    }
}

fn record(
    s: &Sample,
    id: u32,
    book: &qc::Catalog,
    log: &mut Archive,
    drift: bool,
) -> Result<Value> {
    let plan = VerificationPlan::shared_scene_batch(
        s.source()?,
        8,
        &[id],
        "shared",
        Isolation::default(),
        book,
    )?;
    let preview = plan.review().clone();
    assert_eq!(preview["version"], 13);
    assert_eq!(preview["cabinet_scope"], true);
    assert_eq!(preview["asset_selection"], false);
    assert_eq!(
        preview["controls"],
        match id {
            LOADER => 1,
            MODEL => 6,
            _ => 4,
        }
    );
    let mut board = Mics {
        board: Cabinet::new(s)?,
        drift,
    };
    board.board.scalars = Some(id);
    verify_models(
        &mut board,
        plan.approve(preview["plan_id"].as_str().unwrap())?,
        |mut event, bytes| {
            let n = log.events.len() + 1;
            event["sequence"] = n.into();
            if let Some(bytes) = bytes {
                event["file"] = format!("grid-{n:06}.pb").into();
                log.snapshots.insert(n, bytes.to_vec());
            }
            log.events.push(event);
            Ok(())
        },
    )?;
    Ok(preview)
}

pub(super) fn verify(s: &Sample, id: u32, book: qc::Catalog) -> Result<qc::Catalog> {
    let mut archive = Archive::default();
    let preview = record(s, id, &book, &mut archive, false)?;
    assert!(archive.replay(s, s.catalog()?, &preview).is_err());
    let mut parent = Archive::default();
    let mut receiver = Cabinet::new(s)?;
    receiver.scalars = Some(id);
    parent.run(&mut receiver)?;
    let shared = || parent.replay(s, s.catalog()?, plan(s, id)?.review());
    let mut partial = archive.clone();
    partial.snapshots.remove(&7);
    assert!(partial.replay(s, shared()?, &preview).is_err());
    let mut changed = preview.clone();
    changed["cabinet_scope"] = false.into();
    assert!(archive.replay(s, shared()?, &changed).is_err());
    archive.replay(s, book, &preview)
}

// Synthetic short plugin layout. The two room switches are measured
// on the shared grid, but their level declarations have empty off-lists.
fn paired_room() -> Result<(Sample, String)> {
    let (mut s, xml) = sample(MODEL)?;
    let mut grid = Preset::decode(s.cabinet.as_slice())?;
    grid.chains[0].models[1].params.drain(19..22);
    s.cabinet = grid.encode_to_vec();
    let marker = format!(r#"id="{PAIRED_ROOM}" name="#);
    let mut xml = xml.replace(&format!(r#"id="{MODEL}" name="#), &marker);
    let start = xml.find(&marker).unwrap();
    let slots: Vec<_> = xml[start..]
        .match_indices("<Parameter ")
        .map(|(i, _)| start + i)
        .collect();
    let mut room = String::new();
    for (channel, side) in [("LEFT", "L"), ("RIGHT", "R")] {
        room.push_str(&format!(r#"<Parameter defaultValue="0" max="1" min="0" name="ROOM {channel}" stepNames="Off,On" steps="2" type="switch" units=""/><Parameter defaultValue="-24.0" max="12" min="-60" name="ROOM {side} LEVEL" skew="1" toggleOff="" toggleStep="0" type="float" units="dB"/>"#));
    }
    room.push_str(r#"<Parameter hidden="true" name="Room metadata" type="switch"/><Parameter name="Side A" type="float"/><Parameter name="Side B" type="float"/>"#);
    xml.replace_range(slots[19]..slots[29], &room);
    s.target = synthetic_repo(&xml);
    Ok((s, xml))
}

fn measured_room(s: &Sample) -> Result<qc::Catalog> {
    let shared = plan(s, PAIRED_ROOM)?;
    assert_eq!(shared.review()["max_parameter_writes"], 12);
    let mut board = Cabinet::new(s)?;
    board.scalars = Some(PAIRED_ROOM);
    let mut log = Archive::default();
    log.run(&mut board)?;
    log.replay(s, s.catalog()?, shared.review())
}

fn room_preview(s: &Sample, book: &qc::Catalog) -> Result<VerificationPlan> {
    VerificationPlan::shared_scene_batch(
        s.source()?,
        8,
        &[PAIRED_ROOM],
        "shared",
        Isolation::default(),
        book,
    )
}

#[test]
fn paired_empty_room_lists_allow_only_unlinked_microphones() -> Result<()> {
    let (mut s, xml) = paired_room()?;
    let book = verify(&s, PAIRED_ROOM, measured_room(&s)?)?;
    let scope = &book.tone_models(Some(PAIRED_ROOM))?["models"][0]["catalog_session"];
    assert_eq!(scope["scene_switches"], 2);
    assert_eq!(scope["scene_numeric_keys"].as_array().unwrap().len(), 2);
    s.target = synthetic_repo(&xml.replace(
        r#"name="Room metadata""#,
        r#"linkedSceneMode="2" name="Room metadata" toggleOn="8""#,
    ));
    let preview = room_preview(&s, &measured_room(&s)?)?;
    let controls = &preview.review()["trials"][0]["controls"];
    assert_eq!(controls.as_array().unwrap().len(), 2);
    assert_eq!(controls[0]["index"], 0);
    assert_eq!(controls[1]["index"], 10);
    Ok(())
}

#[test]
fn unmatched_or_malformed_cabinet_lists_still_block_scene_probes() -> Result<()> {
    let (mut s, xml) = paired_room()?;
    for (old, new) in [
        ("ROOM L LEVEL", "Other level"),
        (
            r#"name="Room metadata""#,
            r#"name="Room metadata" toggleStep="0""#,
        ),
        (r#"toggleStep="0""#, r#"toggleStep="1""#),
        (r#"toggleOff="""#, r#"toggleOff="2,""#),
        (r#"toggleOff="""#, r#"toggleOff="2""#),
        (
            r#"name="Room metadata""#,
            r#"name="Room metadata" toggleOff="""#,
        ),
        (
            r#"name="Room metadata""#,
            r#"name="Room metadata" toggleOn="02""#,
        ),
        (
            r#"name="Room metadata""#,
            r#"linkedSceneMode="" name="Room metadata""#,
        ),
    ] {
        s.target = synthetic_repo(&xml.replacen(old, new, 1));
        let book = measured_room(&s)?;
        assert!(room_preview(&s, &book).is_err(), "{new}");
    }
    Ok(())
}

#[test]
fn cabinet_scene_scope_follows_complete_v11_and_scene_readback() -> Result<()> {
    for id in [GENERATED, SWITCH_CAB, MODEL] {
        let (s, _) = sample(id)?;
        let preview = plan(&s, id)?;
        let mut shared = Cabinet::new(&s)?;
        shared.scalars = Some(id);
        let mut log = Archive::default();
        log.run(&mut shared)?;
        let book = log.replay(&s, s.catalog()?, preview.review())?;
        assert!(record(&s, id, &book, &mut Archive::default(), true).is_err());
        let book = verify(&s, id, book)?;
        let row = book.tone_models(Some(id))?["models"][0].clone();
        assert!(
            row["catalog_session"]["scene_numeric_keys"]
                .as_array()
                .unwrap()
                .contains(&json!("LEVEL [2] (dB)"))
        );
        assert!(
            row["catalog_session"]["scene_switch_keys"]
                .as_array()
                .unwrap()
                .contains(&json!("MIC BYPASS [8]"))
        );
        let base = crate::tone::Draft::parse(
            &serde_json::to_vec(&json!({
                "format":"rigzen.tone","version":1,"name":"Cab","blocks":{"R1C1":{"id":id}}
            }))?,
            &book,
        )?;
        for (k, v) in [
            ("LEVEL [2] (dB)", json!(-7)),
            ("LEVEL [10] (dB)", json!(1)),
            ("MIC BYPASS [8]", json!(1)),
            ("MIC BYPASS", json!(true)),
            ("GRID MODE [7]", json!(true)),
        ] {
            assert!(base.revise(&book, "R1C1", k, Some('A'), v).is_err());
        }
        let mut changed = base
            .revise(&book, "R1C1", "LEVEL [2] (dB)", Some('A'), json!(-4))?
            .revise(&book, "R1C1", "MIC BYPASS [8]", Some('B'), json!(true))?;
        if id == MODEL {
            changed = changed.revise(&book, "R1C1", "ROOM RIGHT", Some('A'), json!(true))?;
        }
        let run = crate::tone::catalog_session::rehearse(&book, &base, &changed)?;
        assert_eq!(run["revision_requests"], if id == MODEL { 8 } else { 6 });
        assert_eq!(run["repeat_requests"], 0);
    }
    Ok(())
}
