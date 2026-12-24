//! Interpret the assignment and the two scene A edits independently of the
//! sparse encoder. The common receiver handles insertion, polling and recall.
use super::*;
use std::collections::BTreeMap;
mod bypass;
mod effects;
mod polarity;
mod shared;
mod sync;
mod two_switch;

fn preview() -> Result<VerificationPlan> {
    VerificationPlan::scene_control(start(false)?, 8, 37, "Level (dB)", Isolation::default())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fault {
    None,
    OtherParameter,
    OtherScene,
    BrokenRestore,
}

struct Board {
    inner: Receiver,
    fault: Fault,
}

impl Transport for Board {
    fn receive(&mut self, wait: Duration) -> Result<Option<[u8; 129]>> {
        self.inner.receive(wait)
    }

    fn send(&mut self, report: &[u8; 129]) -> Result<()> {
        let end = 3 + usize::from(report[1]) - 8;
        let command = u16::from_le_bytes([report[end], report[end + 1]]);
        if command != GRID || self.inner.edits == 0 {
            return self.inner.send(report);
        }
        let raw = &report[3..end];
        let request = Request::decode(raw)?;
        assert_eq!(request.action, UPDATE);
        assert!(request.id > 0);
        let body = &raw[request.encoded_len()..];
        self.inner.edits += 1;
        let params = &mut self.inner.grid.chains[2].models[0].params;
        match self.inner.edits {
            2 => {
                // Assign parameter zero in R3C1 without a value.
                assert_eq!(
                    body,
                    &[26, 14, 90, 12, 42, 8, 18, 4, 32, 1, 48, 0, 40, 0, 112, 2]
                );
                params[usize::from(self.fault == Fault::OtherParameter)].scene_mode = true;
            }
            3 | 4 => {
                // The fixture's 0 dB normalizes to 0.25. Its -0.24 dB
                // probe is the same as the shared-control trial.
                assert!(params[0].scene_mode);
                assert_eq!(&body[..11], &[26, 19, 90, 17, 42, 13, 18, 9, 42, 5, 21]);
                assert_eq!(&body[15..], &[48, 0, 40, 0, 112, 2]);
                let value = f32::from_le_bytes(body[11..15].try_into()?);
                let restoring = self.inner.edits == 4;
                assert_eq!(value, if restoring { 0.25 } else { 0.2401 });
                params[0].param_values[0] = ParamValue::from_float(value);
                if self.fault == Fault::OtherScene {
                    params[0].param_values[7] = ParamValue::from_float(value);
                }
                if restoring && self.fault == Fault::BrokenRestore {
                    params[0].scene_mode = false;
                }
            }
            _ => panic!("unexpected scene trial write"),
        }
        Ok(())
    }
}

#[derive(Clone, Default)]
struct Archive {
    rows: Vec<Value>,
    grids: BTreeMap<usize, Vec<u8>>,
}

impl Archive {
    fn run(&mut self, board: &mut Board) -> Result<Value> {
        self.record(board, preview()?)
    }

    fn record(&mut self, board: &mut impl Transport, p: VerificationPlan) -> Result<Value> {
        let id = p.review()["plan_id"].as_str().unwrap().to_owned();
        verify_models(board, p.approve(&id)?, |mut event, grid| {
            let n = self.rows.len() + 1;
            event["sequence"] = n.into();
            if let Some(bytes) = grid {
                event["file"] = format!("grid-{n:06}.pb").into();
                self.grids.insert(n, bytes.to_vec());
            }
            self.rows.push(event);
            Ok(())
        })
    }

    fn replay(&self, book: qc::Catalog, source: VacantGrid) -> Result<qc::Catalog> {
        self.load(book, source, preview()?.review())
    }

    fn load(&self, book: qc::Catalog, source: VacantGrid, review: &Value) -> Result<qc::Catalog> {
        let mut journal = vec![];
        for row in &self.rows {
            serde_json::to_writer(&mut journal, row)?;
            journal.push(b'\n');
        }
        book.with_trials(source, &serde_json::to_vec(review)?, &journal, |n| {
            self.grids.get(&n).cloned().context("missing scene grid")
        })
    }
}

fn catalog() -> Result<qc::Catalog> {
    qc::Catalog::from_target(&verification_catalog())
}

#[test]
fn exact_assignment_and_scene_a_reversal_are_scoped_to_one_parameter_and_device() -> Result<()> {
    let p = preview()?;
    let review = p.review();
    assert_eq!(review["cell"], "R3C1");
    assert_eq!(review["index"], 0);
    assert_eq!(review["scene"], "A");
    assert_eq!(review["grid_requests"], 4);
    assert_eq!(review["selection_requests"], 2);
    assert!(p.approve("stale").is_err());
    for (id, key) in [(37, "Level"), (37, "Hidden"), (38, "Level (dB)")] {
        assert!(
            VerificationPlan::scene_control(start(false)?, 8, id, key, Isolation::default())
                .is_err()
        );
    }
    let mut board = Board {
        inner: Receiver::new(Failure::None, false)?,
        fault: Fault::None,
    };
    let mut proof = Archive::default();
    let result = proof.run(&mut board)?;
    assert_eq!(result["other_scenes_preserved"], 7);
    assert_eq!(result["value_restored"], true);
    assert_eq!(result["saved_preset_writes"], 0);
    assert_eq!(result["directory_unchanged"], true);
    let qc = &board.inner;
    assert_eq!(
        (qc.edits, qc.recalls, qc.position, qc.dirty),
        (4, 2, 7, false)
    );
    assert_eq!(qc.grid.encode_to_vec(), start(false)?.working_grid());
    let book = proof.replay(catalog()?, start(false)?)?;
    assert!(book.scene_trial(37, 0));
    assert!(!book.scene_trial(37, 1) && !book.scene_trial(38, 0));
    assert!(!book.has_model_trials());
    assert!(!qc::Catalog::load(&book.encode()?)?.scene_trial(37, 0));
    book.check_trial_device(&device())?;
    let other = digest(b"another unit");
    assert!(book.check_trial_device(&other).is_err());
    let foreign = VacantGrid::new(
        Observation {
            device: other.clone(),
            observed_us: 1,
            position: 7,
            active_scene: 0,
            dirty: false,
        },
        buffer(0)?.encode_to_vec(),
        listing(),
        verification_catalog(),
    )?;
    assert!(proof.replay(catalog()?, foreign).is_err());
    let mut pinned = catalog()?;
    let fingerprint = pinned.target_sha()?;
    pinned.add_observations(&fingerprint, &other, BTreeMap::new())?;
    assert!(proof.replay(pinned, start(false)?).is_err());
    let different = qc::Catalog::from_target(&qc::source::repository::tests::structure_catalog())?;
    assert!(proof.replay(different, start(false)?).is_err());
    Ok(())
}

#[test]
fn a_scene_batch_requires_every_receipt_and_correct_scope() -> Result<()> {
    let batch =
        || VerificationPlan::scene_batch(start(false)?, 8, &[37], "all", Default::default());
    let test = batch()?;
    let review = test.review().clone();
    assert_eq!(review["controls"], 1);
    assert_eq!(review["selection_requests"], 2);
    for (ids, kind) in [
        (&[][..], "all"),
        (&[37, 37], "numeric"),
        (&[37], "other"),
        (&[38], "numeric"),
        (&[37], "switches"),
    ] {
        assert!(
            VerificationPlan::scene_batch(start(false)?, 8, ids, kind, Default::default()).is_err()
        );
    }
    assert!(
        VerificationPlan::scene_batch(start(true)?, 8, &[37], "all", Default::default()).is_err()
    );
    assert!(
        batch()?
            .approve(preview()?.review()["plan_id"].as_str().unwrap())
            .is_err()
    );
    let mut board = Board {
        inner: Receiver::new(Failure::None, false)?,
        fault: Fault::None,
    };
    let mut archive = Archive::default();
    let answer = verify_models(
        &mut board,
        test.approve(review["plan_id"].as_str().unwrap())?,
        |mut row, bytes| {
            let n = archive.rows.len() + 1;
            row["sequence"] = n.into();
            if let Some(bytes) = bytes {
                row["file"] = format!("grid-{n:06}.pb").into();
                archive.grids.insert(n, bytes.to_vec());
            }
            archive.rows.push(row);
            Ok(())
        },
    )?;
    assert_eq!(answer["verified"][0]["keys"], json!(["Level (dB)"]));
    let replay = |a: &Archive, r: &Value| -> Result<_> {
        let journal = a
            .rows
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        catalog()?.with_trials(
            start(false)?,
            &serde_json::to_vec(r)?,
            journal.as_bytes(),
            |n| a.grids.get(&n).cloned().context("missing grid"),
        )
    };
    assert!(replay(&archive, &review)?.scene_trial(37, 0));
    let mut altered = review.clone();
    altered["kind"] = "numeric".into();
    assert!(replay(&archive, &altered).is_err());
    archive.rows.pop();
    assert!(replay(&archive, &review).is_err());
    Ok(())
}

#[test]
fn wrong_address_an_extra_scene_or_a_bad_reversal_stops_before_recall() -> Result<()> {
    for (fault, writes) in [
        (Fault::OtherParameter, 2),
        (Fault::OtherScene, 3),
        (Fault::BrokenRestore, 4),
    ] {
        let mut board = Board {
            inner: Receiver::new(Failure::None, false)?,
            fault,
        };
        let mut proof = Archive::default();
        assert!(proof.run(&mut board).is_err());
        assert_eq!((board.inner.edits, board.inner.recalls), (writes, 0));
        assert!(proof.replay(catalog()?, start(false)?).is_err());
    }
    Ok(())
}

#[test]
fn replay_checks_the_exact_packet_grid_and_completion_even_with_consistent_hashes() -> Result<()> {
    let mut proof = Archive::default();
    proof.run(&mut Board {
        inner: Receiver::new(Failure::None, false)?,
        fault: Fault::None,
    })?;
    let replay = |a: &Archive| a.replay(catalog()?, start(false)?);
    assert!(replay(&proof)?.scene_trial(37, 0));
    let mut short = proof.clone();
    assert_eq!(
        short.rows.pop().unwrap()["format"],
        "rigzen.qc.scene-control.result"
    );
    assert!(replay(&short).is_err());
    let mut extra = proof.clone();
    extra.rows.push(json!({"sequence":extra.rows.len()+1}));
    assert!(replay(&extra).is_err());
    let assignment = proof
        .rows
        .iter()
        .position(|e| e["observed"] == "scene_control_readback" && e["task"]["action"] == "assign")
        .unwrap();
    let mut redirected = proof.clone();
    for row in &mut redirected.rows[assignment - 1..=assignment] {
        row["task"]["index"] = 1.into();
    }
    assert!(replay(&redirected).is_err());
    let mut changed = proof.clone();
    changed.rows[assignment]["request_sha256"] = digest(b"other request").into();
    assert!(replay(&changed).is_err());
    // The first scene edit follows the assignment's receipt and the edit
    // intent. Sequence numbers (and grid keys) are one-based.
    let n = assignment + 3;
    let mut missing = proof.clone();
    assert!(missing.grids.remove(&n).is_some());
    assert!(replay(&missing).is_err());
    let mut altered = proof.clone();
    let mut grid = Preset::decode(altered.grids[&n].as_slice())?;
    grid.chains[2].models[0].params[0].param_values[1] = ParamValue::from_float(0.2401);
    let bytes = grid.encode_to_vec();
    let hash = digest(&bytes);
    altered.rows[n - 1]["sha256"] = hash.clone().into();
    altered.rows[n]["before"] = hash.into();
    altered.grids.insert(n, bytes);
    assert!(replay(&altered).is_err());
    Ok(())
}
