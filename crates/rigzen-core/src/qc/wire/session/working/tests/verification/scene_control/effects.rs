//! Synthetic hidden dynamics and a two-channel SYNC group. Decode each
//! request independently so a stray meter or timing write fails the test.
use super::*;
use crate::qc::source::repository::tests::synthetic_repo;
const FX: u32 = 6001;
const GROUP: u32 = 6014;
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
    let mut xml = format!(
        r#"<?xml version="1.0" ?><Models><Category id="6" name="Test"><Model id="{id}" name="Synthetic delay">"#
    );
    for k in 0..if id == FX { 20 } else { 25 } {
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
            cell.params = (0..if self.id == FX { 21 } else { 26 })
                .map(|i| {
                    let raw = if self.id == FX && (12..=18).contains(&i) {
                        f32::from_bits(PAIRS[i - 12].0)
                    } else {
                        match i {
                            2 => 0.5,
                            3 => 0.125,
                            7 => 0.75,
                            8 => 0.625,
                            _ => 0.,
                        }
                    };
                    qc::preset::Param {
                        param_values: vec![ParamValue::from_float(raw); 8],
                        ..Default::default()
                    }
                })
                .collect();
        } else if self.scene && n == 2 {
            assert_eq!(
                body,
                &[26, 14, 90, 12, 42, 8, 18, 4, 32, 1, 48, 1, 40, 0, 112, 2]
            );
            cell.params[1].scene_mode = true;
        } else {
            let (i, value) = if self.id == FX {
                let k = (n - 2) / 2;
                let (from, to) = PAIRS[k];
                (
                    k + 12,
                    f32::from_bits(if n.is_multiple_of(2) { to } else { from }),
                )
            } else {
                (
                    1,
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
