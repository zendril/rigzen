//! A synthetic delay starts unsynced. Verify both shared mode settings
//! first, then assign SYNC only and invert A without touching either one.
use super::*;
use crate::qc::source::repository::tests::{SYNC_XML, synthetic_repo};

fn fresh() -> Result<qc::Catalog> {
    qc::Catalog::from_target(&synthetic_repo(SYNC_XML))
}

fn blank(unit: String) -> Result<VacantGrid> {
    VacantGrid::new(
        Observation {
            device: unit,
            observed_us: 1,
            position: 7,
            active_scene: 0,
            dirty: false,
        },
        buffer(0)?.encode_to_vec(),
        listing(),
        synthetic_repo(SYNC_XML),
    )
}

fn scene(book: &qc::Catalog) -> Result<VerificationPlan> {
    VerificationPlan::shared_scene_batch(
        blank(device())?,
        8,
        &[6001],
        "sync",
        Isolation::default(),
        book,
    )
}

struct SyncDelay {
    board: Receiver,
    scene: bool,
    drift: Option<(usize, usize)>,
}

impl SyncDelay {
    fn new(scene: bool) -> Result<Self> {
        Ok(Self {
            board: Receiver::new(Failure::None, false)?,
            scene,
            drift: None,
        })
    }
}

impl Transport for SyncDelay {
    fn receive(&mut self, wait: Duration) -> Result<Option<[u8; 129]>> {
        self.board.receive(wait)
    }

    fn send(&mut self, report: &[u8; 129]) -> Result<()> {
        let end = 3 + usize::from(report[1]) - 8;
        let cmd = u16::from_le_bytes([report[end], report[end + 1]]);
        if !matches!(cmd, MODEL_REPO | GRID) {
            return self.board.send(report);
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
            reply.extend(bytes(26, &synthetic_repo(SYNC_XML)));
            self.board.bus.reply(cmd, reply);
            return Ok(());
        }
        assert_eq!(request.action, UPDATE);
        let body = &raw[request.encoded_len()..];
        self.board.edits += 1;
        self.board.dirty = true;
        let n = self.board.edits;
        let cell = &mut self.board.grid.chains[2].models[0];
        if n == 1 {
            assert_eq!(body, &[26, 11, 90, 9, 42, 5, 8, 241, 46, 40, 0, 112, 2]);
            cell.hash = 6001;
            cell.params = [0., 0.5, 0.5, 0., 0.]
                .into_iter()
                .map(|value| qc::preset::Param {
                    param_values: vec![ParamValue::from_float(value); 8],
                    ..Default::default()
                })
                .collect();
        } else if self.scene && n == 2 {
            assert_eq!(
                body,
                &[26, 14, 90, 12, 42, 8, 18, 4, 32, 1, 48, 0, 40, 0, 112, 2]
            );
            cell.params[0].scene_mode = true;
        } else {
            assert_eq!(&body[..11], &[26, 19, 90, 17, 42, 13, 18, 9, 42, 5, 21]);
            let index = body[16];
            let value = f32::from_le_bytes(body[11..15].try_into()?);
            assert_eq!(&body[15..], &[48, index, 40, 0, 112, 2]);
            if self.scene {
                assert_eq!(index, 0);
                assert!(cell.params[0].scene_mode);
                assert_eq!(
                    value,
                    match n {
                        3 => 1.,
                        4 => 0.,
                        _ => panic!("unexpected SYNC edit"),
                    }
                );
                cell.params[0].param_values[0] = ParamValue::from_float(value);
            } else {
                // One complete v6 trial with both prerequisites.
                let expected = [
                    (0, 1.),
                    (0, 0.),
                    (0, 1.),
                    (1, 0.),
                    (1, 0.5),
                    (0, 0.),
                    (2, 0.49),
                    (2, 0.5),
                ];
                assert_eq!((index, value), expected[n - 2]);
                cell.params[usize::from(index)]
                    .param_values
                    .fill(ParamValue::from_float(value));
            }
        }
        if let Some((step, k)) = self.drift
            && n == step
        {
            cell.params[k].param_values.fill(ParamValue::from_float(1.));
        }
        Ok(())
    }
}

fn shared() -> Result<qc::Catalog> {
    let plan = VerificationPlan::extended(blank(device())?, 8, &[6001], 0, Isolation::default())?;
    let preview = plan.review().clone();
    assert_eq!(preview["version"], 6);
    let mut log = Archive::default();
    let mut board = SyncDelay::new(false)?;
    log.record(&mut board, plan)?;
    assert_eq!((board.board.edits, board.board.recalls), (9, 2));
    let book = log.load(fresh()?, blank(device())?, &preview)?;
    log.rows.pop();
    assert!(
        log.load(fresh()?, blank(device())?, &preview)
            .and_then(|b| scene(&b))
            .is_err()
    );
    Ok(book)
}

#[test]
fn sync_requires_same_device_complete_shared_and_own_complete_v16() -> Result<()> {
    assert!(
        VerificationPlan::scene_batch(blank(device())?, 8, &[6001], "sync", Isolation::default())
            .is_err()
    );
    assert!(scene(&fresh()?).is_err());
    let book = shared()?;
    assert!(
        VerificationPlan::shared_scene_batch(
            blank("a".repeat(64))?,
            8,
            &[6001],
            "sync",
            Isolation::default(),
            &book
        )
        .is_err()
    );
    let plan = scene(&book)?;
    let preview = plan.review().clone();
    assert_eq!(preview["kind"], "sync");
    assert_eq!(preview["version"], 16);
    assert_eq!(preview["controls"], 1);
    assert_eq!(preview["grid_requests"], 4);
    assert_eq!(
        preview["trials"][0]["preserve_shared"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let mut board = SyncDelay::new(true)?;
    let mut log = Archive::default();
    let result = log.record(&mut board, plan)?;
    assert_eq!((board.board.edits, board.board.recalls), (4, 2));
    assert_eq!(result["verified"][0]["keys"], json!(["SYNC"]));
    assert!(log.load(fresh()?, blank(device())?, &preview).is_err());
    for version in [2, 3, 4, 12, 13, 15] {
        let mut stale = preview.clone();
        stale["version"] = json!(version);
        assert!(log.load(shared()?, blank(device())?, &stale).is_err());
    }
    let mut stale = preview.clone();
    stale["trials"][0]["shared_v6_plan"] = json!("foreign");
    assert!(log.load(shared()?, blank(device())?, &stale).is_err());
    let proven = log.load(book, blank(device())?, &preview)?;
    let row = &proven.tone_models(Some(6001))?["models"][0]["catalog_session"];
    assert_eq!(row["scene_switch_keys"], json!(["SYNC"]));
    assert!(proven.scene_trial(6001, 0));
    assert!(!proven.scene_trial(6001, 1));
    assert!(!proven.scene_trial(6001, 2));
    let mut short = log.clone();
    short.rows.pop();
    assert!(short.load(shared()?, blank(device())?, &preview).is_err());
    log.grids.remove(&7);
    assert!(log.load(shared()?, blank(device())?, &preview).is_err());
    Ok(())
}

#[test]
fn sync_wrong_initial_switch_or_either_changed_child_stops_before_next_edit() -> Result<()> {
    let book = shared()?;
    for drift in [(1, 0), (1, 1), (1, 2), (2, 1), (3, 2), (4, 1), (3, 0)] {
        let mut board = SyncDelay::new(true)?;
        board.drift = Some(drift);
        let mut log = Archive::default();
        assert!(log.record(&mut board, scene(&book)?).is_err());
        assert_eq!((board.board.edits, board.board.recalls), (drift.0, 0));
    }
    Ok(())
}
