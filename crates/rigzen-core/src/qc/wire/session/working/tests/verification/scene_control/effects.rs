//! Synthetic hidden dynamics and a two-channel SYNC group. Decode each
//! request independently so a stray meter or timing write fails the test.
use super::*;
use crate::qc::source::repository::tests::synthetic_repo;
const FX: u32 = 6001;
const GROUP: u32 = 6014;
const PARENT: u32 = 6004;
const MODE: u32 = 6026;
const LINK: u32 = 16016;
const SELECTOR: u32 = 18013;
const FIXED: u32 = 7025;
const PAIRS: [(u32, u32); 7] = [
    (0x3eae_bc16, 0x3e66_9058),
    (0, 0x3f00_0000),
    (0x3f3e_d61c, 0x3f22_e8ba),
    (0x3e80_42c7, 0x3e28_bafd),
    (0x3ede_a903, 0x3ea3_c05b),
    (0x3e21_af28, 0x3e86_bca2),
    (0x3f4c_cccd, 0x3f19_999a),
];

fn fixture(id: u32) -> String {
    if id == LINK {
        return concat!(
            r#"<?xml version="1.0" ?><Models><Category id="16" name="Synthetic"><Model id="16016" name="Test">"#,
            r#"<Parameter hidden="true" name="Unused" type="float"/>"#,
            r#"<Parameter defaultValue="0" max="2" min="0" name="Ø ADJUST" stepNames="Bypass,90°,180°" steps="3" type="rotarySwitch"/>"#,
            r#"<Parameter name="Ø CENTER" toggleOn="1" toggleStep="1,2" type="switch"/>"#,
            r#"<Parameter name="Ø SHIFT" toggleOn="1" toggleStep="1,2" type="float"/>"#,
            r#"<Parameter defaultValue="1" max="1" min="0" name="STEREO LINK" stepNames="Unlinked,Linked" steps="2" type="switch"/>"#,
            r#"<Parameter defaultValue="0" max="1" min="0" name="Ø POLARITY R" stepNames="Normal,Inverted" steps="2" toggleOff="4" type="switch"/>"#,
            r#"<Parameter defaultValue="0" max="2" min="0" name="Ø ADJUST R" stepNames="Bypass,90°,180°" steps="3" toggleOff="4" type="rotarySwitch"/>"#,
            r#"<Parameter name="Ø CENTER R" toggleOff="4" toggleOn="6" toggleStep="1,2" type="switch"/>"#,
            r#"<Parameter name="Ø SHIFT R" toggleOff="4" toggleOn="6" toggleStep="1,2" type="float"/>"#,
            "</Model></Category></Models>"
        ).into();
    }
    if id == SELECTOR {
        return format!(
            r#"<?xml version="1.0" ?><Models><Category id="18" name="Synthetic"><Model id="18013" name="Test"><Parameter name="ROOT" toggleOff="1" toggleStep="2" type="comboBox"/><Parameter defaultValue="2" max="4" min="0" name="MODE" stepNames="Major,Harmonic Minor,Natural Minor,Melodic Minor,Chromatic" steps="5" type="comboBox"/>{}</Model></Category></Models>"#,
            r#"<Parameter hidden="true" name="Unused" type="float"/>"#.repeat(6)
        );
    }
    if id == MODE {
        return concat!(
            r#"<?xml version="1.0" ?><Models><Category id="6" name="Synthetic"><Model id="6026" name="Delay">"#,
            r#"<Parameter hidden="true" name="Unused" type="float"/>"#,
            r#"<Parameter defaultValue="1" max="1" min="0" name="SYNC" stepNames="Off,On" steps="2" type="switch"/>"#,
            r#"<Parameter name="DELAY TIME L" toggleOff="1" type="float"/>"#,
            r#"<Parameter name="DELAY TIME R" toggleOff="1" toggleOn="10" type="float"/>"#,
            r#"<Parameter name="SYNC NOTE L" toggleOn="1" type="rotarySwitch"/>"#,
            r#"<Parameter name="SYNC NOTE R" toggleOn="1,10" type="rotarySwitch"/>"#,
            r#"<Parameter name="CRYSTAL 1 PAN" toggleOn="10" type="float"/>"#,
            r#"<Parameter name="CRYSTAL 2 PAN" toggleOn="10" type="float"/>"#,
            r#"<Parameter hidden="true" name="Unused" type="float"/>"#,
            r#"<Parameter hidden="true" name="Unused" type="float"/>"#,
            r#"<Parameter defaultValue="1" max="1" min="0" name="MODE" stepNames="Single,Dual" steps="2" type="switch"/>"#,
            r#"<Parameter hidden="true" name="Unused" type="float"/>"#,
            r#"<Parameter hidden="true" name="Unused" type="float"/>"#,
            r#"<Parameter hidden="true" name="Unused" type="float"/>"#,
            r#"<Parameter hidden="true" name="Unused" type="float"/></Model></Category></Models>"#
        ).into();
    }
    if id == FIXED {
        return concat!(
            r#"<?xml version="1.0" ?><Models><Category id="7" name="Synthetic"><Model id="7025" name="Test">"#,
            r#"<Parameter defaultValue="100" max="100" min="0" name="MIX" toggleOff="6" type="float" units="%"/>"#,
            r#"<Parameter defaultValue="50" max="100" min="0" name="RATE" toggleOff="2" type="float" units="%"/>"#,
            r#"<Parameter defaultValue="0" max="1" min="0" name="SYNC" stepNames="Off,On" steps="2" type="switch"/>"#,
            r#"<Parameter hidden="true" name="Unused" type="float"/>"#,
            r#"<Parameter hidden="true" name="Unused" type="float"/>"#,
            r#"<Parameter hidden="true" name="Unused" type="float"/>"#,
            r#"<Parameter defaultValue="0" max="1" min="0" name="OUT MODE" stepNames="Mono,Wet/Dry" steps="2" type="switch"/>"#,
            r#"<Parameter hidden="true" name="Unused" type="float"/></Model></Category></Models>"#,
        ).into();
    }
    let mut xml = format!(
        r#"<?xml version="1.0" ?><Models><Category id="6" name="Test"><Model id="{id}" name="Synthetic delay">"#
    );
    for k in 0..match id {
        FX => 20,
        PARENT => 24,
        _ => 25,
    } {
        let s = match (id, k) {
            (FX, 12) => {
                r#"<Parameter defaultValue="10" hidden="true" max="60" max_string="Inf" min="0" name="DYN DEPTH" skew="0.6" steps="401" type="float" units="dB"/>"#
            }
            (FX, 13) => {
                r#"<Parameter defaultValue="0" hidden="true" max="2" min="0" name="DYN MODE" stepNames="Off,Duck,Gate" steps="3" type="rotarySwitch"/>"#
            }
            (FX, 14) => {
                r#"<Parameter defaultValue="-24" hidden="true" max="-10" min="-65" name="THRESHOLD" steps="551" type="float" units="dB"/>"#
            }
            (FX, 15) => {
                r#"<Parameter defaultValue="200" hidden="true" max="2000" min="1" name="ATTACK" skew="0.6" steps="201" type="float" units="ms"/>"#
            }
            (FX, 16) => {
                r#"<Parameter defaultValue="500" hidden="true" max="2000" min="1" name="RELEASE" skew="0.6" steps="201" type="float" units="ms"/>"#
            }
            (FX, 17) => {
                r#"<Parameter defaultValue="4" hidden="true" max="20" min="1" name="KNEE" steps="121" type="float" units="dB"/>"#
            }
            (FX, 18) => {
                r#"<Parameter defaultValue="80" hidden="true" max="100" min="0" name="FEEDBACK DEPTH" steps="101" type="float" units="%"/>"#
            }
            (FX, 19) => r#"<Parameter hidden="true" name="METER" type="grMeter"/>"#,
            (PARENT, 5) => {
                r#"<Parameter defaultValue="0" max="1" min="0" name="PING PONG" stepNames="Off,On" steps="2" type="switch"/>"#
            }
            (PARENT, 14) => {
                r#"<Parameter hidden="true" name="STEREO WIDTH" toggleOn="5" type="float"/>"#
            }
            (GROUP, 1) => {
                r#"<Parameter defaultValue="0" max="1" min="0" name="SYNC" stepNames="Off,On" steps="2" type="switch"/>"#
            }
            (GROUP, 2) => {
                r#"<Parameter hidden="true" name="SYNC NOTE L" toggleOn="1" type="rotarySwitch"/>"#
            }
            (GROUP, 3) => {
                r#"<Parameter hidden="true" name="DELAY TIME L" toggleOff="1" type="float"/>"#
            }
            (GROUP, 7) => {
                r#"<Parameter hidden="true" name="SYNC NOTE R" toggleOn="1" type="rotarySwitch"/>"#
            }
            (GROUP, 8) => {
                r#"<Parameter hidden="true" name="DELAY TIME R" toggleOff="1" type="float"/>"#
            }
            _ => r#"<Parameter hidden="true" name="Unused" type="float"/>"#,
        };
        xml.push_str(s);
    }
    xml.push_str("</Model></Category></Models>");
    xml
}

fn source(xml: &str) -> Result<VacantGrid> {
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
        synthetic_repo(xml),
    )
}

struct EffectBoard {
    inner: Receiver,
    id: u32,
    scene: bool,
    drift: Option<(usize, usize)>,
}

impl EffectBoard {
    fn new(id: u32, scene: bool) -> Result<Self> {
        Ok(Self {
            inner: Receiver::new(Failure::None, false)?,
            id,
            scene,
            drift: None,
        })
    }
}

impl Transport for EffectBoard {
    fn receive(&mut self, wait: Duration) -> Result<Option<[u8; 129]>> {
        self.inner.receive(wait)
    }
    fn send(&mut self, report: &[u8; 129]) -> Result<()> {
        let end = 3 + usize::from(report[1]) - 8;
        let command = u16::from_le_bytes([report[end], report[end + 1]]);
        if !matches!(command, MODEL_REPO | GRID) {
            return self.inner.send(report);
        }
        let raw = &report[3..end];
        let request = Request::decode(raw)?;
        if command == MODEL_REPO {
            assert_eq!(request.action, READ);
            let mut reply = Request {
                action: UPDATE,
                id: request.id,
            }
            .encode_to_vec();
            reply.extend(bytes(26, &synthetic_repo(&fixture(self.id))));
            self.inner.bus.reply(command, reply);
            return Ok(());
        }
        assert_eq!(request.action, UPDATE);
        let body = &raw[request.encoded_len()..];
        self.inner.edits += 1;
        self.inner.dirty = true;
        let n = self.inner.edits;
        let cell = &mut self.inner.grid.chains[2].models[0];
        if n == 1 {
            let mut model = vec![8];
            prost::encoding::encode_varint(self.id.into(), &mut model);
            model.extend([40, 0]);
            let row = [bytes(42, &model), vec![112, 2]].concat();
            assert_eq!(body, bytes(26, &bytes(90, &row)));
            cell.hash = self.id;
            cell.params = (0..match self.id {
                FX => 21,
                MODE => 16,
                LINK => 10,
                SELECTOR => 9,
                FIXED => 9,
                PARENT => 25,
                _ => 26,
            })
                .map(|i| {
                    let raw = if self.id == LINK {
                        match i {
                            4 => 1.,
                            8 => 0.375,
                            _ => 0.,
                        }
                    } else if self.id == SELECTOR {
                        if i == 1 { 0.5 } else { 0. }
                    } else if self.id == MODE {
                        match i {
                            1 | 10 => 1.,
                            2..=7 => i as f32 / 8.,
                            _ => 0.,
                        }
                    } else if self.id == FIXED {
                        match i {
                            0 => 1.,
                            1 => 0.5,
                            _ => 0.,
                        }
                    } else if self.id == FX && (12..=18).contains(&i) {
                        f32::from_bits(PAIRS[i - 12].0)
                    } else {
                        match i {
                            2 => 0.5,
                            3 => 0.125,
                            7 => 0.75,
                            8 => 0.625,
                            14 if self.id == PARENT => 0.375,
                            _ => 0.,
                        }
                    };
                    qc::preset::Param {
                        param_values: vec![ParamValue::from_float(raw); 8],
                        ..Default::default()
                    }
                })
                .collect();
        } else if self.scene && (n - 2).is_multiple_of(3) {
            let index = match self.id {
                FX => 12 + (n - 2) / 3,
                PARENT => 5,
                MODE => 10,
                LINK => 4,
                FIXED => match n {
                    2 => 1,
                    5 => 0,
                    _ => panic!("unexpected fixed parent assignment"),
                },
                _ => 1,
            };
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
            assert!(!cell.params[index].scene_mode);
            cell.params[index].scene_mode = true;
        } else {
            let (i, value) = if self.id == LINK {
                if self.scene {
                    [(4, 0.), (4, 1.)][n - 3]
                } else {
                    [
                        (1, 0.5),
                        (1, 0.),
                        (4, 0.),
                        (4, 1.),
                        (4, 0.),
                        (5, 1.),
                        (5, 0.),
                        (4, 1.),
                        (4, 0.),
                        (6, 0.5),
                        (6, 0.),
                        (4, 1.),
                    ][n - 2]
                }
            } else if self.id == SELECTOR {
                [(1, 0.25), (1, 0.5)][n - 2 - usize::from(self.scene)]
            } else if self.id == MODE {
                if self.scene {
                    [(10, 0.), (10, 1.)][n - 3]
                } else {
                    [(1, 0.), (1, 1.), (10, 0.), (10, 1.)][n - 2]
                }
            } else if self.id == FIXED {
                if self.scene {
                    match n {
                        3 => (1, 0.49),
                        4 => (1, 0.5),
                        6 => (0, 0.99),
                        7 => (0, 1.),
                        _ => panic!("unexpected fixed parent edit"),
                    }
                } else {
                    [
                        (2, 1.),
                        (2, 0.),
                        (6, 1.),
                        (6, 0.),
                        (0, 0.99),
                        (0, 1.),
                        (1, 0.49),
                        (1, 0.5),
                    ][n - 2]
                }
            } else if self.id == FX {
                let stride = if self.scene { 3 } else { 2 };
                let k = (n - 2) / stride;
                let (from, to) = PAIRS[k];
                assert_eq!(cell.params[k + 12].scene_mode, self.scene);
                (
                    k + 12,
                    f32::from_bits(if (n - 2) % stride == stride - 1 {
                        from
                    } else {
                        to
                    }),
                )
            } else {
                (
                    if self.id == PARENT { 5 } else { 1 },
                    match n - usize::from(self.scene) {
                        2 => 1.,
                        3 => 0.,
                        _ => panic!("unexpected SYNC request"),
                    },
                )
            };
            assert_eq!(&body[..11], &[26, 19, 90, 17, 42, 13, 18, 9, 42, 5, 21]);
            assert_eq!(&body[11..15], &value.to_le_bytes());
            assert_eq!(&body[15..], &[48, i as u8, 40, 0, 112, 2]);
            if self.scene {
                cell.params[i].param_values[0] = ParamValue::from_float(value);
            } else {
                cell.params[i]
                    .param_values
                    .fill(ParamValue::from_float(value));
            }
        }
        if let Some((step, i)) = self.drift
            && step == n
        {
            cell.params[i]
                .param_values
                .fill(ParamValue::from_float(0.9));
        }
        Ok(())
    }
}

fn draft(book: &qc::Catalog, id: u32) -> Result<crate::tone::Draft> {
    crate::tone::Draft::parse(
        &serde_json::to_vec(
            &json!({"format":"rigzen.tone","version":1,"name":"Test","blocks":{"R1C1":{"id":id}}}),
        )?,
        book,
    )
}

fn effects(xml: &str) -> Result<VerificationPlan> {
    VerificationPlan::hidden_effects(source(xml)?, 8, &[FX], Isolation::default())
}

#[test]
fn hidden_effects_require_complete_reversals_and_only_allow_the_measured_pair() -> Result<()> {
    let xml = fixture(FX);
    let fresh = || qc::Catalog::from_target(&synthetic_repo(&xml));
    let unverified = fresh()?;
    assert!(
        draft(&unverified, FX)?
            .revise(&unverified, "R1C1", "DYN MODE", None, json!("Duck"))
            .is_err()
    );
    let p = effects(&xml)?;
    let review = p.review().clone();
    assert_eq!(review["version"], 19);
    assert_eq!(review["max_parameter_writes"], 14);
    let mut board = EffectBoard::new(FX, false)?;
    let mut log = Archive::default();
    assert_eq!(log.record(&mut board, p)?["shared_parameters_verified"], 7);
    assert_eq!((board.inner.edits, board.inner.recalls), (15, 2));
    let book = log.load(fresh()?, source(&xml)?, &review)?;
    let row = &book.tone_models(Some(FX))?["models"][0];
    assert_eq!(row["catalog_session"]["shared_extended"], 7);
    assert_eq!(row["hidden_effects"]["audio_verified"], false);
    let base = draft(&book, FX)?;
    let trials = row["catalog_session"]["extended_trials"]
        .as_array()
        .unwrap();
    assert_eq!(trials.len(), 7);
    for trial in trials {
        assert_eq!(trial["verified_edit"], true);
        let next = base.revise(
            &book,
            "R1C1",
            trial["key"].as_str().unwrap(),
            None,
            trial["value"].clone(),
        )?;
        let parsed = crate::tone::Draft::parse(next.yaml()?.as_bytes(), &book)?;
        assert_eq!(parsed.id()?, next.id()?);
        let result = crate::tone::catalog_session::rehearse(&book, &base, &parsed)?;
        assert_eq!(result["revision_requests"], 1);
        assert_eq!(result["repeat_requests"], 0);
    }
    let changed = base
        .revise(&book, "R1C1", "DYN MODE", None, json!("Duck"))?
        .revise(&book, "R1C1", "DYN DEPTH (dB)", None, json!(5))?
        .revise(&book, "R1C1", "THRESHOLD (dB)", None, json!(-30))?;
    let result = crate::tone::catalog_session::rehearse(&book, &base, &changed)?;
    assert_eq!(result["revision_requests"], 3);
    assert_eq!(result["repeat_requests"], 0);
    assert_eq!(
        crate::tone::catalog_session::rehearse(&book, &changed, &base)?["revision_requests"],
        3
    );
    for (key, v) in [
        ("DYN MODE", json!("Gate")),
        ("DYN DEPTH (dB)", json!(60)),
        ("DYN DEPTH (dB)", json!(8)),
        ("METER", json!(1)),
    ] {
        assert!(base.revise(&book, "R1C1", key, None, v).is_err());
    }
    assert!(
        base.revise(&book, "R1C1", "DYN MODE", Some('A'), json!("Duck"))
            .is_err()
    );
    let mut missing = log.clone();
    missing.grids.remove(&5);
    assert!(missing.load(fresh()?, source(&xml)?, &review).is_err());
    log.rows.pop();
    assert!(log.load(fresh()?, source(&xml)?, &review).is_err());
    Ok(())
}

#[test]
fn hidden_effects_reject_changed_shape_before_any_edit_or_recall() -> Result<()> {
    let xml = fixture(FX);
    for bad in [
        xml.replace("DYN MODE", "MODE"),
        xml.replace(r#"defaultValue="10""#, r#"defaultValue="11""#),
        xml.replace(r#"skew="0.6""#, r#"skew="0.8""#),
        xml.replace(r#"name="Unused""#, r#"name="Unused" toggleOn="14""#),
        xml.replace("steps=\"121\"", "steps=\"120\""),
    ] {
        assert!(effects(&bad).is_err());
    }
    for (step, index) in [(1, 18), (2, 19), (3, 16)] {
        let mut board = EffectBoard::new(FX, false)?;
        board.drift = Some((step, index));
        assert!(
            Archive::default()
                .record(&mut board, effects(&xml)?)
                .is_err()
        );
        assert_eq!((board.inner.edits, board.inner.recalls), (step, 0));
    }
    Ok(())
}

#[test]
fn hidden_effect_scenes_require_the_matching_parent_and_every_reversal() -> Result<()> {
    let xml = fixture(FX);
    let fresh = || qc::Catalog::from_target(&synthetic_repo(&xml));
    let scene = |book: &qc::Catalog, kind: &str| {
        VerificationPlan::shared_scene_batch(
            source(&xml)?,
            8,
            &[FX],
            kind,
            Isolation::default(),
            book,
        )
    };
    let kind = "hidden-effects";
    assert!(scene(&fresh()?, kind).is_err());
    assert!(
        VerificationPlan::scene_batch(source(&xml)?, 8, &[FX], kind, Isolation::default()).is_err()
    );

    let mut parent = Archive::default();
    parent.record(&mut EffectBoard::new(FX, false)?, effects(&xml)?)?;
    let shared = effects(&xml)?.review().clone();
    let baseline = || parent.load(fresh()?, source(&xml)?, &shared);
    let book = baseline()?;
    assert!(scene(&book, "hidden-room").is_err());
    let plan = scene(&book, kind)?;
    let preview = plan.review().clone();
    assert_eq!(preview["version"], 22);
    assert_eq!(preview["trials"][0]["shared_plan"], shared["plan_id"]);
    assert_eq!(preview["shared_version"], 19);
    assert_eq!(preview["controls"], 7);
    assert_eq!(preview["grid_requests"], 22);
    // Includes an insertion mismatch on the last control, a changed
    // meter, an unrelated setting, and a failed final reversal.
    for (step, index) in [(1, 18), (2, 19), (3, 16), (22, 18)] {
        let mut board = EffectBoard::new(FX, true)?;
        board.drift = Some((step, index));
        assert!(
            Archive::default()
                .record(&mut board, scene(&book, kind)?)
                .is_err()
        );
        assert_eq!((board.inner.edits, board.inner.recalls), (step, 0));
    }
    let mut board = EffectBoard::new(FX, true)?;
    let mut log = Archive::default();
    let result = log.record(&mut board, plan)?;
    assert_eq!((board.inner.edits, board.inner.recalls), (22, 2));
    assert_eq!(result["other_scenes_preserved"], 7);
    assert_eq!(result["directory_unchanged"], true);
    assert!(log.load(fresh()?, source(&xml)?, &preview).is_err());
    for (field, value) in [
        ("version", json!(20)),
        ("kind", json!("shared")),
        ("shared_version", json!(17)),
    ] {
        let mut tampered = preview.clone();
        tampered[field] = value;
        assert!(log.load(baseline()?, source(&xml)?, &tampered).is_err());
    }
    let mut tampered = preview.clone();
    tampered["trials"][0]["shared_plan"] = json!("wrong");
    assert!(log.load(baseline()?, source(&xml)?, &tampered).is_err());
    let complete = log.load(book, source(&xml)?, &preview)?;
    log.rows.pop();
    assert!(log.load(baseline()?, source(&xml)?, &preview).is_err());

    let row = &complete.tone_models(Some(FX))?["models"][0];
    assert_eq!(row["catalog_session"]["scene_numeric"], 6);
    assert_eq!(
        row["catalog_session"]["scene_choice_keys"],
        json!(["DYN MODE"])
    );
    let base = draft(&complete, FX)?;
    let mut next = base.clone();
    for control in row["controls"].as_array().unwrap() {
        assert_eq!(control["scenes"], true);
        let key = control["key"].as_str().unwrap();
        let pair = &control["domain"]["choices"];
        assert_eq!(pair.as_array().unwrap().len(), 2);
        next = next
            .revise(&complete, "R1C1", key, Some('A'), pair[1].clone())?
            .revise(&complete, "R1C1", key, Some('H'), pair[0].clone())?;
    }
    let parsed = crate::tone::Draft::parse(next.yaml()?.as_bytes(), &complete)?;
    assert_eq!(parsed.id()?, next.id()?);
    assert!(crate::tone::Draft::parse(next.yaml()?.as_bytes(), &baseline()?).is_err());
    let result = crate::tone::catalog_session::rehearse(&complete, &base, &parsed)?;
    assert_eq!(result["revision_requests"], 14);
    assert_eq!(result["repeat_requests"], 0);
    let back = parsed.revise(&complete, "R1C1", "DYN MODE", Some('A'), json!("Off"))?;
    let result = crate::tone::catalog_session::rehearse(&complete, &parsed, &back)?;
    assert_eq!(result["revision_requests"], 1);
    assert_eq!(result["repeat_requests"], 0);
    for (key, value) in [
        ("DYN MODE", json!("Gate")),
        ("ATTACK (ms)", json!(201)),
        ("METER", json!(1)),
    ] {
        assert!(
            parsed
                .revise(&complete, "R1C1", key, Some('H'), value)
                .is_err()
        );
    }
    let scope = complete.session_controls(&complete.trial(FX)?)?;
    assert!(scope.numeric["DYN MODE"].check_scene_step(1.).is_err());
    assert!(
        scope.numeric["DYN MODE"]
            .scene_switch_value(FX, &json!("Gate"))
            .is_err()
    );
    assert!(
        scope.numeric["DYN DEPTH (dB)"]
            .check_scene_step(0.42)
            .is_err()
    );
    Ok(())
}

#[test]
fn sync_group_pins_each_read_only_dependency_and_only_grants_the_scene_switch() -> Result<()> {
    let xml = fixture(GROUP);
    let fresh = || qc::Catalog::from_target(&synthetic_repo(&xml));
    let scene = |book: &qc::Catalog| {
        VerificationPlan::shared_scene_batch(
            source(&xml)?,
            8,
            &[GROUP],
            "sync-group",
            Isolation::default(),
            book,
        )
    };
    assert!(scene(&fresh()?).is_err());
    let v6 = VerificationPlan::extended(source(&xml)?, 8, &[GROUP], 0, Isolation::default())?;
    let receipt = v6.review().clone();
    let mut shared = Archive::default();
    shared.record(&mut EffectBoard::new(GROUP, false)?, v6)?;
    let baseline = || shared.load(fresh()?, source(&xml)?, &receipt);
    let book = baseline()?;
    let p = scene(&book)?;
    let review = p.review().clone();
    assert_eq!(review["version"], 20);
    assert_eq!(
        review["trials"][0]["preserve_shared"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    assert_eq!(review["controls"], 1);
    assert_eq!(review["shared_child_writes"], 0);
    for (step, index) in [(1, 8), (2, 2), (3, 3), (4, 7)] {
        let mut board = EffectBoard::new(GROUP, true)?;
        board.drift = Some((step, index));
        assert!(
            Archive::default()
                .record(&mut board, scene(&book)?)
                .is_err()
        );
        assert_eq!((board.inner.edits, board.inner.recalls), (step, 0));
    }
    let mut log = Archive::default();
    let mut board = EffectBoard::new(GROUP, true)?;
    log.record(&mut board, p)?;
    assert_eq!((board.inner.edits, board.inner.recalls), (4, 2));
    let complete = log.load(book, source(&xml)?, &review)?;
    let base = draft(&complete, GROUP)?;
    let next = base.revise(&complete, "R1C1", "SYNC", Some('A'), json!(true))?;
    let result = crate::tone::catalog_session::rehearse(&complete, &base, &next)?;
    assert_eq!(result["revision_requests"], 2);
    assert_eq!(result["repeat_requests"], 0);
    assert!(
        base.revise(&complete, "R1C1", "SYNC NOTE L", None, json!("1/4"))
            .is_err()
    );
    assert!(log.load(fresh()?, source(&xml)?, &review).is_err());
    let mut tampered = review.clone();
    tampered["version"] = 16.into();
    assert!(log.load(baseline()?, source(&xml)?, &tampered).is_err());
    log.rows.pop();
    assert!(log.load(baseline()?, source(&xml)?, &review).is_err());
    shared.rows.pop();
    assert!(
        shared
            .load(fresh()?, source(&xml)?, &receipt)
            .and_then(|cat| scene(&cat))
            .is_err()
    );
    Ok(())
}

#[test]
fn alternate_parent_starts_reject_changed_dependencies_and_partial_proofs() -> Result<()> {
    // Simulate the restored insertion from a completed v6 reversal. A
    // matching model name alone cannot establish the companion addresses.
    let eligible = |xml: &str, id, passed: &[usize]| -> Result<bool> {
        let book = qc::Catalog::from_target(&synthetic_repo(xml))?;
        let trial = book.trial_for_schema(id, 6)?;
        let mut blank = crate::qc::wire::catalog_rehearse::blank();
        blank.chains[2].models[0] = crate::qc::wire::catalog_rehearse::synthetic(&trial);
        let grid = blank.encode_to_vec();
        let verified = passed.iter().copied().collect();
        Ok(book
            .parent_starts(&trial, &verified, &grid)
            .next()
            .is_some())
    };
    let mode = fixture(MODE);
    assert!(eligible(&mode, MODE, &[1, 10])?);
    assert!(!eligible(&mode, MODE, &[1])?);
    assert!(!eligible(&mode, MODE, &[10])?);
    for changed in [
        mode.replace("1,10", "10,1"),
        mode.replace(r#"toggleOff="1" toggleOn="10""#, r#"toggleOn="10""#),
        mode.replace(r#"name="Unused""#, r#"name="Unused" toggleOn="1""#),
        mode.replace(r#"name="Unused""#, r#"name="Unused" toggleOn="6""#),
        mode.replace(r#"name="Unused""#, r#"name="Unused" linkedSceneMode="2""#),
        mode.replace(r#"name="SYNC""#, r#"name="SYNC" toggleOn="10""#),
        mode.replace("CRYSTAL 2 PAN", "CRYSTAL 1 PAN"),
    ] {
        assert!(!eligible(&changed, MODE, &[1, 10]).unwrap_or(false));
    }
    let selector = fixture(SELECTOR);
    assert!(eligible(&selector, SELECTOR, &[1])?);
    for changed in [
        selector.replace("Major,Harmonic", "Major,Melodic"),
        selector.replace(r#"toggleStep="2""#, r#"toggleStep="1""#),
        selector.replace(r#"toggleOff="1""#, r#"toggleOn="1""#),
        selector.replace(r#"name="ROOT""#, r#"name="ROOT" dynamic="true""#),
        selector.replace(r#"name="Unused""#, r#"name="Unused" toggleOff="1""#),
    ] {
        assert!(!eligible(&changed, SELECTOR, &[1]).unwrap_or(false));
    }
    let link = fixture(LINK);
    assert!(eligible(&link, LINK, &[4, 5, 6])?);
    for partial in [[4, 5], [4, 6], [5, 6]] {
        assert!(!eligible(&link, LINK, &partial)?);
    }
    for changed in [
        link.replace("toggleOn=\"6\"", "toggleOn=\"5\""),
        link.replace("toggleOff=\"4\" toggleOn", "toggleOn"),
        link.replace("toggleStep=\"1,2\"", "toggleStep=\"1\""),
        link.replace("Bypass,90°,180°", "Bypass,45°,90°"),
        link.replace(r#"name="Unused""#, r#"name="Unused" toggleOn="6""#),
        link.replace(r#"name="Unused""#, r#"name="Unused" toggleOn="7""#),
        link.replace(r#"name="Unused""#, r#"name="Unused" linkedSceneMode="8""#),
        link.replace(
            r#"name="Ø CENTER R""#,
            r#"name="Ø CENTER R" dynamic="true""#,
        ),
    ] {
        assert!(!eligible(&changed, LINK, &[4, 5, 6]).unwrap_or(false));
    }
    Ok(())
}

#[test]
fn stereo_link_scene_pins_the_nested_selector_and_all_descendants() -> Result<()> {
    let xml = fixture(LINK);
    let fresh = || qc::Catalog::from_target(&synthetic_repo(&xml));
    let scene = |c: &qc::Catalog, kind| {
        VerificationPlan::shared_scene_batch(
            source(&xml)?,
            8,
            &[LINK],
            kind,
            Isolation::default(),
            c,
        )
    };
    let plan = VerificationPlan::extended(source(&xml)?, 8, &[LINK], 0, Isolation::default())?;
    let review = plan.review().clone();
    let mut shared = Archive::default();
    shared.record(&mut EffectBoard::new(LINK, false)?, plan)?;
    let baseline = || shared.load(fresh()?, source(&xml)?, &review);
    let book = baseline()?;
    let left = scene(&book, "alternate-parent")?.review().clone();
    let link = |c: &qc::Catalog| scene(c, "parent-switch");
    assert!(link(&fresh()?).is_err());
    let planned = link(&book)?;
    let preview = planned.review().clone();
    let trial = &preview["trials"][0];
    assert_eq!(preview["version"], 23);
    assert_eq!(trial["shared_v6_plan"], review["plan_id"]);
    assert_eq!(preview["controls"], 1);
    assert_eq!(trial["controls"][0]["index"], 4);
    assert_eq!(trial["preserve_shared"][3]["measured_start"], 0.375);
    for index in 5..=8 {
        assert_eq!(trial["preserve_shared"][index - 5]["index"], index);
        for step in 1..=4 {
            let mut board = EffectBoard::new(LINK, true)?;
            board.drift = Some((step, index));
            let mut log = Archive::default();
            assert!(log.record(&mut board, link(&book)?).is_err());
            assert_eq!((board.inner.edits, board.inner.recalls), (step, 0));
            assert!(log.load(baseline()?, source(&xml)?, &preview).is_err());
        }
    }
    let mut board = EffectBoard::new(LINK, true)?;
    let mut log = Archive::default();
    log.record(&mut board, planned)?;
    assert_eq!((board.inner.edits, board.inner.recalls), (4, 2));
    let c = log.load(book, source(&xml)?, &preview)?;
    assert_eq!(&left, scene(&c, "alternate-parent")?.review());
    for i in 0..9 {
        assert_eq!(c.scene_trial(LINK, i), i == 4);
    }
    let base = draft(&c, LINK)?;
    let next = base.revise(&c, "R1C1", "STEREO LINK", Some('A'), json!("Unlinked"))?;
    let result = crate::tone::catalog_session::rehearse(&c, &base, &next)?;
    assert_eq!(result["revision_requests"], 2);
    assert_eq!(result["repeat_requests"], 0);
    for (name, value) in [("Ø POLARITY R", "Inverted"), ("Ø ADJUST R", "90°")] {
        for scope in [None, Some('A')] {
            assert!(
                next.revise(&c, "R1C1", name, scope, json!(value))
                    .and_then(|other| crate::tone::catalog_session::rehearse(&c, &base, &other))
                    .is_err()
            );
        }
    }
    assert!(log.load(baseline()?, source(&xml)?, &left).is_err());
    log.rows.pop();
    assert!(log.load(baseline()?, source(&xml)?, &preview).is_err());
    shared.rows.pop();
    assert!(
        shared
            .load(fresh()?, source(&xml)?, &review)
            .and_then(|b| link(&b))
            .is_err()
    );
    Ok(())
}

#[test]
fn selector_assignment_only_qualifies_the_measured_pair_and_pins_the_child() -> Result<()> {
    let xml = fixture(SELECTOR);
    let fresh = || qc::Catalog::from_target(&synthetic_repo(&xml));
    let scene = |c: &qc::Catalog| {
        VerificationPlan::shared_scene_batch(
            source(&xml)?,
            8,
            &[SELECTOR],
            "alternate-parent",
            Isolation::default(),
            c,
        )
    };
    let shared =
        VerificationPlan::extended(source(&xml)?, 8, &[SELECTOR], 0, Isolation::default())?;
    let review = shared.review().clone();
    let mut parent = Archive::default();
    parent.record(&mut EffectBoard::new(SELECTOR, false)?, shared)?;
    let baseline = || parent.load(fresh()?, source(&xml)?, &review);
    let book = baseline()?;
    let base = draft(&book, SELECTOR)?;
    let revise = |cat: &qc::Catalog, scene, value| base.revise(cat, "R1C1", "MODE", scene, value);
    assert!(revise(&book, Some('A'), json!("Harmonic Minor")).is_err());
    let plan = scene(&book)?;
    let preview = plan.review().clone();
    assert_eq!(preview["version"], 26);
    assert_eq!(preview["measured_values_only"], true);
    assert_eq!(preview["trials"][0]["shared_v6_plan"], review["plan_id"]);
    assert_eq!(preview["trials"][0]["preserve_shared"][0]["index"], 0);
    assert_eq!(preview["trials"][0]["controls"][0]["target"], 0.25);
    for n in 1..=4 {
        let mut board = EffectBoard::new(SELECTOR, true)?;
        board.drift = Some((n, 0));
        let mut log = Archive::default();
        assert!(log.record(&mut board, scene(&book)?).is_err());
        assert_eq!((board.inner.edits, board.inner.recalls), (n, 0));
        assert!(log.load(baseline()?, source(&xml)?, &preview).is_err());
    }
    let mut log = Archive::default();
    let mut board = EffectBoard::new(SELECTOR, true)?;
    log.record(&mut board, plan)?;
    assert_eq!((board.inner.edits, board.inner.recalls), (4, 2));
    let c = log.load(book, source(&xml)?, &preview)?;
    let row = &c.tone_models(Some(SELECTOR))?["models"][0];
    assert_eq!(row["catalog_session"]["scene_choice_keys"], json!(["MODE"]));
    assert_eq!(
        row["controls"][0]["scene_choices"],
        json!(["Natural Minor", "Harmonic Minor"])
    );
    let inventory = serde_json::to_value(crate::inventory::Builder::new(Some(&c))?.finish()?)?;
    let field = inventory["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == "qc/18013/parameter/1")
        .unwrap();
    assert_eq!(field["stages"]["scene"], "supported");
    assert_eq!(field["evidence"]["choices"].as_array().unwrap().len(), 5);
    assert_eq!(
        field["evidence"]["scene_choices"],
        json!(["Natural Minor", "Harmonic Minor"])
    );
    assert_eq!(field["evidence"]["scene_measured_values_only"], true);
    assert_eq!(field["evidence"]["measured_values_only"], false);
    assert!(!c.scene_trial(SELECTOR, 0));
    let scope = c.session_controls(&c.trial(SELECTOR)?)?;
    let scale = &scope.numeric["MODE"];
    for label in ["Major", "Melodic Minor", "Chromatic"] {
        assert!(revise(&c, Some('C'), json!(label)).is_err());
        assert!(scale.scene_switch_value(SELECTOR, &json!(label)).is_err());
        // The shared menu has its own evidence and remains available.
        let common = revise(&c, None, json!(label))?;
        assert_eq!(
            crate::tone::catalog_session::rehearse(&c, &base, &common)?["repeat_requests"],
            0
        );
    }
    for step in [0., 0.75, 1., f32::from_bits(0.25f32.to_bits() + 1)] {
        assert!(scale.check_scene_step(step).is_err());
    }
    for step in [0.25, 0.5] {
        scale.check_scene_step(step)?;
    }
    let next = revise(&c, Some('A'), json!("Harmonic Minor"))?;
    let result = crate::tone::catalog_session::rehearse(&c, &base, &next)?;
    assert_eq!(result["revision_requests"], 2);
    assert_eq!(result["repeat_requests"], 0);
    let back = revise(&c, Some('A'), json!("Natural Minor"))?;
    let result = crate::tone::catalog_session::rehearse(&c, &next, &back)?;
    assert_eq!(result["revision_requests"], 1);
    assert_eq!(result["repeat_requests"], 0);
    Ok(())
}

#[test]
fn alternate_mode_preserves_sync_both_times_both_notes_and_pan() -> Result<()> {
    let xml = fixture(MODE);
    let fresh = || qc::Catalog::from_target(&synthetic_repo(&xml));
    let scene = |c: &qc::Catalog| {
        VerificationPlan::shared_scene_batch(
            source(&xml)?,
            8,
            &[MODE],
            "alternate-parent",
            Isolation::default(),
            c,
        )
    };
    assert!(scene(&fresh()?).is_err());
    let shared = VerificationPlan::extended(source(&xml)?, 8, &[MODE], 0, Isolation::default())?;
    let review = shared.review().clone();
    let mut parent = Archive::default();
    parent.record(&mut EffectBoard::new(MODE, false)?, shared)?;
    let baseline = || parent.load(fresh()?, source(&xml)?, &review);
    let book = baseline()?;
    assert!(book.parent_switch_probes(MODE, false).is_err());
    let plan = scene(&book)?;
    let preview = plan.review().clone();
    assert_eq!(preview["version"], 26);
    let trial = &preview["trials"][0];
    assert_eq!(trial["shared_v6_plan"], review["plan_id"]);
    assert_eq!(trial["controls"][0]["index"], 10);
    assert_eq!(trial["preserve_shared"].as_array().unwrap().len(), 7);
    assert_eq!(preview["grid_requests"], 4);
    assert_eq!(preview["selection_requests"], 2);
    assert_eq!(preview["controls"], 1);
    assert_eq!(preview["shared_parent_writes"], 0);
    assert_eq!(preview["shared_child_writes"], 0);
    for (n, index) in [
        (1, 1),
        (1, 2),
        (1, 3),
        (1, 4),
        (1, 5),
        (1, 6),
        (1, 7),
        (1, 10),
        (2, 5),
        (3, 1),
        (4, 7),
        (4, 9),
    ] {
        let mut board = EffectBoard::new(MODE, true)?;
        board.drift = Some((n, index));
        let mut log = Archive::default();
        assert!(log.record(&mut board, scene(&book)?).is_err());
        assert_eq!((board.inner.edits, board.inner.recalls), (n, 0));
        assert!(log.load(baseline()?, source(&xml)?, &preview).is_err());
    }
    let mut log = Archive::default();
    let mut board = EffectBoard::new(MODE, true)?;
    log.record(&mut board, plan)?;
    assert_eq!((board.inner.edits, board.inner.recalls), (4, 2));
    let complete = log.load(book, source(&xml)?, &preview)?;
    assert!(complete.scene_trial(MODE, 10));
    assert!((1..=7).all(|i| !complete.scene_trial(MODE, i)));
    let base = draft(&complete, MODE)?;
    let next = base.revise(&complete, "R1C1", "MODE", Some('A'), json!("Single"))?;
    let result = crate::tone::catalog_session::rehearse(&complete, &base, &next)?;
    assert_eq!(result["revision_requests"], 2);
    assert_eq!(result["repeat_requests"], 0);
    assert!(
        next.revise(&complete, "R1C1", "SYNC", None, json!(false))
            .and_then(|other| crate::tone::catalog_session::rehearse(&complete, &base, &other))
            .is_err()
    );
    assert!(log.load(fresh()?, source(&xml)?, &preview).is_err());
    for (name, value) in [("version", json!(23)), ("kind", json!("parent-switch"))] {
        let mut altered = preview.clone();
        altered[name] = value;
        assert!(log.load(baseline()?, source(&xml)?, &altered).is_err());
    }
    let mut altered = preview.clone();
    altered["trials"][0]["shared_v6_plan"] = "other".into();
    assert!(log.load(baseline()?, source(&xml)?, &altered).is_err());
    let mut altered = preview.clone();
    altered["trials"][0]["preserve_shared"][0]["measured_start"] = json!(0);
    assert!(log.load(baseline()?, source(&xml)?, &altered).is_err());
    log.rows.pop();
    assert!(log.load(baseline()?, source(&xml)?, &preview).is_err());
    parent.rows.pop();
    assert!(
        parent
            .load(fresh()?, source(&xml)?, &review)
            .and_then(|c| scene(&c))
            .is_err()
    );
    Ok(())
}

#[test]
fn parent_scene_requires_a_complete_same_unit_reversal_and_never_touches_hidden_width() -> Result<()>
{
    let xml = fixture(PARENT);
    let fresh = || qc::Catalog::from_target(&synthetic_repo(&xml));
    let scene = |c: &qc::Catalog| {
        VerificationPlan::shared_scene_batch(
            source(&xml)?,
            8,
            &[PARENT],
            "parent-switch",
            Isolation::default(),
            c,
        )
    };
    assert!(scene(&fresh()?).is_err());
    let shared = VerificationPlan::extended(source(&xml)?, 8, &[PARENT], 0, Isolation::default())?;
    let review = shared.review().clone();
    let mut parent = Archive::default();
    parent.record(&mut EffectBoard::new(PARENT, false)?, shared)?;
    let baseline = || parent.load(fresh()?, source(&xml)?, &review);
    let book = baseline()?;
    let plan = scene(&book)?;
    let preview = plan.review().clone();
    assert_eq!(preview["version"], 23);
    assert_eq!(preview["trials"][0]["shared_v6_plan"], review["plan_id"]);
    assert_eq!(
        preview["trials"][0]["preserve_shared"][0]["measured_start"],
        0.375
    );
    assert_eq!(preview["grid_requests"], 4);
    assert_eq!(preview["controls"], 1);
    assert_eq!(preview["shared_child_writes"], 0);
    assert!(!book.scene_trial(PARENT, 5));
    for (n, index) in [(1, 14), (2, 14), (3, 14), (4, 14), (2, 5), (3, 5), (4, 5)] {
        let mut board = EffectBoard::new(PARENT, true)?;
        board.drift = Some((n, index));
        let mut log = Archive::default();
        assert!(log.record(&mut board, scene(&book)?).is_err());
        assert_eq!((board.inner.edits, board.inner.recalls), (n, 0));
        assert!(log.load(baseline()?, source(&xml)?, &preview).is_err());
    }
    let mut log = Archive::default();
    let mut board = EffectBoard::new(PARENT, true)?;
    log.record(&mut board, plan)?;
    assert_eq!((board.inner.edits, board.inner.recalls), (4, 2));
    let complete = log.load(book, source(&xml)?, &preview)?;
    assert!(complete.scene_trial(PARENT, 5));
    assert!(!complete.scene_trial(PARENT, 14));
    let row = &complete.tone_models(Some(PARENT))?["models"][0];
    assert_eq!(
        row["catalog_session"]["scene_parent_switch"]["keep_shared_at_insertion"],
        json!(["STEREO WIDTH"])
    );
    let base = draft(&complete, PARENT)?;
    let next = base.revise(&complete, "R1C1", "PING PONG", Some('B'), json!(true))?;
    let result = crate::tone::catalog_session::rehearse(&complete, &base, &next)?;
    assert_eq!(result["repeat_requests"], 0);
    assert!(
        base.revise(&complete, "R1C1", "STEREO WIDTH", None, json!(20))
            .is_err()
    );
    assert!(log.load(fresh()?, source(&xml)?, &preview).is_err());
    let mut altered = preview.clone();
    altered["version"] = 20.into();
    assert!(log.load(baseline()?, source(&xml)?, &altered).is_err());
    let mut altered = preview.clone();
    altered["trials"][0]["shared_v6_plan"] = "unrelated".into();
    assert!(log.load(baseline()?, source(&xml)?, &altered).is_err());
    log.rows.pop();
    assert!(log.load(baseline()?, source(&xml)?, &preview).is_err());
    parent.rows.pop();
    assert!(
        parent
            .load(fresh()?, source(&xml)?, &review)
            .and_then(|c| scene(&c))
            .is_err()
    );
    Ok(())
}

#[test]
fn two_fixed_parents_require_the_same_full_v6_and_stay_shared_on_assignment_and_replay()
-> Result<()> {
    let xml = fixture(FIXED);
    let fresh = || qc::Catalog::from_target(&synthetic_repo(&xml));
    let scene = |c: &qc::Catalog| {
        VerificationPlan::shared_scene_batch(
            source(&xml)?,
            8,
            &[FIXED],
            "fixed-parents",
            Isolation::default(),
            c,
        )
    };
    assert!(scene(&fresh()?).is_err());
    let v6 = VerificationPlan::extended(source(&xml)?, 8, &[FIXED], 0, Isolation::default())?;
    let receipt = v6.review().clone();
    let mut shared = Archive::default();
    shared.record(&mut EffectBoard::new(FIXED, false)?, v6)?;
    let baseline = || shared.load(fresh()?, source(&xml)?, &receipt);
    let book = baseline()?;
    assert!(book.dependent_scene_probes(FIXED).is_err());
    let plan = scene(&book)?;
    let preview = plan.review().clone();
    assert_eq!(preview["version"], 24);
    assert_eq!(preview["shared_parent_writes"], 0);
    assert_eq!(preview["trials"][0]["shared_v6_plan"], receipt["plan_id"]);
    assert_eq!(preview["grid_requests"], 7);
    assert_eq!(preview["controls"], 2);
    for (n, index) in [
        (1, 2),
        (1, 6),
        (1, 0),
        (1, 1),
        (2, 6),
        (3, 2),
        (4, 0),
        (5, 2),
        (6, 6),
        (7, 1),
    ] {
        let mut board = EffectBoard::new(FIXED, true)?;
        board.drift = Some((n, index));
        let mut log = Archive::default();
        assert!(log.record(&mut board, scene(&book)?).is_err());
        assert_eq!((board.inner.edits, board.inner.recalls), (n, 0));
        assert!(log.load(baseline()?, source(&xml)?, &preview).is_err());
    }
    let mut log = Archive::default();
    let mut board = EffectBoard::new(FIXED, true)?;
    log.record(&mut board, plan)?;
    assert_eq!((board.inner.edits, board.inner.recalls), (7, 2));
    let complete = log.load(book, source(&xml)?, &preview)?;
    for index in [0, 1] {
        assert!(complete.scene_trial(FIXED, index));
    }
    for index in [2, 6] {
        assert!(!complete.scene_trial(FIXED, index));
    }
    let base = draft(&complete, FIXED)?;
    let next = base
        .revise(&complete, "R1C1", "MIX (%)", Some('H'), json!(45))?
        .revise(&complete, "R1C1", "RATE (%)", Some('C'), json!(53))?;
    let report = crate::tone::catalog_session::rehearse(&complete, &base, &next)?;
    assert_eq!(report["repeat_requests"], 0);
    assert!(
        next.revise(&complete, "R1C1", "SYNC", None, json!(true))
            .is_err()
    );
    assert!(
        next.revise(&complete, "R1C1", "OUT MODE", None, json!("Wet/Dry"))
            .is_err()
    );
    assert!(log.load(fresh()?, source(&xml)?, &preview).is_err());
    let mut altered = preview.clone();
    altered["version"] = 2.into();
    assert!(log.load(baseline()?, source(&xml)?, &altered).is_err());
    log.rows.pop();
    assert!(log.load(baseline()?, source(&xml)?, &preview).is_err());
    shared.rows.pop();
    assert!(
        shared
            .load(fresh()?, source(&xml)?, &receipt)
            .and_then(|c| scene(&c))
            .is_err()
    );
    Ok(())
}
