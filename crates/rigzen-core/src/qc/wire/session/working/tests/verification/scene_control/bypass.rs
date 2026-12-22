use super::*;
use crate::tone::Draft;
mod measured;

fn trial() -> Result<VerificationPlan> {
    VerificationPlan::scene_batch(start(false)?, 8, &[37], "bypass", Default::default())
}

fn shared() -> Result<VerificationPlan> {
    VerificationPlan::bypass_only(start(false)?, 8, &[37], Default::default())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Issue {
    None,
    Trailer,
    Expression,
    AlreadyAssigned,
    Nonuniform,
    AssignParameter,
    EditAllScenes,
    ChangeControl,
    WrongReversal,
    Uncertain,
}

struct BypassBoard(Receiver, Issue);

impl Transport for BypassBoard {
    fn receive(&mut self, wait: Duration) -> Result<Option<[u8; 129]>> {
        self.0.receive(wait)
    }

    fn send(&mut self, report: &[u8; 129]) -> Result<()> {
        let end = 3 + usize::from(report[1]) - 8;
        if u16::from_le_bytes([report[end], report[end + 1]]) != GRID {
            return self.0.send(report);
        }
        let raw = &report[3..end];
        let request = Request::decode(raw)?;
        assert_eq!(request.action, UPDATE);
        let body = &raw[request.encoded_len()..];
        if self.0.edits == 0 {
            self.0.send(report)?;
            let block = &mut self.0.grid.chains[2].models[0];
            let trailer = &mut block.params[2];
            trailer.expression = Some(0);
            trailer.expression_min = Some(0.);
            trailer.expression_max = Some(1.);
            trailer.param_values.fill(ParamValue::from_float(0.));
            block.bypass_expression.push(qc::preset::Expression {
                expression_max: Some(if self.1 == Issue::Expression { 0.5 } else { 1. }),
                ..Default::default()
            });
            let mask = &mut self.0.grid.bypass[2].columns[0];
            match self.1 {
                Issue::Trailer => trailer.param_values[7] = ParamValue::from_float(0.5),
                Issue::AlreadyAssigned => mask.scene_mode = Some(true),
                Issue::Nonuniform => mask.scenes[7].bypass = true,
                _ => {}
            }
            return Ok(());
        }
        self.0.edits += 1;
        let mask = &mut self.0.grid.bypass[2].columns[0];
        match self.0.edits {
            2 => {
                // R3C1, after the visible and hidden parameters and the trailer.
                assert_eq!(
                    body,
                    &[26, 14, 90, 12, 42, 8, 18, 4, 32, 1, 48, 3, 40, 0, 112, 2]
                );
                if self.1 == Issue::AssignParameter {
                    self.0.grid.chains[2].models[0].params[0].scene_mode = true;
                } else {
                    mask.scene_mode = Some(true);
                }
            }
            3 | 4 => {
                assert_eq!(mask.scene_mode, Some(true));
                let bypassed = self.0.edits == 3;
                if bypassed {
                    assert_eq!(
                        body,
                        &[26, 13, 146, 1, 10, 10, 6, 10, 2, 8, 1, 16, 0, 16, 2]
                    );
                } else {
                    assert_eq!(body, &[26, 11, 146, 1, 8, 10, 4, 10, 0, 16, 0, 16, 2]);
                }
                mask.scenes[0].bypass = bypassed;
                match self.1 {
                    Issue::Uncertain => anyhow::bail!("simulated loss after delivery"),
                    Issue::EditAllScenes => mask.scenes.fill(qc::preset::Flag { bypass: bypassed }),
                    Issue::WrongReversal if !bypassed => mask.scene_mode = Some(false),
                    Issue::ChangeControl => {
                        self.0.grid.chains[2].models[0].params[0].param_values[0] =
                            ParamValue::from_float(0.4)
                    }
                    _ => {}
                }
            }
            _ => panic!("unplanned bypass write"),
        }
        Ok(())
    }
}

fn board(issue: Issue) -> Result<BypassBoard> {
    Ok(BypassBoard(
        Receiver::new(Failure::NumericBypass, false)?,
        issue,
    ))
}

#[test]
fn separate_scene_bypass_proof_requires_shared_reversal_on_the_same_model_and_unit() -> Result<()> {
    let review = trial()?.review().clone();
    assert_eq!(review["version"], 4);
    assert_eq!(review["trials"][0]["controls"][0]["assignment_index"], 3);
    assert_eq!(review["grid_requests"], 4);
    assert_eq!(review["selection_requests"], 2);
    assert!(
        trial()?
            .approve(shared()?.review()["plan_id"].as_str().unwrap())
            .is_err()
    );
    for ids in [&[][..], &[37, 37], &[38], &[37, 38]] {
        assert!(
            VerificationPlan::scene_batch(start(false)?, 8, ids, "bypass", Default::default())
                .is_err()
        );
    }
    assert!(
        VerificationPlan::scene_batch(start(true)?, 8, &[37], "bypass", Default::default())
            .is_err()
    );
    let mut qc = board(Issue::None)?;
    let mut proof = Archive::default();
    let result = proof.record(&mut qc, trial()?)?;
    assert_eq!(result["verified"][0]["keys"], json!(["bypass"]));
    assert_eq!(result["other_scenes_preserved"], 7);
    assert_eq!(result["directory_unchanged"], true);
    assert_eq!(result["saved_preset_writes"], 0);
    assert_eq!(
        (qc.0.edits, qc.0.recalls, qc.0.position, qc.0.dirty),
        (4, 2, 7, false)
    );
    assert_eq!(qc.0.grid.encode_to_vec(), start(false)?.working_grid());

    let mut prior = Archive::default();
    prior.record(
        &mut Receiver::new(Failure::NumericBypass, false)?,
        shared()?,
    )?;
    let with_shared = |book| prior.load(book, start(false)?, shared()?.review());
    let with_scene = |book| proof.load(book, start(false)?, &review);
    let bytes = br#"{"format":"rigzen.tone","version":1,"name":"Test","blocks":{"R1C1":{"id":37,"bypass":{"H":true}}}}"#;
    for book in [
        catalog()?,
        with_shared(catalog()?)?,
        with_scene(catalog()?)?,
    ] {
        assert!(Draft::parse(bytes, &book).is_err());
        assert_eq!(
            book.tone_models(Some(37))?["models"][0]["catalog_session"]["scene_bypass"],
            false
        );
    }
    for book in [
        with_shared(with_scene(catalog()?)?)?,
        with_scene(with_shared(catalog()?)?)?,
    ] {
        let info = &book.tone_models(Some(37))?["models"][0];
        assert_eq!(info["catalog_session"]["scene_bypass"], true);
        assert_eq!(info["bypass"]["scenes"], true);
        assert_eq!(info["isolated_test"]["scene_bypass_verified"], true);
        assert_eq!(info["catalog_session"]["scene_numeric"], 0);
        assert_eq!(book.summary()["isolated_tests"]["scene_bypass_verified"], 1);
        assert!(book.scene_bypass_index(38).is_none());
        assert!(!book.scene_trial(37, 3));
        let draft = Draft::parse(bytes, &book)?;
        let yaml = draft.yaml()?;
        assert_eq!(Draft::parse(yaml.as_bytes(), &book)?.id()?, draft.id()?);
        assert!(Draft::parse(bytes, &qc::Catalog::load(&book.encode()?)?).is_err());
    }
    let mut foreign = catalog()?;
    foreign.add_observations(&foreign.target_sha()?, &digest(b"other"), BTreeMap::new())?;
    assert!(with_scene(foreign).is_err());
    Ok(())
}

#[test]
fn scene_bypass_halts_on_drift_or_uncertain_delivery_without_discard_or_retry() -> Result<()> {
    for (issue, writes) in [
        (Issue::Trailer, 1),
        (Issue::Expression, 1),
        (Issue::AlreadyAssigned, 1),
        (Issue::Nonuniform, 1),
        (Issue::AssignParameter, 2),
        (Issue::EditAllScenes, 3),
        (Issue::ChangeControl, 3),
        (Issue::Uncertain, 3),
        (Issue::WrongReversal, 4),
    ] {
        let mut qc = board(issue)?;
        let mut proof = Archive::default();
        assert!(proof.record(&mut qc, trial()?).is_err());
        assert_eq!((qc.0.edits, qc.0.recalls), (writes, 0));
        assert!(
            proof
                .load(catalog()?, start(false)?, trial()?.review())
                .is_err()
        );
    }
    Ok(())
}

#[test]
fn scene_bypass_replay_requires_every_grid_packet_and_clean_return() -> Result<()> {
    let mut proof = Archive::default();
    proof.record(&mut board(Issue::None)?, trial()?)?;
    let replay = |a: &Archive| a.load(catalog()?, start(false)?, trial()?.review());
    for n in proof.grids.keys() {
        let mut missing = proof.clone();
        missing.grids.remove(n);
        assert!(replay(&missing).is_err());
    }
    let mut altered = proof.clone();
    altered.rows[4]["request_sha256"] = digest(b"redirected").into();
    assert!(replay(&altered).is_err());
    let mut altered = proof.clone();
    let mut grid = Preset::decode(altered.grids[&7].as_slice())?;
    grid.bypass[2].columns[0].scenes[7].bypass = true;
    let bytes = grid.encode_to_vec();
    altered.rows[6]["sha256"] = digest(&bytes).into();
    altered.rows[7]["before"] = digest(&bytes).into();
    altered.grids.insert(7, bytes);
    assert!(replay(&altered).is_err());
    proof.rows.pop();
    assert!(replay(&proof).is_err());
    Ok(())
}

// A registered numeric cell with no reviewed scene bypass address. The
// synthetic plugin dependency is descriptive and never implies a license.
const GAIN: u32 = 16005;
const SHARED: &str = concat!(
    r#"<?xml version="1.0" ?><Models><Category id="16" name="Utility">"#,
    r#"<Model id="16005" name="Gain" plugin_id="7" sku="9">"#,
    r#"<Parameter defaultValue="0" max="12" min="-60" name="LEVEL" skew="3.8018" steps="500" type="float" units="dB"/>"#,
    r#"<Parameter defaultValue="0" max="1" min="-1" name="PAN" type="float" units=""/>"#,
    r#"<Parameter max="1" min="0" name="PHASE INVERT" stepNames="Normal,Inverted" steps="2" type="switch"/>"#,
    r#"</Model><Model id="37" name="Test"><Parameter defaultValue="0" max="12" min="-12" name="Level" skew="2" type="float" units="dB"/>"#,
    r#"<Parameter defaultValue="5" hidden="true" max="10" min="0" name="Hidden" type="float" units=""/></Model></Category></Models>"#
);

fn repository() -> Vec<u8> {
    qc::source::repository::tests::synthetic_repo(SHARED)
}

fn source() -> Result<VacantGrid> {
    VacantGrid::new(
        Observation {
            device: device(),
            observed_us: 1,
            position: 7,
            active_scene: 0,
            dirty: false,
        },
        buffer(0)?.encode_to_vec(),
        listing(),
        repository(),
    )
}

struct SharedBoard {
    qc: Receiver,
    initially_bypassed: bool,
}

impl SharedBoard {
    fn new(initially_bypassed: bool) -> Result<Self> {
        Ok(Self {
            qc: Receiver::new(Failure::NumericBypass, false)?,
            initially_bypassed,
        })
    }
}

impl Transport for SharedBoard {
    fn receive(&mut self, wait: Duration) -> Result<Option<[u8; 129]>> {
        self.qc.receive(wait)
    }

    fn send(&mut self, report: &[u8; 129]) -> Result<()> {
        let end = 3 + usize::from(report[1]) - 8;
        let cmd = u16::from_le_bytes([report[end], report[end + 1]]);
        if cmd != MODEL_REPO && (cmd != GRID || self.qc.edits != 0) {
            return self.qc.send(report);
        }
        let raw = &report[3..end];
        let request = Request::decode(raw)?;
        if cmd == MODEL_REPO {
            assert_eq!(request.action, READ);
            let mut reply = Request {
                action: UPDATE,
                id: request.id,
            }
            .encode_to_vec();
            reply.extend(bytes(26, &repository()));
            self.qc.bus.reply(cmd, reply);
            return Ok(());
        }
        let body = &raw[request.encoded_len()..];
        if body == [26, 11, 90, 9, 42, 5, 8, 133, 125, 40, 0, 112, 2] {
            assert_eq!(request.action, UPDATE);
            self.qc.edits += 1;
            self.qc.dirty = true;
            self.qc.grid.chains[2].models[0] = Block {
                hash: GAIN,
                params: [0.5, 0.5, 0., 0.]
                    .into_iter()
                    .map(|value| qc::preset::Param {
                        param_values: vec![ParamValue::from_float(value); 8],
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            };
        } else {
            self.qc.send(report)?;
        }
        let mask = &mut self.qc.grid.bypass[2].columns[0];
        mask.scene_mode = Some(false);
        mask.scenes = vec![
            qc::preset::Flag {
                bypass: self.initially_bypassed
            };
            8
        ];
        Ok(())
    }
}

fn shared_plan(id: u32) -> Result<VerificationPlan> {
    VerificationPlan::bypass_only(source()?, 8, &[id], Default::default())
}

#[test]
fn registered_shared_bypass_needs_a_reviewed_numeric_address_and_excludes_specials() -> Result<()> {
    use qc::source::repository::tests::{loader_catalog, structure_catalog, synthetic_repo};
    // PAN still has a buildable numeric probe but no registered shared
    // readback. LEVEL has a registered readback but no longer has a probe.
    let no_level = SHARED.replace(
        r#"defaultValue="0" max="12" min="-60""#,
        r#"max="12" min="-60""#,
    );
    let book = qc::Catalog::from_target(&synthetic_repo(&no_level))?;
    assert_eq!(book.trial(GAIN)?.probes.len(), 1);
    assert!(book.ordinary_bypass_trial(GAIN).is_err());
    let registered_scene = qc::Catalog::from_target(&structure_catalog())?;
    assert!(registered_scene.ordinary_bypass_trial(10).is_err());
    assert!(
        qc::Catalog::from_target(&loader_catalog())?
            .ordinary_bypass_trial(14000)
            .is_err()
    );
    for (id, category) in [(13002, 13), (27000, 27), (29001, 29)] {
        let xml = SHARED
            .replace(r#"id="16""#, &format!(r#"id="{category}""#))
            .replace(r#"id="37""#, &format!(r#"id="{id}""#));
        assert!(
            qc::Catalog::from_target(&synthetic_repo(&xml))?
                .ordinary_bypass_trial(id)
                .is_err()
        );
    }
    Ok(())
}

#[test]
fn registered_shared_bypass_checks_both_grids_and_never_grants_scene_scope() -> Result<()> {
    let book = || qc::Catalog::from_target(&repository());
    let plan = shared_plan(GAIN)?;
    let review = plan.review().clone();
    assert_eq!(review["version"], 9);
    assert_eq!(review["plugin_models"], 1);
    assert_eq!(review["max_parameter_writes"], 0);
    assert_eq!(review["max_bypass_writes"], 2);
    assert_eq!(review["trial"]["probes"], json!([]));
    assert!(book()?.ordinary_bypass_trial(GAIN)?.bypass_index().is_err());
    assert!(book()?.ordinary_bypass_trial(37)?.bypass_index().is_ok());
    assert!(
        VerificationPlan::scene_batch(source()?, 8, &[37, GAIN], "bypass", Default::default())
            .is_err()
    );
    let mut board = SharedBoard::new(false)?;
    let mut archive = Archive::default();
    let result = archive.record(&mut board, plan)?;
    assert_eq!(result["shared_bypass_verified"], 1);
    assert_eq!((board.qc.edits, board.qc.recalls), (3, 2));
    let replay = |a: &Archive| a.load(book()?, source()?, &review);
    let observed = replay(&archive)?;
    let info = &observed.tone_models(Some(GAIN))?["models"][0];
    assert_eq!(info["isolated_test"]["shared_bypass_verified"], true);
    assert_eq!(info["isolated_test"]["shared_controls"], 0);
    assert_eq!(info["catalog_session"]["shared_bypass"], true);
    assert_eq!(info["catalog_session"]["scene_bypass"], false);
    assert!(observed.scene_bypass_index(GAIN).is_none());
    assert_eq!(
        book()?.tone_models(Some(GAIN))?["models"][0]["catalog_session"]["shared_bypass"],
        false
    );
    for n in [5, 7] {
        let mut broken = archive.clone();
        broken.grids.remove(&n);
        assert!(replay(&broken).is_err());
    }
    let mut fake_scene = trial()?.review().clone();
    fake_scene["model_ids"] = json!([GAIN]);
    assert!(archive.load(observed, source()?, &fake_scene).is_err());
    archive.rows.pop();
    assert!(replay(&archive).is_err());

    let mut drift = SharedBoard::new(false)?;
    drift.qc.fault = Failure::BypassDrift;
    let mut stopped = Archive::default();
    assert!(stopped.record(&mut drift, shared_plan(GAIN)?).is_err());
    assert_eq!((drift.qc.edits, drift.qc.recalls), (2, 0));
    assert!(replay(&stopped).is_err());
    Ok(())
}

#[test]
fn new_shared_trials_stop_after_a_bypassed_insertion_but_legacy_generated_grids_replay()
-> Result<()> {
    for id in [37, GAIN] {
        let mut board = SharedBoard::new(true)?;
        let mut archive = Archive::default();
        assert!(archive.record(&mut board, shared_plan(id)?).is_err());
        assert_eq!((board.qc.edits, board.qc.recalls), (1, 0));
        assert!(archive.rows.iter().all(|r| r["intent"] != "bypass"));

        // Historical generated v9 journals could start with all eight flags
        // set. Construct that exact inverse pair without sending any edits.
        let plan = shared_plan(id)?;
        let review = plan.review().clone();
        let mut old = Archive::default();
        old.record(&mut SharedBoard::new(false)?, plan)?;
        let update = |old: &mut Archive, n, source: usize| {
            let bytes = old.grids[&source].clone();
            let hash = digest(&bytes);
            old.grids.insert(n, bytes);
            old.rows[n - 1]["sha256"] = hash.clone().into();
            hash
        };
        let on = update(&mut old, 3, 5);
        let off = update(&mut old, 5, 7);
        update(&mut old, 7, 3);
        old.rows[3]["value"] = false.into();
        old.rows[3]["before"] = on.clone().into();
        old.rows[5]["value"] = true.into();
        old.rows[5]["before"] = off.into();
        old.rows[7]["initial"] = true.into();
        old.rows[7]["restored_sha256"] = on.clone().into();
        old.rows[9]["from_sha256"] = on.clone().into();
        old.rows.last_mut().unwrap()["models"][0]["insertion_sha256"] = on.into();
        let replay = old.load(qc::Catalog::from_target(&repository())?, source()?, &review);
        assert_eq!(replay.is_ok(), id == 37);
    }
    Ok(())
}
