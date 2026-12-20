//! Independent interpretation of the exact Looper X insertion and
//! scalar packets. No real QC or saved observations are used.
use super::*;
use crate::tone::{Draft, catalog_session};
use std::collections::BTreeMap;

fn catalog() -> Result<qc::Catalog> {
    qc::Catalog::from_target(&qc::Catalog::synthetic_looper_repo())
}

fn blank() -> Result<VacantGrid> {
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
        qc::Catalog::synthetic_looper_repo(),
    )
}

fn preview(key: &str) -> Result<VerificationPlan> {
    VerificationPlan::looper_menu(blank()?, 8, 27000, key, Isolation::default())
}

struct Looper {
    receiver: Receiver,
    legacy_numeric: bool,
    // After this request, change one extra parameter without permission.
    drift: Option<(usize, usize)>,
    writes: Vec<(usize, f32)>,
}

impl Looper {
    fn new(drift: Option<(usize, usize)>) -> Result<Self> {
        Ok(Self {
            receiver: Receiver::new(Failure::None, false)?,
            legacy_numeric: false,
            drift,
            writes: vec![],
        })
    }

    fn apply(&mut self, body: &[u8]) -> Result<()> {
        self.receiver.edits += 1;
        self.receiver.dirty = true;
        let cell = &mut self.receiver.grid.chains[2].models[0];
        if cell.hash == 0 {
            assert_eq!(
                body,
                &[26, 12, 90, 10, 42, 6, 8, 248, 210, 1, 40, 0, 112, 2]
            );
            cell.hash = 27000;
            cell.params = (0..24)
                .map(|i| {
                    let value = match i {
                        8 | 9 | 11 | 13 | 14 | 15 | 16 => 1.,
                        12 => ((-40.0_f64 + 60.) / 60.).powf(1.8018) as f32,
                        _ => 0.,
                    };
                    qc::preset::Param {
                        param_values: vec![ParamValue::from_float(value); 8],
                        expression: Some(0),
                        expression_min: Some(0.),
                        expression_max: Some(1.),
                        ..Default::default()
                    }
                })
                .collect();
            let mask = &mut self.receiver.grid.bypass[2].columns[0];
            mask.scene_mode = Some(false);
            mask.scenes = vec![qc::preset::Flag { bypass: false }; 8];
        } else {
            assert_eq!(&body[..11], &[26, 19, 90, 17, 42, 13, 18, 9, 42, 5, 21]);
            let value = f32::from_le_bytes(body[11..15].try_into()?);
            let index = body[16];
            assert_eq!(&body[15..], &[48, index, 40, 0, 112, 2]);
            if self.legacy_numeric {
                assert!(matches!(index, 8 | 9 | 12));
            } else {
                assert!(matches!(index, 13..=16 | 18 | 20..=22));
            }
            self.writes.push((index.into(), value));
            cell.params[usize::from(index)]
                .param_values
                .fill(ParamValue::from_float(value));
        }
        if let Some((n, index)) = self.drift
            && n == self.receiver.edits
        {
            cell.params[index]
                .param_values
                .fill(ParamValue::from_float(0.5));
        }
        Ok(())
    }
}

impl Transport for Looper {
    fn receive(&mut self, wait: Duration) -> Result<Option<[u8; 129]>> {
        self.receiver.receive(wait)
    }
    fn send(&mut self, report: &[u8; 129]) -> Result<()> {
        let end = 3 + usize::from(report[1]) - 8;
        let command = u16::from_le_bytes([report[end], report[end + 1]]);
        let raw = &report[3..end];
        if command == MODEL_REPO {
            let request = Request::decode(raw)?;
            assert_eq!(request.action, READ);
            let mut reply = Request {
                action: UPDATE,
                id: request.id,
            }
            .encode_to_vec();
            reply.extend(bytes(26, &qc::Catalog::synthetic_looper_repo()));
            self.receiver.bus.reply(command, reply);
            return Ok(());
        }
        if command == GRID {
            let request = Request::decode(raw)?;
            assert_eq!(request.action, UPDATE);
            return self.apply(&raw[request.encoded_len()..]);
        }
        self.receiver.send(report)
    }
}

#[derive(Default, Clone)]
struct Archive {
    plan: Value,
    rows: Vec<Value>,
    grids: BTreeMap<usize, Vec<u8>>,
}

impl Archive {
    fn record(&mut self, key: &str, board: &mut Looper) -> Result<Value> {
        self.record_plan(preview(key)?, board)
    }
    fn record_plan(&mut self, plan: VerificationPlan, board: &mut Looper) -> Result<Value> {
        self.plan = plan.review().clone();
        let id = self.plan["plan_id"].as_str().unwrap();
        verify_models(board, plan.approve(id)?, |mut row, grid| {
            let n = self.rows.len() + 1;
            row["sequence"] = n.into();
            if let Some(data) = grid {
                self.grids.insert(n, data.to_vec());
                row["file"] = format!("grid-{n:06}.pb").into();
            }
            self.rows.push(row);
            Ok(())
        })
    }
    fn replay(&self, catalog: qc::Catalog) -> Result<qc::Catalog> {
        let mut journal = vec![];
        for event in &self.rows {
            serde_json::to_writer(&mut journal, event)?;
            journal.push(b'\n');
        }
        catalog.with_trials(blank()?, &serde_json::to_vec(&self.plan)?, &journal, |n| {
            self.grids.get(&n).cloned().context("missing Looper X grid")
        })
    }
}

fn draft(c: &qc::Catalog) -> Result<Draft> {
    Draft::parse(
        br#"{"format":"rigzen.tone","version":1,"name":"Test","blocks":{"R1C1":{"id":27000}}}"#,
        c,
    )
}

#[test]
fn looper_trial_scope_rejects_ordinary_sweeps_wrong_model_name_or_stale_approval() -> Result<()> {
    let review = preview("RECORD MODE")?.review().clone();
    assert_eq!(review["cell"], "R3C1");
    assert_eq!(review["model"], 27000);
    assert_eq!(review["max_bypass_writes"], 0);
    assert_eq!(review["looper_transport"], false);
    assert_eq!(review["audio_playback"], false);
    assert_eq!(review["port_writes"], 0);
    assert_eq!(review["selection_requests"], 2);
    let id = review["plan_id"].as_str().unwrap();
    assert!(preview("PUNCH MODE")?.approve(id).is_err());
    assert!(
        VerificationPlan::looper_menu(blank()?, 9, 27000, "RECORD MODE", Default::default())?
            .approve(id)
            .is_err()
    );
    assert!(
        VerificationPlan::looper_menu(blank()?, 7, 27000, "RECORD MODE", Default::default())
            .is_err()
    );
    assert!(
        VerificationPlan::looper_menu(blank()?, 8, 37, "RECORD MODE", Default::default()).is_err()
    );
    assert!(VerificationPlan::extended(blank()?, 8, &[27000], 0, Default::default()).is_err());
    assert!(
        VerificationPlan::scene_control(blank()?, 8, 27000, "RECORD MODE", Default::default())
            .is_err()
    );
    let numeric = VerificationPlan::new(blank()?, 8, &[27000], 0, false, Default::default())?;
    assert_eq!(numeric.review()["max_control_tests"], 3);
    assert!(numeric.approve(id).is_err());
    for key in [
        "RECORD OVERDUB",
        "PLAY STOP",
        "UNDO",
        "DUPLICATE",
        "ONE SHOT",
        "HALF SPEED",
        "PUNCH",
        "REVERSE",
        "ROUTING MODE",
        "MIDI CLOCK START",
        "HIGH PASS",
        "LOW PASS",
        "bypass",
        "PLAYBACK LEVEL (dB)",
        "RECORD MODE ",
        "record mode",
        "13",
        "",
    ] {
        assert!(preview(key).is_err(), "accepted {key}");
    }
    Ok(())
}

#[test]
fn looper_requires_separate_complete_change_and_restore_for_every_choice_of_each_menu() -> Result<()>
{
    let mut book = catalog()?;
    let model = &book.tone_models(Some(27000))?["models"][0];
    assert_eq!(model["looper"]["trial_menus"].as_array().unwrap().len(), 8);
    assert_eq!(model["looper"]["connected_menus"], false);
    let mut total = 0;
    for (index, key, last, alternate) in [
        (13, "RECORD MODE", 1, "Momentary"),
        (14, "OVERDUB MODE", 1, "Momentary"),
        (15, "DUPLICATE MODE", 1, "Free"),
        (16, "PUNCH MODE", 1, "Momentary"),
        (18, "QUANTIZE", 9, "16 Beats"),
        (20, "PRE ROLL", 3, "4 BARS"),
        (21, "METRONOME MUTE", 1, "UNMUTE"),
        (22, "REC. LENGTH", 32, "32 BARS"),
    ] {
        let before = draft(&book)?;
        let request = before.revise(&book, "R1C1", key, None, json!(alternate))?;
        assert!(catalog_session::rehearse(&book, &before, &request).is_err());
        let mut board = Looper::new(None)?;
        let mut log = Archive::default();
        let result = log.record(key, &mut board)?;
        assert_eq!(result["changes_and_restorations"], last);
        assert_eq!(log.plan["grid_requests"], 2 * last + 1);
        assert_eq!(board.writes.len(), 2 * last);
        for (n, &pair) in board.writes.as_chunks::<2>().0.iter().enumerate() {
            let (initial, target) = if index < 17 {
                (1., 0.)
            } else {
                (0., (n + 1) as f32 / last as f32)
            };
            assert_eq!(pair, [(index, target), (index, initial)]);
        }
        total += last;
        assert_eq!(
            (
                board.receiver.recalls,
                board.receiver.position,
                board.receiver.dirty
            ),
            (2, 7, false)
        );
        book = log.replay(book)?;
        let first = draft(&book)?;
        let edit = first.revise(&book, "R1C1", key, None, json!(alternate))?;
        let replay = catalog_session::rehearse(&book, &first, &edit)?;
        assert_eq!(replay["revision_requests"], 1);
        assert_eq!(replay["repeat_requests"], 0);
        assert_eq!(replay["collateral_rejected"], true);
        assert_eq!(replay["hardware_verified"], false);
        assert!(
            first
                .revise(&book, "R1C1", key, Some('B'), json!(alternate))
                .is_err()
        );
        assert!(first.revise(&book, "R1C1", key, None, json!(0)).is_err());
        assert!(
            first
                .revise(&book, "R1C1", key, None, json!(format!("{alternate} ")))
                .is_err()
        );
    }
    assert_eq!(total, 49);
    let model = &book.tone_models(Some(27000))?["models"][0];
    let scope = &model["catalog_session"];
    assert_eq!(
        model["looper"]["connected_menu_keys"]
            .as_array()
            .unwrap()
            .len(),
        8
    );
    assert_eq!(scope["shared_extended"], 8);
    assert_eq!(scope["extended_candidates"], 0);
    assert_eq!(scope["shared_bypass"], false);
    assert_eq!(scope["shared_numeric"], 3);
    assert_eq!(scope["requires_numeric_trial"], true);
    assert_eq!(book.unverified_numeric_keys(27000)?.len(), 3);
    assert_eq!(scope["scenes"], false);
    let first = draft(&book)?;
    for (key, value) in [("THRESHOLD (dB)", json!(-30)), ("bypass", json!(true))] {
        let next = first.revise(&book, "R1C1", key, None, value)?;
        assert!(catalog_session::rehearse(&book, &first, &next).is_err());
    }
    let portable = qc::Catalog::load(&book.encode()?)?;
    assert!(!portable.has_model_trials());
    assert!(portable.trial_for_schema(27000, 6)?.probes.is_empty());
    Ok(())
}

#[test]
fn looper_numeric_and_menu_evidence_merge_in_either_order_without_expanding_other_menus()
-> Result<()> {
    let mut numeric = Archive::default();
    let mut board = Looper::new(None)?;
    board.legacy_numeric = true;
    numeric.record_plan(
        VerificationPlan::new(blank()?, 8, &[27000], 0, false, Default::default())?,
        &mut board,
    )?;
    let mut menu = Archive::default();
    menu.record("RECORD MODE", &mut Looper::new(None)?)?;
    let menu_only = menu.replay(catalog()?)?;
    let before =
        VerificationPlan::unverified(blank()?, 8, &[27000], Default::default(), &menu_only)?;
    assert_eq!(before.review()["max_control_tests"], 3);
    for book in [
        numeric.replay(menu_only)?,
        menu.replay(numeric.replay(catalog()?)?)?,
    ] {
        assert!(book.unverified_numeric_keys(27000)?.is_empty());
        let first = draft(&book)?;
        let settings = first
            .revise(&book, "R1C1", "RECORD MODE", None, json!("Momentary"))?
            .revise(&book, "R1C1", "THRESHOLD (dB)", None, json!(-25.0))?;
        catalog_session::Start::validate_request(&settings, &book)?;
        let result = catalog_session::rehearse(&book, &first, &settings)?;
        assert_eq!(result["revision_requests"], 2);
        assert_eq!(result["repeat_requests"], 0);
        let blocked = settings.revise(&book, "R1C1", "PUNCH MODE", None, json!("Momentary"))?;
        assert!(catalog_session::Start::validate_request(&blocked, &book).is_err());
        let matrix = book.regression(1, true)?;
        assert_eq!(matrix["rehearsed_numeric_controls"], 3);
        assert_eq!(matrix["rehearsed_extended_controls"], 1);
    }
    Ok(())
}

#[test]
fn looper_stops_immediately_on_unsafe_insertion_change_or_reversal() -> Result<()> {
    for fault in [
        (1, 0),
        (1, 17),
        (1, 19),
        (1, 16),
        (1, 23),
        (2, 12),
        (3, 13),
        (4, 1),
        (5, 20),
    ] {
        let mut board = Looper::new(Some(fault))?;
        let mut log = Archive::default();
        assert!(log.record("QUANTIZE", &mut board).is_err());
        assert_eq!(board.receiver.edits, fault.0);
        assert_eq!(board.receiver.recalls, 0);
        assert!(log.replay(catalog()?).is_err());
    }
    Ok(())
}

#[test]
fn looper_replay_rejects_tampered_review_requests_readbacks_or_incomplete_return() -> Result<()> {
    let mut archive = Archive::default();
    archive.record("PRE ROLL", &mut Looper::new(None)?)?;
    archive.replay(catalog()?)?;
    for mutation in 0..13 {
        let mut bad = archive.clone();
        match mutation {
            0 => bad.plan["choices"][1]["label"] = "2 BARS".into(),
            1 => bad.plan["index"] = 19.into(),
            2 => bad.rows[4]["request_sha256"] = "altered".into(),
            3 => bad.rows[5]["task"]["index"] = 17.into(),
            4 => bad.grids.get_mut(&5).unwrap().push(0),
            5 => bad.grids.get_mut(&7).unwrap().push(0),
            6 => {
                bad.grids.remove(&3);
            }
            7 => {
                bad.rows.pop();
            }
            8 => {
                bad.rows.push(json!({}));
            }
            9 => {
                bad.rows.truncate(7);
            }
            10 => bad.rows[6]["request_sequence"] = 1.into(),
            11 => bad.rows[0]["plan_id"] = "changed".into(),
            _ => {
                let n = bad.rows.len() - 1;
                bad.grids.get_mut(&n).unwrap().push(0);
            }
        }
        assert!(
            bad.replay(catalog()?).is_err(),
            "accepted journal mutation {mutation}"
        );
    }
    let mut other = catalog()?;
    let digest = other.target_sha()?;
    other.add_observations(&digest, &crate::digest(b"other"), BTreeMap::new())?;
    assert!(archive.replay(other).is_err());
    Ok(())
}
