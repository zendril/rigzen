//! One fully synthetic path from a checked recall to a new save and home.
//! Reuse the ordinary import receiver and PC transport, including faults.
use super::*;
use crate::h90::install::{LiveChange, LiveRequest, LiveTone};

const EDIT: u8 = 42;
const DEST: u8 = 41;
const MIX: [u32; 3] = [0, 6, 0];
const SIZE: [u32; 3] = [0, 6, 2];

fn marked(store: &Playlist, changes: &[([u32; 3], f32)]) -> Result<Vec<u8>> {
    builder::working_recall(
        &store.list,
        store.entries.values().map(|e| (&e.ids, e.name.as_str())),
        &store.entries[&EDIT].raw,
        EDIT,
        Some(1),
        changes,
        |_| {},
    )
}

fn open() -> Result<(Library, LiveSession, Playlist)> {
    let (base, library) = fixture()?;
    let mut source: Value = crate::source::change_document(SOURCE)?;
    source["routing"] = json!("series");
    source["b"]["settings"] = json!({"input_gain_db":-2.3});
    source["b"]["controls"] = json!({"Mod Level":6.8});
    let bytes = serde_json::to_vec(&source)?;
    let draft = NativeLibrary::new(&library)?.compile(&bytes, None)?;
    let initial = LibraryCreation::prepare(&base, &library, &bytes, EDIT, None)?;
    let id = initial.preview()["create_id"].as_str().unwrap().to_owned();
    let mut pedal = Probe::new(base.clone(), EDIT, "ok");
    initial.authorize(&id, true, true)?.deliver(&mut pedal)?;
    let (store, _, _) = observation(&pedal.sim.state, 99, &[])?;
    let (selected, raw, _) = observation(&store, EDIT, &[])?;
    let selection = draft.library_selection(&store, EDIT)?;
    let id = selection.preview()["selection_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut recall = Selector::new(&store, &selected);
    recall.send(selection, &id)?;
    let clean = WorkingObservation::test_capture(&store, raw)?.0;
    Ok((library, draft.live_session(&recall.log, clean)?, selected))
}

fn edited() -> Result<(Library, LiveSession, LiveTone, Playlist)> {
    let (library, mut session, selected) = open()?;
    let request = LiveRequest::Change {
        changes: vec![
            LiveChange {
                side: 'A',
                control: "Mix".into(),
                value: 31.,
            },
            LiveChange {
                side: 'A',
                control: "Size".into(),
                value: 37.,
            },
        ],
    };
    let mut revision = session.plan(&request)?;
    let mut changes = vec![];
    for (at, key, value) in [(MIX, "mmix", 31), (SIZE, "size", 37)] {
        changes.push((at, f32::from(value)));
        let events =
            builder::knob_events(&selected.entries[&EDIT].ids.program, EDIT, at, key, value);
        revision.observe(&events, &marked(&selected, &changes)?, None)?;
    }
    let (obs, state) = WorkingObservation::test_capture(&selected, marked(&selected, &changes)?)?;
    revision.finish(&mut session, obs)?;
    let tone = LiveTone::parse(session.tone()?["yaml"].as_str().unwrap().as_bytes())?;
    assert!(session.plan(&session.tone_request(&tone)?)?.is_empty());
    Ok((library, session, tone, state))
}

#[test]
fn inventory_separates_independent_bindings_from_example_actions() -> Result<()> {
    use crate::inventory::{Builder, Query};
    let (library, clean, _) = open()?;
    let mut builder = Builder::new(None)?;
    // Only the checked authoring library is needed for declarations.
    // No exercised selection or verified playback feeds this inventory.
    builder.authoring_library(&clean, &library, &library)?;
    let result = builder.finish()?;
    let header = result.summary();
    assert_eq!(header["h90"]["examples"], 0);
    assert_eq!(header["kinds"]["h90_assignment_binding"], 11);
    assert!(header["kinds"]["h90_assignment"].as_u64().unwrap() > 0);
    let rows = result.query(Query {
        kind: Some("h90_assignment_binding"),
        ..Default::default()
    })?;
    for row in rows["rows"].as_array().unwrap() {
        assert_eq!(row["stages"]["author"], "partial");
        for stage in ["live", "reverse", "save", "recall"] {
            assert_eq!(row["stages"][stage], "unverified");
        }
        let info = &row["evidence"];
        assert_eq!(info["requires_matching_layout"], true);
        assert_eq!(info["file_only"], true);
        assert_eq!(info["working_write"], false);
        assert_eq!(info["normalized_endpoints"], json!([0, 1]));
        assert!(info.get("current").is_none() && info.get("example").is_none());
        assert!(
            !header["queue"]
                .to_string()
                .contains(row["id"].as_str().unwrap())
        );
    }
    let midi = result.query(Query {
        kind: Some("h90_assignment_binding"),
        search: Some("midi_cc"),
        ..Default::default()
    })?;
    assert_eq!(midi["matches"], 3);
    for row in midi["rows"].as_array().unwrap() {
        assert_eq!(row["control"], "Mix");
        assert_eq!(row["evidence"]["side"], "A");
        assert_eq!(row["evidence"]["allowed_cc"], json!([20, 21]));
    }
    Ok(())
}

#[test]
fn inventory_needs_the_original_or_exact_restoration() -> Result<()> {
    let (mut initial, clean, _) = open()?;
    assert!(clean.inventory_pair().is_ok());
    let key = clean.inventory_id(&initial)?;
    initial.count.push(0);
    assert_ne!(key, clean.inventory_id(&initial)?);
    let (library, changed, _, _) = edited()?;
    let mut builder = crate::inventory::Builder::new(None)?;
    assert!(builder.add_h90(&changed, &library).is_err());
    assert!(builder.finish()?.summary()["h90"].is_null());
    Ok(())
}

#[test]
fn both_sides_get_a_checked_test_revision_without_any_save_permission() -> Result<()> {
    let (mut library, session, _) = open()?;
    let before = session.controls()?;
    let report = session.controls_with_saving(&library)?;
    let coverage = &report["save_coverage"];
    assert_eq!(report["save_projection"]["status"], "unchanged");
    assert_eq!(coverage["hardware_verified"], false);
    assert_eq!(coverage["recall_verified"], false);
    assert_eq!(coverage["saves"], 0);
    assert_eq!(coverage["test_sides"]["A"]["basis"], "knobs");
    assert_eq!(coverage["test_sides"]["B"]["basis"], "knobs");
    assert_eq!(coverage["knobs"]["checked"], before["knobs"]["editable"]);
    let request = LiveRequest::parse(&serde_json::to_vec(&coverage["test_revision"])?)?;
    assert_eq!(
        serde_json::to_value(session.save_trial(&library)?)?,
        coverage["test_revision"]
    );
    let LiveRequest::Change { changes } = &request else {
        anyhow::bail!("expected an ordinary working change");
    };
    let controls = report["controls"].as_array().unwrap();
    for (side, control, draft) in [('A', "Mix", "Mix"), ('B', "Low Damp", "Low Damping")] {
        let row = controls
            .iter()
            .find(|row| row["side"] == side.to_string() && row["control"] == control)
            .unwrap();
        assert_eq!(row["draft_control"], draft);
        assert_eq!(row["save_probe"], "native_roundtrip");
        assert!(changes.iter().any(|c| c.side == side
            && c.control == control
            && c.value as f32 == row["probe"].as_f64().unwrap() as f32));
    }
    let planned = session.plan(&request)?;
    assert_eq!(planned.len(), changes.len());
    let preview = planned.preview_with_saving(&session, &library)?;
    assert_eq!(preview["save_projection"]["status"], "native_roundtrip");
    assert_eq!(preview["save_projection"]["net_changes"], changes.len());
    assert_eq!(preview["saves"], 0);
    assert!(preview.get("save_id").is_none());
    assert_eq!(preview["edit_id"], planned.review()["edit_id"]);
    assert!(planned.review().get("save_projection").is_none());
    assert_eq!(session.controls()?, before);
    let original = LiveTone::parse(session.tone()?["yaml"].as_str().unwrap().as_bytes())?;
    assert!(
        session
            .prepare_save(&original, &library, "New", DEST, None)
            .is_err()
    );
    library.programs.remove(&2);
    assert!(session.controls_with_saving(&library).is_err());
    assert!(planned.preview_with_saving(&session, &library).is_err());
    Ok(())
}

#[test]
fn projections_include_earlier_edits_and_drop_exact_reversions() -> Result<()> {
    let (library, session, accepted, _) = edited()?;
    let report = session.controls_with_saving(&library)?;
    assert!(report["save_coverage"]["test_revision"].is_null());
    assert_eq!(
        report["save_projection"],
        json!({"status":"native_roundtrip","net_changes":2})
    );
    assert!(session.save_trial(&library).is_err());
    let unchanged = session.plan(&session.tone_request(&accepted)?)?;
    assert!(unchanged.is_empty());
    assert_eq!(
        unchanged.preview_with_saving(&session, &library)?["save_projection"],
        json!({"status":"native_roundtrip","net_changes":2})
    );
    let (_, clean, _) = open()?;
    assert!(unchanged.preview_with_saving(&clean, &library).is_err());
    let mut earlier = session.tone()?["definition"].clone();
    for n in [1, 0] {
        earlier["settings"].as_array_mut().unwrap().pop();
        let tone = LiveTone::parse(&serde_json::to_vec(&earlier)?)?;
        let preview = session
            .plan(&session.tone_request(&tone)?)?
            .preview_with_saving(&session, &library)?;
        assert_eq!(preview["save_projection"]["net_changes"], n);
        assert_eq!(
            preview["save_projection"]["status"],
            if n == 0 {
                "unchanged"
            } else {
                "native_roundtrip"
            }
        );
    }
    Ok(())
}

#[test]
fn unrelated_hand_edit_blocks_an_accepted_revision_until_exact_manual_return() -> Result<()> {
    let (library, mut session, accepted, state) = edited()?;
    let first = session.prepare_save(&accepted, &library, "Keep", DEST, None)?;
    let previous = first.preview()["save_id"].clone();
    let candidate = first.candidate().to_vec();
    let observe = |changes: &[([u32; 3], f32)]| {
        WorkingObservation::test_capture(&state, marked(&state, changes)?).map(|(read, _)| read)
    };
    let approved = [(MIX, 31.), (SIZE, 37.)];
    // The synthetic Spring displays 7 for its original 6.8. A manual move
    // to exactly 7 still changes the scalar and its position.
    for level in [34., 7.] {
        let changes = [approved[0], approved[1], ([1, 6, 5], level)];
        let report = session.refresh(observe(&changes)?)?;
        let control = &report["manual_controls"][0];
        assert_eq!(control["side"], "B");
        assert_eq!(control["control"], "Mod Level");
        assert_eq!(control["approved"], json!(6.8_f32));
        assert_eq!(control["current"], json!(level));
        let exported = LiveTone::parse(session.tone()?["yaml"].as_str().unwrap().as_bytes())?;
        for tone in [&accepted, &exported] {
            let repeat = session.plan(&session.tone_request(tone)?)?;
            assert!(repeat.is_empty());
            assert_eq!(
                repeat.preview_with_saving(&session, &library)?["save_projection"]["status"],
                "manual_change"
            );
            assert!(
                session
                    .prepare_save(tone, &library, "Keep", DEST, None)
                    .is_err()
            );
        }
    }
    let release = session.refresh(observe(&approved)?)?;
    assert_eq!(release["manual_controls"], json!([]));
    let next = session.prepare_save(&accepted, &library, "Keep", DEST, Some(candidate))?;
    assert_ne!(next.preview()["save_id"], previous);
    assert_eq!(
        next.preview()["live"]["changes"].as_array().unwrap().len(),
        2
    );
    assert!(
        next.authorize_save(previous.as_str().unwrap(), true, true)
            .is_err()
    );
    Ok(())
}

#[test]
fn spring_b_low_damping_uses_its_saved_field_and_preserves_fractional_gain() -> Result<()> {
    use crate::h90::source::PropertyValue;
    let (library, mut session, selected) = open()?;
    let at = [1, 6, 6];
    let request = LiveRequest::Change {
        changes: vec![LiveChange {
            side: 'B',
            control: "Low Damp".into(),
            value: 27.,
        }],
    };
    let mut revision = session.plan(&request)?;
    let events = builder::knob_events(&selected.entries[&EDIT].ids.program, EDIT, at, "ldmp", 27);
    let snapshot = marked(&selected, &[(at, 27.)])?;
    revision.observe(&events, &snapshot, None)?;
    let (after, _) = WorkingObservation::test_capture(&selected, snapshot)?;
    revision.finish(&mut session, after)?;
    let tone = LiveTone::parse(session.tone()?["yaml"].as_str().unwrap().as_bytes())?;
    let mut save = session.prepare_save(&tone, &library, "Keep", DEST, None)?;
    let change = &save.preview()["live"]["changes"][0];
    assert_eq!(change["side"], "B");
    assert_eq!(change["saved_field"], "ldmp");
    assert_eq!(
        save.preview()["saved_tone"]["definition"]["b"]["controls"]["Low Damping"],
        27.
    );
    let decoded = crate::h90::parse_native(save.candidate())?;
    assert_eq!(decoded.algorithm_data[&'B']["ldmp"].as_f64(), Some(27.));
    let spring = builder::Effect::read(&decoded, 1)?;
    let PropertyValue::Float(gain) = spring.properties[&0].scalar else {
        anyhow::bail!("expected a floating B input gain");
    };
    assert_eq!(gain.to_bits(), (-2.3_f32).to_bits());
    assert_eq!(save.simulate()?["device_writes"], 0);
    save.draft.program.effects[1]
        .properties
        .get_mut(&0)
        .unwrap()
        .scalar = PropertyValue::Float(gain.next_up());
    assert!(session.save_evidence(save.target, &save.draft).is_err());
    Ok(())
}

#[test]
fn only_the_exact_complete_accepted_definition_can_stage_a_new_init() -> Result<()> {
    let (library, mut session, clean) = open()?;
    let tone = LiveTone::parse(session.tone()?["yaml"].as_str().unwrap().as_bytes())?;
    assert!(
        session
            .prepare_save(&tone, &library, "New", DEST, None)
            .is_err()
    );
    let observed = WorkingObservation::test_capture(&clean, marked(&clean, &[(MIX, 31.)])?)?.0;
    session.refresh(observed)?;
    let manual = LiveTone::parse(session.tone()?["yaml"].as_str().unwrap().as_bytes())?;
    assert!(
        session
            .prepare_save(&manual, &library, "New", DEST, None)
            .is_err()
    );

    let (library, session, accepted, state) = edited()?;
    assert!(
        session
            .prepare_save(&tone, &library, "New", DEST, None)
            .is_err()
    );
    assert!(LibraryCreation::prepare(&state, &library, SOURCE, DEST, None).is_err());
    for (name, slot) in [
        ("New", EDIT),
        ("New", 99),
        ("New", 0),
        ("New", 100),
        ("New pair", DEST),
        ("INIT Program", DEST),
        ("", DEST),
    ] {
        assert!(
            session
                .prepare_save(&accepted, &library, name, slot, None)
                .is_err()
        );
    }
    let review = session.prepare_save(&accepted, &library, "Keep", DEST, None)?;
    let data = review.preview();
    assert_eq!(data["live"]["changes"].as_array().unwrap().len(), 2);
    assert_eq!(data["live"]["matching_revision_writes"], 0);
    assert_eq!(data["live"]["unrelated_fields_preserved"], true);
    assert_eq!(
        data["saved_tone"]["definition"]["a"]["controls"]["Mix"],
        31.
    );
    let mut doc = session.tone()?["definition"].clone();
    let json = LiveTone::parse(&serde_json::to_vec(&doc)?)?;
    let reopen = |tone: &LiveTone| {
        session.prepare_save(
            tone,
            &library,
            "Keep",
            DEST,
            Some(review.candidate().to_vec()),
        )
    };
    assert_eq!(reopen(&json)?.preview(), data);
    doc["settings"][0]["value"] = 42.into();
    let wrong = LiveTone::parse(&serde_json::to_vec(&doc)?)?;
    assert!(reopen(&wrong).is_err());
    let id = data["save_id"].as_str().unwrap();
    assert!(reopen(&json)?.authorize(id, true, true).is_err());
    assert!(reopen(&json)?.authorize_save(id, false, true).is_err());
    assert!(reopen(&json)?.authorize_save(id, true, false).is_err());
    assert!(
        reopen(&json)?
            .authorize_save("edit-id", true, true)
            .is_err()
    );
    let mut corrupt = review.candidate().to_vec();
    corrupt[0] ^= 1;
    assert!(
        session
            .prepare_save(&accepted, &library, "Keep", DEST, Some(corrupt))
            .is_err()
    );
    let mut changed = reopen(&json)?;
    changed.draft.program.routing = "parallel".into();
    assert!(
        session
            .save_evidence(changed.target, &changed.draft)
            .is_err()
    );
    let simulated = review.simulate()?;
    assert_eq!(simulated["saved_readback_verified"], false);
    assert_eq!(simulated["device_writes"], 0);
    Ok(())
}

#[test]
fn drift_and_journal_faults_stop_the_import_without_retry() -> Result<()> {
    let (library, session, tone, state) = edited()?;
    let review = session.prepare_save(&tone, &library, "Keep", DEST, None)?;
    let id = review.preview()["save_id"].as_str().unwrap();
    for (fault, sent) in [
        ("stale", 0),
        ("race", 0),
        ("journal", 0),
        ("lost", 1),
        ("invalid", 1),
        ("working", 1),
        ("unrelated", 1),
        ("unsaved", 1),
        ("lost_read", 1),
    ] {
        let mut pedal = Probe::new(state.clone(), DEST, fault);
        let plan = session.prepare_save(
            &tone,
            &library,
            "Keep",
            DEST,
            Some(review.candidate().to_vec()),
        )?;
        assert!(
            plan.authorize_save(id, true, true)?
                .deliver(&mut pedal)
                .is_err(),
            "{fault}"
        );
        assert_eq!(pedal.submissions, sent, "{fault}");
    }
    Ok(())
}

#[test]
fn compare_clean_recalls_without_replacing_a_failed_saved_edit() -> Result<()> {
    use crate::h90::install::RecordedRecall;

    let (library, session, tone, state) = edited()?;
    let review = session.prepare_save(&tone, &library, "Keep", DEST, None)?;
    let plan = session.prepare_save(
        &tone,
        &library,
        "Keep",
        DEST,
        Some(review.candidate().to_vec()),
    )?;
    let mut pedal = Probe::new(state.clone(), DEST, "ok");
    plan.authorize_save(review.preview()["save_id"].as_str().unwrap(), true, true)?
        .deliver(&mut pedal)?;
    let after = &pedal.sim.state;
    let saved = review.saved_live(&state, &pedal.intent, after.clone(), &pedal.response)?;
    let capture =
        |before: &Playlist, plan: Selection<'_>, changes: &[([u32; 3], f32)]| -> Result<_> {
            let (after, snapshot, events) = observation(before, DEST, changes)?;
            Ok(RecordedRecall {
                log: RecallObservation {
                    before: before.clone(),
                    after,
                    intent: serde_json::to_vec_pretty(plan.preview())?,
                },
                read: WorkingObservation::test_capture(before, snapshot.clone())?.0,
                snapshot,
                events,
            })
        };
    let bad = [(MIX, 31.0_f32.next_up())];
    let first = capture(after, saved.recall()?, &bad)?;
    let diagnostic = saved.diagnose_recall(&first)?;
    assert_eq!(diagnostic["recall_verified"], false);
    assert_eq!(diagnostic["device_writes"], 0);
    let single = &diagnostic["recall_comparison"];
    assert_eq!(single["automatic_retry"], false);
    assert_eq!(single["properties"][0]["pattern"], "single");
    assert_eq!(single["properties"][0]["adjacent_float"], json!([true]));
    assert_eq!(single["reads"].as_array().unwrap().len(), 1);
    assert!(single.get("alternate_audition").is_none());
    let (home, _, _) = observation(after, 99, &[])?;
    let later = |changes: &[([u32; 3], f32)]| {
        capture(&home, review.draft.library_selection(&home, DEST)?, changes)
    };
    let compare = |reads: Vec<_>| saved.compare_recalls(&review.draft, &library, &first, reads);
    assert!(compare(vec![]).is_err());
    let repeated = compare(vec![later(&bad)])?;
    assert_eq!(repeated["recall_verified"], false);
    assert_eq!(repeated["auditioned_controls_match"], false);
    assert_eq!(repeated["edited_targets_match"], false);
    assert_eq!(repeated["device_writes"], 0);
    assert!(repeated.get("verified_changes").is_none());
    let report = &repeated["recall_comparison"];
    let scalar = &report["properties"][0];
    assert_eq!(scalar["pattern"], "repeated");
    assert_eq!(scalar["auditioned"], 31.);
    assert_eq!(scalar["adjacent_float"], json!([true, true]));
    assert_eq!(scalar["observed"], json!([bad[0].1, bad[0].1]));
    assert_eq!(
        report["reads"][0]["recall_differences"],
        repeated["recall_differences"]
    );
    let proposal = &report["alternate_audition"];
    assert_eq!(proposal["leave_original"][0]["control"], "Mix");
    assert_eq!(
        proposal["settings"],
        json!([{"side":"A","control":"Size","value":37.}])
    );
    assert_eq!(proposal["save_projection"]["status"], "native_roundtrip");
    assert_eq!(proposal["recall_verified"], false);
    assert_eq!(proposal["auditioned"], false);
    let intermittent = compare(vec![later(&[]), later(&bad)])?;
    let report = &intermittent["recall_comparison"];
    assert_eq!(report["properties"][0]["pattern"], "intermittent");
    assert_eq!(report["reads"][1]["auditioned_controls_match"], true);
    assert_eq!(report["reads"][1]["edited_targets_match"], true);
    assert!(report["alternate_audition"].is_null());
    assert_eq!(intermittent["recall_verified"], false);
    let variable = compare(vec![later(&[(MIX, 32.), (SIZE, 40.)])])?;
    let props = variable["recall_comparison"]["properties"]
        .as_array()
        .unwrap();
    assert_eq!(props[0]["pattern"], "variable");
    assert!(
        props
            .iter()
            .any(|p| p["address"] == json!(SIZE) && p["pattern"] == "later_only")
    );
    assert!(variable["recall_comparison"]["alternate_audition"].is_null());
    assert!(compare(vec![later(&[]), later(&[])]).is_err());
    let mut wrong = later(&bad)?;
    wrong.events.clear();
    assert!(compare(vec![Ok(wrong)]).is_err());
    let mut wrong = later(&bad)?;
    wrong.log.intent = first.log.intent.clone();
    assert!(compare(vec![Ok(wrong)]).is_err());
    let mut wrong = later(&bad)?;
    wrong
        .log
        .before
        .entries
        .insert(DEST, home.entries[&EDIT].clone());
    assert!(compare(vec![Ok(wrong)]).is_err());
    let mut wrong = later(&bad)?;
    wrong
        .log
        .after
        .entries
        .insert(1, home.entries[&EDIT].clone());
    assert!(compare(vec![Ok(wrong)]).is_err());
    let mut wrong = later(&bad)?;
    wrong.read = later(&[])?.read;
    assert!(compare(vec![Ok(wrong)]).is_err());
    let exact = capture(after, saved.recall()?, &[])?;
    assert!(
        saved
            .compare_recalls(&review.draft, &library, &exact, [later(&bad)])
            .is_err()
    );
    assert!(
        saved
            .recalled(&first.log, &first.read, &first.snapshot, &first.events)
            .is_err()
    );
    Ok(())
}

#[test]
fn saved_readback_marked_departure_verified_recall_and_separate_home() -> Result<()> {
    let (library, session, tone, state) = edited()?;
    let review = session.prepare_save(&tone, &library, "Keep", DEST, None)?;
    let id = review.preview()["save_id"].as_str().unwrap();
    let plan = session.prepare_save(
        &tone,
        &library,
        "Keep",
        DEST,
        Some(review.candidate().to_vec()),
    )?;
    let mut pedal = Probe::new(state.clone(), DEST, "ok");
    let receipt = plan.authorize_save(id, true, true)?.deliver(&mut pedal)?;
    assert_eq!(pedal.submissions, 1);
    assert_eq!(receipt["saved_readback_verified"], true);
    assert_eq!(receipt["other_slots_unchanged"], 98);
    assert_eq!(receipt["working_edit_preserved"], true);
    assert_eq!(receipt["recall_verified"], false);
    let after = &pedal.sim.state;
    let verify =
        |after: &Playlist| review.saved_live(&state, &pedal.intent, after.clone(), &pedal.response);
    assert!(
        review
            .saved_live(&state, b"", after.clone(), &pedal.response)
            .is_err()
    );
    assert!(
        review
            .saved_live(&state, &pedal.intent, after.clone(), b"")
            .is_err()
    );
    let mut dirty_lost = after.clone();
    dirty_lost.edit_marker = None;
    assert!(verify(&dirty_lost).is_err());
    let saved = verify(after)?;
    assert_eq!(saved.receipt(), &receipt);
    let first = saved.recall()?;
    let key = first.preview()["selection_id"].as_str().unwrap();
    assert_ne!(id, key);
    assert!(first.preview()["requires_leave_saved_edit"] == true);
    let (selected, snapshot, events) = observation(after, DEST, &[])?;
    let read = WorkingObservation::test_capture(after, snapshot.clone())?.0;
    let mut transport = Selector::new(after, &selected);
    assert!(transport.send(saved.recall()?, key).is_err());
    for (id, muted, leave, map) in [
        (id, true, true, true),
        (key, false, true, true),
        (key, true, false, true),
        (key, true, true, false),
    ] {
        assert!(
            saved
                .recall()?
                .leave_saved_edit(id, muted, leave, map, |p| p.deliver(&mut transport))
                .is_err()
        );
    }
    assert!(transport.sent.is_empty());
    transport.check.working_sha256 = digest(b"manual change after review");
    assert!(
        saved
            .recall()?
            .leave_saved_edit(key, true, true, true, |p| p.deliver(&mut transport))
            .is_err()
    );
    assert!(transport.sent.is_empty());
    let mut transport = Selector::new(after, &selected);
    let mut delivered = saved
        .recall()?
        .leave_saved_edit(key, true, true, true, |p| p.deliver(&mut transport))?;
    assert_eq!(transport.sent, [[0xc0, DEST - 1]]);
    let log = &transport.log;
    delivered["feedback"] = selected.check_library_events(DEST, &snapshot, &events)?;
    assert_eq!(
        log.selection_receipt(DEST, Some((&snapshot, &events)))?,
        delivered
    );
    assert!(saved.recalled(log, &read, &snapshot, b"").is_err());
    assert!(
        saved
            .inspect_recall(log, &read, &snapshot, &events)
            .is_err()
    );
    let (proof, back) = saved.recalled(log, &read, &snapshot, &events)?;
    assert_eq!(proof["auditioned_controls_match"], true);
    assert_eq!(proof["recall_verified"], true);
    assert_eq!(proof["saved_positions_compared"], 99);
    assert_eq!(back.preview()["slot"], 99);
    assert_eq!(back.preview()["return_from_selection"], key);
    for slip in [[(MIX, 32.)], [([1, 6, 0], 62.)]] {
        let (changed, raw, event) = observation(after, DEST, &slip)?;
        let wrong = WorkingObservation::test_capture(after, raw.clone())?.0;
        let mut bad = log.clone();
        bad.after = changed;
        assert!(saved.recalled(&bad, &wrong, &raw, &event).is_err());
        assert!(saved.inspect_recall(&bad, &wrong, &raw, b"").is_err());
        assert!(saved.inspect_recall(&bad, &read, &raw, &event).is_err());
        let (inspection, home) = saved.inspect_recall(&bad, &wrong, &raw, &event)?;
        assert_eq!(inspection["recall_verified"], false);
        assert_eq!(inspection["auditioned_controls_match"], false);
        assert_eq!(inspection["edited_targets_match"], slip[0].0 != MIX);
        assert_eq!(
            inspection["recall_differences"][0]["address"],
            json!(slip[0].0)
        );
        assert!(inspection.get("verified_changes").is_none());
        assert_eq!(home.preview()["slot"], 99);
        assert_eq!(home.preview()["library_save"]["recall_verified"], false);
        assert_eq!(
            home.preview()["library_save"]["recall_differences"],
            inspection["recall_differences"]
        );
        assert_ne!(
            home.preview()["selection_id"],
            back.preview()["selection_id"]
        );
        let mut protected = Selector::new(&bad.after, &selected);
        assert!(
            protected
                .send(home, back.preview()["selection_id"].as_str().unwrap())
                .is_err()
        );
        assert!(protected.sent.is_empty());
    }
    let (home, original, notifications) = observation(after, 99, &[])?;
    let mut returning = Selector::new(&selected, &home);
    let return_id = back.preview()["selection_id"].as_str().unwrap();
    assert_ne!(return_id, key);
    let (_, next) = saved.recalled(log, &read, &snapshot, &events)?;
    let mut returned = returning.send(next, return_id)?;
    assert_eq!(returning.sent, [[0xc0, 98]]);
    returned["feedback"] = home.check_recall_events(99, &original, &notifications)?;
    assert_eq!(
        returning
            .log
            .selection_receipt(99, Some((&original, &notifications)))?,
        returned
    );
    assert_eq!(back.verify(&returning.log)?["saved_positions_compared"], 99);
    Ok(())
}
