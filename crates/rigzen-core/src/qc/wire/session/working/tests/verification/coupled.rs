//! Synthetic receiver exercises both coupled selectors without touching hardware.
use super::*;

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
        qc::Catalog::synthetic_multivoicer_repo(),
    )
}

fn preview(key: &str) -> Result<VerificationPlan> {
    VerificationPlan::coupled_selector(blank()?, 8, 18012, key, Isolation::default())
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Response {
    #[default]
    Exact,
    Retain,
    RestoreDrift,
    WrongDefault,
    LinkedVoice,
    PartialReturn,
    OtherControl,
    OtherMetadata,
    UnknownDelivery,
}

struct Board {
    inner: Receiver,
    response: Response,
    writes: Vec<(u8, f32)>,
}

impl Board {
    fn new(response: Response) -> Result<Self> {
        Ok(Self {
            inner: Receiver::new(Failure::None, false)?,
            response,
            writes: vec![],
        })
    }

    // Interpret requests independently from the projection and menu encoder.
    fn edit(&mut self, body: &[u8]) -> Result<()> {
        self.inner.edits += 1;
        self.inner.dirty = true;
        let cell = &mut self.inner.grid.chains[2].models[0];
        if self.inner.edits == 1 {
            assert_eq!(
                body,
                &[26, 12, 90, 10, 42, 6, 8, 220, 140, 1, 40, 0, 112, 2]
            );
            cell.hash = 18012;
            cell.params = (0..57)
                .map(|i| {
                    let value = match i {
                        49 | 5 | 11 | 17 | 23 => 1.,
                        50 => 0.,
                        7 | 19 => 18. / 28.,
                        13 => 16. / 28.,
                        25 => 0.75,
                        _ => 0.5,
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
            if self.response == Response::WrongDefault {
                cell.params[7]
                    .param_values
                    .fill(ParamValue::from_float(0.5));
            }
            let mask = &mut self.inner.grid.bypass[2].columns[0];
            mask.scene_mode = Some(false);
            mask.scenes = vec![qc::preset::Flag { bypass: false }; 8];
            return Ok(());
        }
        assert_eq!(&body[..11], &[26, 19, 90, 17, 42, 13, 18, 9, 42, 5, 21]);
        let value = f32::from_le_bytes(body[11..15].try_into()?);
        let index = body[16];
        assert_eq!(&body[15..], &[48, index, 40, 0, 112, 2]);
        self.writes.push((index, value));
        if self.response == Response::UnknownDelivery {
            anyhow::bail!("simulated unknown delivery")
        }
        if self.inner.edits > 3 {
            let (expected, original) =
                [(7, 18. / 28.), (13, 16. / 28.), (19, 18. / 28.), (25, 0.75)]
                    [self.inner.edits - 4];
            assert_eq!((index, value), (expected, original));
            cell.params[index as usize]
                .param_values
                .fill(ParamValue::from_float(value));
            if self.response == Response::RestoreDrift && index == 13 {
                cell.params[7].param_values[6] = ParamValue::from_float(0.75);
            }
            return Ok(());
        }
        let off = self.inner.edits == 3;
        let (first, values) = match index {
            49 => {
                assert_eq!(value, if off { 1. } else { 25. / 26. });
                (
                    7,
                    if off {
                        [18. / 28., 16. / 28., 18. / 28., 0.75]
                    } else {
                        [0.75, 0., 0.25, 1.]
                    },
                )
            }
            50 => {
                assert_eq!(value, if off { 0. } else { 1. / 17. });
                (5, if off { [1.; 4] } else { [0.; 4] })
            }
            _ => panic!("trial sent a non-selector write"),
        };
        cell.params[index as usize]
            .param_values
            .fill(ParamValue::from_float(value));
        for (i, n) in values.into_iter().enumerate() {
            if !off
                || !(matches!(self.response, Response::Retain | Response::RestoreDrift)
                    || self.response == Response::PartialReturn && i == 3)
            {
                cell.params[first + i * 6]
                    .param_values
                    .fill(ParamValue::from_float(n));
            }
        }
        match self.response {
            Response::LinkedVoice => {
                cell.params[first].param_values[7] = ParamValue::from_float(0.3)
            }
            Response::OtherControl => cell.params[32]
                .param_values
                .fill(ParamValue::from_float(0.9)),
            Response::OtherMetadata => self.inner.grid.scene_colors[1] += 1,
            _ => (),
        }
        Ok(())
    }
}

impl Transport for Board {
    fn receive(&mut self, wait: Duration) -> Result<Option<[u8; 129]>> {
        self.inner.receive(wait)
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
            reply.extend(bytes(26, &qc::Catalog::synthetic_multivoicer_repo()));
            self.inner.bus.reply(command, reply);
            return Ok(());
        }
        if command == GRID {
            let request = Request::decode(raw)?;
            assert_eq!(request.action, UPDATE);
            return self.edit(&raw[request.encoded_len()..]);
        }
        self.inner.send(report)
    }
}

#[derive(Default, Clone)]
struct Journal {
    review: Value,
    records: Vec<Value>,
    grids: std::collections::BTreeMap<usize, Vec<u8>>,
}
impl Journal {
    fn run(&mut self, key: &str, board: &mut Board) -> Result<Value> {
        self.record(preview(key)?, board)
    }
    fn record(&mut self, plan: VerificationPlan, board: &mut Board) -> Result<Value> {
        self.review = plan.review().clone();
        let id = self.review["plan_id"].as_str().unwrap();
        verify_models(board, plan.approve(id)?, |mut event, grid| {
            let seq = self.records.len() + 1;
            event["sequence"] = seq.into();
            if let Some(data) = grid {
                self.grids.insert(seq, data.to_vec());
                event["file"] = format!("grid-{seq:06}.pb").into();
            }
            self.records.push(event);
            Ok(())
        })
    }
    fn replay(&self, catalog: qc::Catalog) -> Result<qc::Catalog> {
        let mut journal = vec![];
        for row in &self.records {
            serde_json::to_writer(&mut journal, row)?;
            journal.push(b'\n');
        }
        catalog.with_trials(
            blank()?,
            &serde_json::to_vec(&self.review)?,
            &journal,
            |n| {
                self.grids
                    .get(&n)
                    .cloned()
                    .context("missing synthetic grid")
            },
        )
    }
}

fn catalog() -> Result<qc::Catalog> {
    qc::Catalog::from_target(&qc::Catalog::synthetic_multivoicer_repo())
}

#[test]
fn coupled_selector_retained_trial_requires_the_matching_proof_and_exact_reversal() -> Result<()> {
    let trial = |key: &str, prior: &qc::Catalog| {
        VerificationPlan::restore_retained(blank()?, 8, 18012, key, Isolation::default(), prior)
    };
    assert!(trial("VOICING", &catalog()?).is_err());
    let mut prior = Journal::default();
    prior.run("VOICING", &mut Board::new(Response::Exact)?)?;
    assert!(trial("VOICING", &prior.replay(catalog()?)?).is_err());
    let mut prior = Journal::default();
    prior.run("VOICING", &mut Board::new(Response::Retain)?)?;
    let proven = prior.replay(catalog()?)?;
    assert!(trial("MIDI CH", &proven).is_err());
    let plan = trial("VOICING", &proven)?;
    assert_eq!(plan.review()["dependent_writes"], 4);
    assert_eq!(plan.review()["max_parameter_writes"], 6);
    assert_ne!(plan.review()["plan_id"], prior.review["plan_id"]);
    let mut run = Journal::default();
    let mut board = Board::new(Response::Retain)?;
    let result = run.record(plan, &mut board)?;
    assert_eq!(result["off_restored_group"], false);
    assert_eq!(result["direct_restoration_verified"], true);
    assert_eq!(result["saved_preset_writes"], 0);
    assert_eq!(
        board.writes.iter().map(|r| r.0).collect::<Vec<_>>(),
        [49, 49, 7, 13, 19, 25]
    );
    assert_eq!(board.inner.recalls, 2);
    assert!(!board.inner.dirty);
    assert!(run.replay(catalog()?).is_err());
    let catalog_with_both = run.replay(prior.replay(catalog()?)?)?;
    let models = catalog_with_both.tone_models(Some(18012))?;
    let proof = &models["models"][0]["coupled_settings"]["isolated_trials"]["VOICING"];
    assert_eq!(proof["off_restored_group"], false);
    assert_eq!(proof["direct_restoration_verified"], true);
    for (response, writes) in [
        (Response::Exact, 2),
        (Response::PartialReturn, 2),
        (Response::RestoreDrift, 4),
    ] {
        let mut failed = Journal::default();
        let mut board = Board::new(response)?;
        assert!(
            failed
                .record(trial("VOICING", &proven)?, &mut board)
                .is_err()
        );
        assert_eq!(board.writes.len(), writes);
        assert_eq!(board.inner.recalls, 0);
        assert!(failed.replay(prior.replay(catalog()?)?).is_err());
    }
    run.review["prior_journal_sha256"] = "wrong".into();
    assert!(run.replay(prior.replay(catalog()?)?).is_err());
    Ok(())
}

#[test]
fn coupled_selector_exercises_only_one_address_then_checks_every_scene_and_return() -> Result<()> {
    for (key, index) in [("VOICING", 49), ("MIDI CH", 50)] {
        let mut evidence = catalog()?;
        for response in [Response::Exact, Response::Retain] {
            let mut board = Board::new(response)?;
            let mut log = Journal::default();
            let result = log.run(key, &mut board)?;
            assert_eq!(
                board.writes.iter().map(|p| p.0).collect::<Vec<_>>(),
                [index, index]
            );
            assert_eq!(board.inner.recalls, 2);
            assert_eq!(board.inner.position, 7);
            assert!(!board.inner.dirty);
            assert_eq!(result["off_restored_group"], response == Response::Exact);
            assert_eq!(result["saved_preset_writes"], 0);
            assert_eq!(result["clean_blank"], true);
            let replayed = log.replay(catalog()?)?;
            let discovery = replayed.tone_models(Some(18012))?;
            let group = &discovery["models"][0]["coupled_settings"];
            assert_eq!(
                group["isolated_trials"][key]["off_restored_group"],
                response == Response::Exact
            );
            assert_eq!(group["device_write_allowed"], false);
            if response == Response::Exact {
                evidence = replayed;
            } else {
                assert!(log.replay(evidence).is_err());
                break;
            }
            let mut corrupt = log.clone();
            corrupt.records.pop();
            assert!(corrupt.replay(catalog()?).is_err());
            let mut corrupt = log.clone();
            corrupt.grids.get_mut(&5).unwrap().push(0);
            assert!(corrupt.replay(catalog()?).is_err());
            let mut corrupt = log.clone();
            corrupt.records[4]["request_sha256"] = "wrong".into();
            assert!(corrupt.replay(catalog()?).is_err());
            let mut corrupt = log.clone();
            corrupt.review["fields"][2]["from_bits"] = 0.into();
            assert!(corrupt.replay(catalog()?).is_err());
        }
    }
    Ok(())
}

#[test]
fn coupled_selector_drift_and_uncertain_delivery_halt_before_any_other_request() -> Result<()> {
    for (response, count) in [
        (Response::WrongDefault, 0),
        (Response::LinkedVoice, 1),
        (Response::OtherControl, 1),
        (Response::OtherMetadata, 1),
        (Response::UnknownDelivery, 1),
        (Response::PartialReturn, 2),
    ] {
        let mut board = Board::new(response)?;
        let mut log = Journal::default();
        assert!(log.run("VOICING", &mut board).is_err());
        assert_eq!(board.writes.len(), count);
        assert_eq!(board.inner.recalls, 0);
        assert!(log.replay(catalog()?).is_err());
    }
    Ok(())
}

#[test]
fn coupled_selector_requires_exact_model_selector_and_blank_pair() -> Result<()> {
    let voicing = preview("VOICING")?;
    let midi = preview("MIDI CH")?;
    assert_eq!(voicing.review()["saved_preset_writes"], 0);
    assert_eq!(voicing.review()["dependent_writes"], 0);
    assert_eq!(voicing.review()["fields"][0]["index"], 49);
    assert_eq!(midi.review()["fields"][0]["index"], 50);
    assert!(
        midi.approve(voicing.review()["plan_id"].as_str().unwrap())
            .is_err()
    );
    assert!(preview("V1 INTERVAL").is_err());
    assert!(
        VerificationPlan::coupled_selector(blank()?, 7, 18012, "VOICING", Isolation::default())
            .is_err()
    );
    assert!(
        VerificationPlan::coupled_selector(blank()?, 8, 18013, "MIDI CH", Isolation::default())
            .is_err()
    );
    Ok(())
}
