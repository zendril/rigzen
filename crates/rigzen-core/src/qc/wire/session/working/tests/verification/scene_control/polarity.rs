//! Two separate shared archives and a third blank on a synthetic QC.
//! Decode every request independently. V25 cannot send any room, mic
//! selector, bypass, or level request.
use super::*;
use crate::qc::source::repository::tests::synthetic_repo;

fn fixture(id: u32) -> String {
    let mut xml = String::from(
        r#"<?xml version="1.0" ?><Models><Category id="12" name="Test"><Model hidden="true" id="12115" name="Base" plugin_id="13" sku="30">"#,
    );
    for position in [2, 6] {
        xml.push_str(&format!(r#"<Parameter defaultValue="0" max="1" min="0" name="bypass" steps="2" type="switch" units=""/>
        <Parameter name="ir selector" type="string"/>
        <Parameter defaultValue="0.0" displayPos="{position}" max="MAX_CABSIM_DB" min="MIN_CABSIM_DB" name="LEVEL" skew="4.9594844" type="float" units="dB"/>
        <Parameter name="PAN" type="float"/>
        <Parameter name="DISTANCE" type="float"/>
        <Parameter name="POSITION" type="float"/>
        <Parameter defaultValue="0" max="1" min="0" name="phi" steps="2" type="switch" units=""/>
        <Parameter name="GRID MODE" type="switch"/>"#));
    }
    for name in ["HPF", "LPF", "OUTPUT VOLUME"] {
        xml.push_str(&format!(r#"<Parameter name="{name}" type="float"/>"#));
    }
    for (name, side) in [("LEFT", "L"), ("RIGHT", "R")] {
        xml.push_str(&format!(r#"<Parameter defaultValue="0" max="1" min="0" name="ROOM {name}" stepNames="Off,On" steps="2" type="switch" units=""/>
        <Parameter defaultValue="-24.0" max="12" min="-60" name="ROOM {side} LEVEL" skew="1" toggleOff="" toggleStep="0" type="float" units="dB"/>"#));
    }
    xml.push_str(r#"<Parameter defaultValue="0" hidden="true" max="1" min="0" name="PLUGIN MODE" steps="2" type="switch" units=""/>"#);
    for side in ["L", "R"] {
        xml.push_str(&format!(r#"<Parameter defaultValue="0" max="2" min="0" name="ROOM {side} DIST." stepNames="Close,Mid,Far" steps="3" type="comboBox" units=""/>"#));
    }
    xml.push_str(r#"<Parameter defaultValue="" hidden="true" name="IR NAME" type="string"/><Parameter defaultValue="" hidden="true" name="IR NAME" type="string"/></Model>"#);
    if id == 32089 {
        xml.push_str(r#"</Category><Category id="32" name="Test stereo">"#);
    }
    xml.push_str(&format!(
        r#"<Model clones="12115" id="{id}" name="Stereo test" plugin_id="13" sku="30">"#
    ));
    for start in [0, 8] {
        xml.push_str(&format!(r#"<Parameter defaultValue="Synthetic {}" max="999" min="0" name="ir selector" replaces="{}" steps="1000" type="string" units=""/>"#,start,start+1));
        if id == 32089 {
            xml.push_str(&format!(
                r#"<Parameter name="BALANCE" replaces="{}" type="float"/>"#,
                start + 3
            ));
        }
        for (offset, name) in [(4, "DISTANCE"), (5, "POSITION")] {
            xml.push_str(&format!(
                r#"<Parameter name="{name}" replaces="{}" type="float"/>"#,
                start + offset
            ));
        }
    }
    xml.push_str("</Model></Category></Models>");
    xml.lines().map(str::trim).collect()
}

fn source(id: u32, observed_us: u64) -> Result<VacantGrid> {
    VacantGrid::new(
        Observation {
            device: device(),
            observed_us,
            position: 7,
            active_scene: 0,
            dirty: false,
        },
        buffer(0)?.encode_to_vec(),
        listing(),
        synthetic_repo(&fixture(id)),
    )
}

struct CabinetBoard {
    inner: Receiver,
    id: u32,
    version: u8,
    drift: Option<(usize, usize)>,
}

impl CabinetBoard {
    fn new(id: u32, version: u8) -> Result<Self> {
        Ok(Self {
            inner: Receiver::new(Failure::None, false)?,
            id,
            version,
            drift: None,
        })
    }
}

impl Transport for CabinetBoard {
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
        let mask = &mut self.inner.grid.bypass[2].columns[0];
        if n == 1 {
            let mut model = vec![8];
            prost::encoding::encode_varint(self.id.into(), &mut model);
            model.extend([40, 0]);
            let row = [bytes(42, &model), vec![112, 2]].concat();
            assert_eq!(body, bytes(26, &bytes(90, &row)));
            cell.hash = self.id;
            cell.params = (0..29)
                .map(|i| qc::preset::Param {
                    expression: Some(0),
                    expression_min: Some(0.),
                    expression_max: Some(1.),
                    param_values: vec![
                        match i {
                            1 | 9 => ParamValue::from_text(format!("Synthetic {}", i - 1)),
                            26 | 27 => ParamValue::from_text(String::new()),
                            2 | 10 => ParamValue::from_float(0.499_999_9),
                            20 | 22 => ParamValue::from_float(0.5),
                            _ => ParamValue::from_float(0.),
                        };
                        8
                    ],
                    ..Default::default()
                })
                .collect();
            mask.scene_mode = Some(false);
            mask.scenes = vec![qc::preset::Flag { bypass: false }; 8];
        } else if self.version == 25 && matches!(n, 2 | 5) {
            let index = if n == 2 { 6 } else { 14 };
            assert_eq!(
                body,
                &[
                    26, 14, 90, 12, 42, 8, 18, 4, 32, 1, 48, index, 40, 0, 112, 2
                ]
            );
            assert!(!cell.params[index as usize].scene_mode);
            cell.params[index as usize].scene_mode = true;
        } else {
            let (i, value) = match self.version {
                6 => {
                    let i = [6, 14, 19, 21, 24, 25][(n - 2) / 2];
                    (
                        i,
                        if n % 2 == 1 {
                            0.
                        } else if i >= 24 {
                            0.5
                        } else {
                            1.
                        },
                    )
                }
                11 => {
                    let i = [0, 2, 8, 10, 19, 21][(n - 2) / 2];
                    let (from, to) = if matches!(i, 2 | 10) {
                        (0.499_999_9, (39_f64 / 46.).powf(4.9594844) as f32)
                    } else {
                        (0., 1.)
                    };
                    (i, if n % 2 == 1 { from } else { to })
                }
                25 => match n {
                    3 => (6, 1.),
                    4 => (6, 0.),
                    6 => (14, 1.),
                    7 => (14, 0.),
                    _ => panic!("unexpected v25 edit"),
                },
                _ => panic!("unexpected trial"),
            };
            assert_eq!(&body[..11], &[26, 19, 90, 17, 42, 13, 18, 9, 42, 5, 21]);
            assert_eq!(&body[11..15], &value.to_le_bytes());
            assert_eq!(&body[15..], &[48, i as u8, 40, 0, 112, 2]);
            assert_eq!(cell.params[i].scene_mode, self.version == 25);
            if self.version == 25 {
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
            match i {
                1 | 9 | 26 | 27 => cell.params[i]
                    .param_values
                    .fill(ParamValue::from_text("Other".into())),
                29 => mask.scenes[7].bypass = true,
                _ => cell.params[i]
                    .param_values
                    .fill(ParamValue::from_float(0.9)),
            }
        }
        Ok(())
    }
}

fn shared(id: u32, version: u8, drift: Option<usize>) -> Result<(Archive, Value)> {
    let blank = source(id, version.into())?;
    let plan = if version == 6 {
        VerificationPlan::extended(blank, 8, &[id], 0, Isolation::default())?
    } else {
        VerificationPlan::cabinet(blank, 8, &[id], Isolation::default())?
    };
    let mut receiver = CabinetBoard::new(id, version)?;
    receiver.drift = drift.map(|i| (1, i));
    let mut archive = Archive::default();
    let preview = plan.review().clone();
    archive.record(&mut receiver, plan)?;
    assert_eq!((receiver.inner.edits, receiver.inner.recalls), (13, 2));
    Ok((archive, preview))
}

fn scene(c: &qc::Catalog, id: u32, at: u64) -> Result<VerificationPlan> {
    VerificationPlan::shared_scene_batch(
        source(id, at)?,
        8,
        &[id],
        "cabinet-phi",
        Isolation::default(),
        c,
    )
}

#[test]
fn polarity_needs_complete_matching_insertions_and_its_own_two_reversals() -> Result<()> {
    for id in [12078, 32089] {
        let fresh = || qc::Catalog::from_target(&synthetic_repo(&fixture(id)));
        let (six, a) = shared(id, 6, None)?;
        let (eleven, b) = shared(id, 11, None)?;
        let from_six = || six.load(fresh()?, source(id, 6)?, &a);
        let from_eleven = || eleven.load(fresh()?, source(id, 11)?, &b);
        let full = || eleven.load(from_six()?, source(id, 11)?, &b);
        for c in [fresh()?, from_six()?, from_eleven()?] {
            assert!(scene(&c, id, 25).is_err());
        }
        let book = full()?;
        assert!(scene(&book, id, 11).is_err());
        assert!(!book.scene_trial(id, 6));
        let plan = scene(&book, id, 25)?;
        let preview = plan.review().clone();
        assert_eq!(preview["version"], 25);
        assert_eq!(preview["room_writes"], 0);
        assert_eq!(preview["controls"], 2);
        assert_eq!(preview["grid_requests"], 7);
        assert_eq!(preview["trials"][0]["shared_v6_plan"], a["plan_id"]);
        assert_eq!(preview["trials"][0]["shared_v11_plan"], b["plan_id"]);
        let legacy = VerificationPlan::shared_scene_batch(
            source(id, 25)?,
            8,
            &[id],
            "shared",
            Isolation::default(),
            &book,
        )?;
        assert_eq!(legacy.review()["version"], 13);
        assert_eq!(legacy.review()["controls"], 4);
        let mut log = Archive::default();
        let mut board = CabinetBoard::new(id, 25)?;
        log.record(&mut board, plan)?;
        assert_eq!((board.inner.edits, board.inner.recalls), (7, 2));
        let complete = log.load(book, source(id, 25)?, &preview)?;
        for i in 0..28 {
            assert_eq!(complete.scene_trial(id, i), matches!(i, 6 | 14));
        }
        let draft = crate::tone::Draft::parse(
            &serde_json::to_vec(
                &json!({"format":"rigzen.tone","version":1,"name":"Test","blocks":{"R1C1":{"id":id}}}),
            )?,
            &complete,
        )?;
        let revised = draft
            .revise(&complete, "R1C1", "phi [6]", Some('A'), json!(true))?
            .revise(&complete, "R1C1", "phi [14]", Some('H'), json!(true))?;
        let report = crate::tone::catalog_session::rehearse(&complete, &draft, &revised)?;
        assert_eq!(report["repeat_requests"], 0);
        for (name, value) in [
            ("ROOM LEFT", json!(true)),
            ("ROOM RIGHT", json!(true)),
            ("ROOM L DIST.", json!("Far")),
            ("ROOM R DIST.", json!("Far")),
        ] {
            assert!(
                draft
                    .revise(&complete, "R1C1", name, Some('C'), value)
                    .is_err()
            );
        }
        assert!(log.load(from_six()?, source(id, 25)?, &preview).is_err());
        assert!(log.load(from_eleven()?, source(id, 25)?, &preview).is_err());
        for (key, value) in [
            ("shared_v6_plan", json!("wrong")),
            ("shared_v11_plan", json!("other")),
            ("cell_and_mask_sha256", json!([])),
        ] {
            let mut changed = preview.clone();
            changed["trials"][0][key] = value;
            assert!(log.load(full()?, source(id, 25)?, &changed).is_err());
        }
        let mut wrong = preview.clone();
        wrong["version"] = 13.into();
        assert!(log.load(full()?, source(id, 25)?, &wrong).is_err());
        log.rows.pop();
        assert!(log.load(full()?, source(id, 25)?, &preview).is_err());
        let mut partial = six.clone();
        partial.rows.pop();
        assert!(
            partial
                .load(from_eleven()?, source(id, 6)?, &a)
                .and_then(|c| scene(&c, id, 25))
                .is_err()
        );
        let mut partial = eleven.clone();
        partial.rows.pop();
        assert!(
            partial
                .load(from_six()?, source(id, 11)?, &b)
                .and_then(|c| scene(&c, id, 25))
                .is_err()
        );
    }
    Ok(())
}

#[test]
fn polarity_stops_on_any_change_to_a_selector_room_mask_or_other_scene() -> Result<()> {
    let id = 12078;
    let fresh = || qc::Catalog::from_target(&synthetic_repo(&fixture(id)));
    let (six, a) = shared(id, 6, None)?;
    let (eleven, b) = shared(id, 11, None)?;
    let from_six = || six.load(fresh()?, source(id, 6)?, &a);
    let full = || eleven.load(from_six()?, source(id, 11)?, &b);
    let book = full()?;
    for i in [1, 20, 23] {
        let (mismatch, changed) = shared(id, 11, Some(i))?;
        assert!(
            mismatch
                .load(from_six()?, source(id, 11)?, &changed)
                .and_then(|c| scene(&c, id, 25))
                .is_err()
        );
        assert!(
            mismatch
                .load(full()?, source(id, 11)?, &changed)
                .and_then(|c| scene(&c, id, 25))
                .is_err()
        );
    }
    for (step, i) in [
        (1, 1),
        (1, 20),
        (1, 29),
        (1, 6),
        (2, 14),
        (3, 23),
        (4, 24),
        (5, 9),
        (6, 19),
        (7, 6),
    ] {
        let mut log = Archive::default();
        let mut board = CabinetBoard::new(id, 25)?;
        board.drift = Some((step, i));
        let plan = scene(&book, id, 25)?;
        let preview = plan.review().clone();
        assert!(log.record(&mut board, plan).is_err());
        assert_eq!((board.inner.edits, board.inner.recalls), (step, 0));
        assert!(log.load(full()?, source(id, 25)?, &preview).is_err());
    }
    Ok(())
}

#[test]
fn polarity_layout_never_guesses_a_dependency_or_replacement() -> Result<()> {
    let id = 12078;
    let xml = fixture(id);
    let check = |input: &str| -> Result<Value> {
        let book = qc::Catalog::from_target(&synthetic_repo(input))?;
        book.cabinet_polarity_probes(&mut book.trial(id)?, 25)
    };
    let err = check(&xml).unwrap_err();
    assert!(err.to_string().contains("complete v6"), "{err:#}");
    let phi = r#"max="1" min="0" name="phi""#;
    for altered in [
        xml.replace("ROOM L LEVEL", "Other"),
        xml.replace(r#"toggleOff="""#, r#"toggleOff="6""#),
        xml.replace(phi, &format!(r#"linkedSceneMode="20" {phi}"#)),
        xml.replace(r#"name="GRID MODE""#, r#"name="GRID MODE" toggleOn="6""#),
        xml.replace(phi, &format!(r#"hidden="true" {phi}"#)),
        xml.replace(phi, &format!(r#"dynamic="true" {phi}"#)),
        xml.replace("Close,Mid,Far", "Far,Mid,Close"),
        xml.replace(r#"sku="30""#, r#"sku="31""#),
        xml.replace(r#"replaces="5""#, r#"replaces="6""#),
        xml.replace("PLUGIN MODE", "Extra switch"),
    ] {
        let err = check(&altered).unwrap_err().to_string();
        assert!(!err.contains("catalog attribute"), "{err}");
        assert!(!err.contains("complete v6"), "accepted a modified layout");
    }
    Ok(())
}
