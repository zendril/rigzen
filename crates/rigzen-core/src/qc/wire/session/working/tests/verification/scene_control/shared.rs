//! Standalone labeled choices and registered switches require matching
//! shared evidence before the independent per-scene verification.
use super::*;
use qc::source::repository::{Measurement, tests::synthetic_repo};

const GENERATED: u32 = 37;
const REVIEWED: u32 = 45;

fn repo(id: u32) -> Vec<u8> {
    let body = if id == GENERATED {
        r#"<Model id="37" name="Test"><Parameter defaultValue="0" max="2" min="0" name="Color" stepNames="Dark,Medium,Bright" steps="3" type="comboBox" units=""/><Parameter hidden="true" name="Hidden" type="string"/></Model>"#.into()
    } else {
        let name = qc::models::model(id).unwrap().name;
        format!(
            r#"<Model id="{id}" name="{name}"><Parameter defaultValue="5" max="10" min="0" name="VOLUME" type="float" units=""/><Parameter defaultValue="0" max="1" min="0" name="BOOST" steps="2" type="switch" units=""/><Parameter defaultValue="0" max="1" min="0" name="MUTE TRIG" steps="2" type="switch" units=""/></Model>"#
        )
    };
    synthetic_repo(&format!(
        r#"<?xml version="1.0" ?><Models><Category id="0" name="Test">{body}</Category></Models>"#
    ))
}

fn blank(raw: Vec<u8>) -> Result<VacantGrid> {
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
        raw,
    )
}

fn choice(id: u32) -> (&'static str, usize, Value, f32) {
    if id == GENERATED {
        ("Color", 0, json!("Medium"), 0.5)
    } else {
        ("BOOST", 1, json!(true), 1.)
    }
}

fn measured(id: u32) -> Result<qc::Catalog> {
    measured_choice(&repo(id), id)
}

fn measured_choice(raw: &[u8], id: u32) -> Result<qc::Catalog> {
    let mut book = qc::Catalog::from_target(raw)?;
    let (key, index, display, to) = choice(id);
    let mut m = Measurement::default();
    m.settings.insert(
        key.into(),
        json!({"index":index,"insertion_normalized":0.0,
        "tested_display":display,"tested_normalized":to}),
    );
    book.add_observations(&book.target_sha()?, &device(), [(id, m)].into())?;
    Ok(book)
}

fn scene(book: &qc::Catalog, id: u32) -> Result<VerificationPlan> {
    VerificationPlan::shared_scene_batch(
        blank(repo(id))?,
        8,
        &[id],
        "shared",
        Default::default(),
        book,
    )
}

struct Choice(Receiver, u32);
impl Transport for Choice {
    fn receive(&mut self, wait: Duration) -> Result<Option<[u8; 129]>> {
        self.0.receive(wait)
    }
    fn send(&mut self, report: &[u8; 129]) -> Result<()> {
        let end = 3 + usize::from(report[1]) - 8;
        let cmd = u16::from_le_bytes([report[end], report[end + 1]]);
        if !matches!(cmd, MODEL_REPO | GRID) {
            return self.0.send(report);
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
            reply.extend(bytes(26, &repo(self.1)));
            self.0.bus.reply(cmd, reply);
            return Ok(());
        }
        let body = &raw[request.encoded_len()..];
        let (_, index, _, to) = choice(self.1);
        let board = &mut self.0;
        board.edits += 1;
        board.dirty = true;
        let cell = &mut board.grid.chains[2].models[0];
        match board.edits {
            1 => {
                assert_eq!(
                    body,
                    &[26, 10, 90, 8, 42, 4, 8, self.1 as u8, 40, 0, 112, 2]
                );
                cell.hash = self.1;
                cell.params = (0..if self.1 == GENERATED { 3 } else { 4 })
                    .map(|_| qc::preset::Param {
                        param_values: vec![ParamValue::from_float(0.); 8],
                        ..Default::default()
                    })
                    .collect();
            }
            2 => {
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
                cell.params[index].scene_mode = true;
            }
            3 | 4 => {
                let target = if board.edits == 3 { to } else { 0. };
                assert_eq!(&body[..11], &[26, 19, 90, 17, 42, 13, 18, 9, 42, 5, 21]);
                assert_eq!(&body[11..15], &target.to_le_bytes());
                assert_eq!(&body[15..], &[48, index as u8, 40, 0, 112, 2]);
                cell.params[index].param_values[0] = ParamValue::from_float(target);
            }
            _ => panic!("unexpected scene write"),
        }
        Ok(())
    }
}

#[test]
fn static_labels_and_reviewed_switches_require_both_trials() -> Result<()> {
    for id in [GENERATED, REVIEWED] {
        let book = measured(id)?;
        let bare = || qc::Catalog::from_target(&repo(id));
        assert!(scene(&bare()?, id).is_err());
        let plan = scene(&book, id)?;
        let preview = plan.review().clone();
        assert_eq!(preview["version"], 13);
        assert_eq!(preview["controls"], 1);
        let mut log = Archive::default();
        let mut board = Choice(Receiver::new(Failure::None, false)?, id);
        log.record(&mut board, plan)?;
        assert_eq!((board.0.edits, board.0.recalls), (4, 2));
        assert!(log.load(bare()?, blank(repo(id))?, &preview).is_err());
        let book = log.load(book, blank(repo(id))?, &preview)?;
        let (key, index, good, _) = choice(id);
        let row = &book.tone_models(Some(id))?["models"][0];
        let keys = if id == GENERATED {
            "scene_choice_keys"
        } else {
            "scene_switch_keys"
        };
        assert_eq!(row["catalog_session"][keys], json!([key]));
        assert!(book.scene_trial(id, index));
        let draft = crate::tone::Draft::parse(
            &serde_json::to_vec(&json!({
                "format":"rigzen.tone","version":1,"name":"Test","blocks":{"R1C1":{"id":id}}
            }))?,
            &book,
        )?;
        assert!(
            draft
                .revise(&measured(id)?, "R1C1", key, Some('B'), good.clone())
                .is_err()
        );
        assert!(
            draft
                .revise(&book, "R1C1", key, Some('B'), json!(1))
                .is_err()
        );
        let edited = draft.revise(&book, "R1C1", key, Some('B'), good)?;
        let rehearsal = crate::tone::catalog_session::rehearse(&book, &draft, &edited)?;
        assert_eq!(rehearsal["revision_requests"], 4);
        assert_eq!(rehearsal["repeat_requests"], 0);
        log.grids.remove(&7);
        assert!(log.load(measured(id)?, blank(repo(id))?, &preview).is_err());
    }
    Ok(())
}

fn measured_loader(raw: &[u8]) -> Result<qc::Catalog> {
    let mut book = qc::Catalog::from_target(raw)?;
    let mut m = Measurement::default();
    for p in book.trial(14000)?.probes {
        m.defaults.insert(
            p.key.clone(),
            json!({"index":p.index,"insertion_normalized":p.expected}),
        );
        m.settings.insert(
            p.key.clone(),
            json!({"index":p.index,"insertion_normalized":p.expected,
            "tested_display":p.tested_value(),"tested_normalized":p.target}),
        );
    }
    book.add_observations(&book.target_sha()?, &device(), [(14000, m)].into())?;
    Ok(book)
}

#[test]
fn scene_loader_pin_excludes_file_selection_and_untested_numbers() -> Result<()> {
    let raw = qc::source::repository::tests::loader_catalog();
    let plan = |book: &qc::Catalog| {
        VerificationPlan::shared_scene_batch(
            blank(raw.clone())?,
            8,
            &[14000],
            "shared",
            Default::default(),
            book,
        )
    };
    assert!(plan(&qc::Catalog::from_target(&raw)?).is_err());
    let plan = plan(&measured_loader(&raw)?)?;
    assert_eq!(plan.review()["asset_selection"], false);
    assert_eq!(plan.review()["controls"], 5);
    Ok(())
}

#[test]
fn hidden_sibling_can_exclude_a_choice_or_loader_from_scene_assignment() -> Result<()> {
    for id in [GENERATED, 14000] {
        let (category, model) = if id == GENERATED {
            (0, r#"<Parameter defaultValue="0" max="2" min="0" name="Color" stepNames="Dark,Medium,Bright" steps="3" type="comboBox" units=""/>"#.to_owned())
        } else {
            let mut controls = String::new();
            for n in 0..5 {
                controls.push_str(&format!(r#"<Parameter defaultValue="0" max="12" min="-12" name="Level{n}" type="float" units="dB"/>"#));
            }
            (14, controls)
        };
        for (link, permitted) in [
            ("", true),
            (r#"linkedSceneMode="0""#, false),
            (r#"linkedSceneMode="00""#, false),
            (r#"linkedSceneMode="100""#, false),
        ] {
            let link = if link.is_empty() {
                String::new()
            } else {
                format!(" {link}")
            };
            let raw = synthetic_repo(&format!(
                r#"<?xml version="1.0" ?><Models><Category id="{category}" name="Test"><Model id="{id}" name="Test">{model}<Parameter hidden="true"{link} name="file_name" type="string"/></Model></Category></Models>"#
            ));
            let book = if id == GENERATED {
                measured_choice(&raw, id)?
            } else {
                measured_loader(&raw)?
            };
            let plan = VerificationPlan::shared_scene_batch(
                blank(raw)?,
                8,
                &[id],
                "shared",
                Default::default(),
                &book,
            );
            assert_eq!(plan.is_ok(), permitted, "model {id}, link {link}");
        }
    }
    Ok(())
}
