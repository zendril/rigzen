//! Check the direction of each shared and scene-only write on a fake
//! plugin and on a reviewed block without a registry bypass address.
use super::*;

fn repo() -> Vec<u8> {
    let xml = SHARED.replace(
        r#"id="37" name="Test""#,
        r#"id="37" name="Test" plugin_id="1" sku="1""#,
    );
    qc::source::repository::tests::synthetic_repo(&xml)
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
        repo(),
    )
}

struct Measured {
    board: SharedBoard,
    scene: bool,
}
impl Measured {
    fn new(initial: bool, scene: bool) -> Result<Self> {
        Ok(Self {
            board: SharedBoard::new(initial)?,
            scene,
        })
    }
}

impl Transport for Measured {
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
            reply.extend(bytes(26, &repo()));
            self.board.qc.bus.reply(cmd, reply);
            return Ok(());
        }
        if self.board.qc.edits == 0 {
            self.board.send(report)?;
            let block = &mut self.board.qc.grid.chains[2].models[0];
            let trailer = block.params.last_mut().unwrap();
            trailer.expression = Some(0);
            trailer.expression_min = Some(0.);
            trailer.expression_max = Some(1.);
            trailer.param_values.fill(ParamValue::from_float(0.));
            return Ok(());
        }
        let initial = self.board.initially_bypassed;
        let board = &mut self.board.qc;
        board.edits += 1;
        let body = &raw[request.encoded_len()..];
        let mask = &mut board.grid.bypass[2].columns[0];
        if self.scene && board.edits == 2 {
            let index = if board.grid.chains[2].models[0].hash == GAIN {
                4
            } else {
                3
            };
            assert_eq!(
                body,
                &[
                    26, 14, 90, 12, 42, 8, 18, 4, 32, 1, 48, index, 40, 0, 112, 2
                ]
            );
            mask.scene_mode = Some(true);
        } else {
            let edit = board.edits - usize::from(self.scene);
            assert!((2..=3).contains(&edit));
            let bypassed = if edit == 2 { !initial } else { initial };
            let expected: &[u8] = if bypassed {
                &[26, 13, 146, 1, 10, 10, 6, 10, 2, 8, 1, 16, 0, 16, 2]
            } else {
                &[26, 11, 146, 1, 8, 10, 4, 10, 0, 16, 0, 16, 2]
            };
            assert_eq!(body, expected);
            if self.scene {
                assert_eq!(mask.scene_mode, Some(true));
                mask.scenes[0].bypass = bypassed;
            } else {
                mask.scenes.fill(qc::preset::Flag { bypass: bypassed });
            }
        }
        Ok(())
    }
}

fn inserted() -> Result<VerificationPlan> {
    VerificationPlan::inserted_bypass(blank()?, 8, &[37], Default::default())
}

fn scene(book: &qc::Catalog, id: u32) -> Result<VerificationPlan> {
    VerificationPlan::shared_scene_batch(
        blank()?,
        8,
        &[id],
        "shared-bypass",
        Default::default(),
        book,
    )
}

#[test]
fn bypassed_plugin_requires_pinned_start_and_complete_shared_reversal() -> Result<()> {
    assert!(
        VerificationPlan::inserted_bypass(start(false)?, 8, &[37], Default::default()).is_err()
    );
    assert!(VerificationPlan::inserted_bypass(blank()?, 8, &[GAIN], Default::default()).is_err());
    let mut active = Measured::new(false, false)?;
    assert!(Archive::default().record(&mut active, inserted()?).is_err());
    assert_eq!((active.board.qc.edits, active.board.qc.recalls), (1, 0));
    let mut log = Archive::default();
    let mut qc = Measured::new(true, false)?;
    let plan = inserted()?;
    let preview = plan.review().clone();
    assert_eq!(preview["version"], 12);
    assert_eq!(preview["max_bypass_writes"], 2);
    assert_eq!(preview["max_parameter_writes"], 0);
    log.record(&mut qc, plan)?;
    assert_eq!((qc.board.qc.edits, qc.board.qc.recalls), (3, 2));
    let replay = |log: &Archive| log.load(qc::Catalog::from_target(&repo())?, blank()?, &preview);
    let book = replay(&log)?;
    assert!(book.measured_bypass_start(37)?);
    assert!(book.scene_bypass_index(37).is_none());
    for grid in log.grids.keys() {
        let mut missing = log.clone();
        missing.grids.remove(grid);
        assert!(replay(&missing).is_err());
    }
    log.rows.pop();
    assert!(replay(&log).is_err());
    Ok(())
}

#[test]
fn shared_scene_bypass_preserves_b_through_h_and_needs_both_journals() -> Result<()> {
    for (id, initial) in [(37, true), (GAIN, false)] {
        let bare = || qc::Catalog::from_target(&repo());
        assert!(scene(&bare()?, id).is_err());
        let shared = if initial {
            inserted()?
        } else {
            VerificationPlan::bypass_only(blank()?, 8, &[id], Default::default())?
        };
        let review = shared.review().clone();
        let mut first = Archive::default();
        first.record(&mut Measured::new(initial, false)?, shared)?;
        let measured = || first.load(bare()?, blank()?, &review);
        let book = measured()?;
        let mut drift = Measured::new(!initial, true)?;
        assert!(
            Archive::default()
                .record(&mut drift, scene(&book, id)?)
                .is_err()
        );
        assert_eq!((drift.board.qc.edits, drift.board.qc.recalls), (1, 0));
        let plan = scene(&book, id)?;
        let preview = plan.review().clone();
        assert_eq!(preview["version"], 12);
        assert_eq!(preview["trials"][0]["initial_bypassed"], initial);
        let mut log = Archive::default();
        let mut qc = Measured::new(initial, true)?;
        log.record(&mut qc, plan)?;
        assert_eq!((qc.board.qc.edits, qc.board.qc.recalls), (4, 2));
        assert!(log.load(bare()?, blank()?, &preview).is_err());
        let book = log.load(book, blank()?, &preview)?;
        let model = &book.tone_models(Some(id))?["models"][0];
        assert_eq!(model["catalog_session"]["scene_bypass"], true);
        let draft = Draft::parse(
            &serde_json::to_vec(&json!({
                "format":"rigzen.tone","version":1,"name":"Test","blocks":{"R1C1":{"id":id}}
            }))?,
            &book,
        )?;
        let edited = draft.revise(&book, "R1C1", "bypass", Some('B'), json!(!initial))?;
        let rehearsal = crate::tone::catalog_session::rehearse(&book, &draft, &edited)?;
        assert_eq!(rehearsal["revision_requests"], 4);
        assert_eq!(rehearsal["repeat_requests"], 0);

        // The same contradictory evidence must block scene scope even
        // when it arrives after the two otherwise valid journals.
        let mut disputed = book;
        disputed.record_inserted_bypass(id, !initial);
        assert!(disputed.measured_bypass_start(id).is_err());
        assert!(disputed.scene_bypass_index(id).is_none());
        assert_eq!(
            disputed.tone_models(Some(id))?["models"][0]["catalog_session"]["scene_bypass"],
            false
        );
        assert!(
            draft
                .revise(&disputed, "R1C1", "bypass", Some('B'), json!(!initial))
                .is_err()
        );
        let mut earlier = measured()?;
        earlier.record_inserted_bypass(id, !initial);
        assert!(log.load(earlier, blank()?, &preview).is_err());

        log.rows.pop();
        assert!(log.load(measured()?, blank()?, &preview).is_err());
    }
    Ok(())
}
