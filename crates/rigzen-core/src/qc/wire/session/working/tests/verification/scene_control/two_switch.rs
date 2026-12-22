//! A synthetic dual delay with opposite SYNC requirements. Neither child
//! may change while either parent disagrees, even during a restoration.
use super::*;
use qc::source::repository::tests::synthetic_repo;
const TIME: &str = "Time (ms)";
const NOTE: &str = "Note";

fn repo() -> Vec<u8> {
    synthetic_repo(
        r#"<?xml version="1.0" ?><Models><Category id="6" name="Test"><Model id="37" name="Two switches"><Parameter defaultValue="1" max="1" min="0" name="Sync" stepNames="Off,On" steps="2" type="switch"/><Parameter defaultValue="0" max="1" min="0" name="Mode" stepNames="Single,Dual" steps="2" type="switch"/><Parameter defaultValue="600" max="1100" min="100" name="Time" toggleOff="0" toggleOn="1" type="float" units="ms"/><Parameter defaultValue="0" max="1" min="0" name="Note" stepNames="Short,Long" steps="2" toggleOn="0,1" type="rotarySwitch"/></Model></Category></Models>"#,
    )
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
        repo(),
    )
}
fn plan(book: &qc::Catalog, key: &str, scene: bool) -> Result<VerificationPlan> {
    VerificationPlan::two_switch(source()?, 8, 37, key, scene, Isolation::default(), book)
}

struct Dual {
    inner: Receiver,
    switches: [f32; 2],
    writes: Vec<(usize, f32)>,
    drift: Option<usize>,
}
impl Dual {
    fn new() -> Result<Self> {
        Ok(Self {
            inner: Receiver::new(Failure::None, false)?,
            switches: [1., 0.],
            writes: vec![],
            drift: None,
        })
    }
}
impl Transport for Dual {
    fn receive(&mut self, wait: Duration) -> Result<Option<[u8; 129]>> {
        self.inner.receive(wait)
    }
    fn send(&mut self, report: &[u8; 129]) -> Result<()> {
        let end = 3 + usize::from(report[1]) - 8;
        let cmd = u16::from_le_bytes([report[end], report[end + 1]]);
        if !matches!(cmd, MODEL_REPO | GRID) {
            return self.inner.send(report);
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
            self.inner.bus.reply(cmd, reply);
            return Ok(());
        }
        assert_eq!(request.action, UPDATE);
        let body = &raw[request.encoded_len()..];
        self.inner.edits += 1;
        self.inner.dirty = true;
        let cell = &mut self.inner.grid.chains[2].models[0];
        if self.inner.edits == 1 {
            assert_eq!(body, &[26, 10, 90, 8, 42, 4, 8, 37, 40, 0, 112, 2]);
            cell.hash = 37;
            cell.params = [1., 0., 0.5, 0., 0.]
                .into_iter()
                .map(|x| qc::preset::Param {
                    param_values: vec![ParamValue::from_float(x); 8],
                    ..Default::default()
                })
                .collect();
        } else if body.len() == 16 {
            let i = body[11];
            assert!(matches!(i, 2 | 3));
            assert_eq!(
                body,
                &[26, 14, 90, 12, 42, 8, 18, 4, 32, 1, 48, i, 40, 0, 112, 2]
            );
            assert_eq!(self.switches, [f32::from(i - 2), 1.]);
            cell.params[usize::from(i)].scene_mode = true;
        } else {
            assert_eq!(&body[..11], &[26, 19, 90, 17, 42, 13, 18, 9, 42, 5, 21]);
            let v = f32::from_le_bytes(body[11..15].try_into()?);
            let i = body[16];
            assert_eq!(&body[15..], &[48, i, 40, 0, 112, 2]);
            match i {
                0 | 1 => self.switches[usize::from(i)] = v,
                2 | 3 => assert_eq!(self.switches, [f32::from(i - 2), 1.]),
                _ => panic!("unapproved address"),
            }
            self.writes.push((usize::from(i), v));
            let p = &mut cell.params[usize::from(i)];
            if p.scene_mode {
                p.param_values[0] = ParamValue::from_float(v)
            } else {
                p.param_values.fill(ParamValue::from_float(v))
            }
        }
        if self.drift == Some(self.inner.edits) {
            cell.params[0].param_values[7] = ParamValue::from_float(0.7);
        }
        Ok(())
    }
}

fn parents(partial: bool, limit: usize) -> Result<qc::Catalog> {
    let mut data = Archive::default();
    let v6 = VerificationPlan::extended(source()?, 8, &[37], limit, Isolation::default())?;
    let preview = v6.review().clone();
    data.record(&mut Dual::new()?, v6)?;
    if partial {
        data.rows.pop();
    }
    data.load(qc::Catalog::from_target(&repo())?, source()?, &preview)
}

#[test]
fn two_switch_trials_need_both_reversals_and_one_matching_child() -> Result<()> {
    for book in [
        qc::Catalog::from_target(&repo())?,
        parents(true, 0)?,
        parents(false, 1)?,
    ] {
        assert!(plan(&book, TIME, false).is_err());
    }
    let book = parents(false, 0)?;
    assert!(plan(&book, "Mode", false).is_err());
    assert!(plan(&book, TIME, true).is_err());
    for key in [TIME, NOTE] {
        let book = parents(false, 0)?;
        let shared = plan(&book, key, false)?;
        let preview = shared.review().clone();
        assert_eq!(preview["version"], 15);
        assert_eq!(preview["grid_requests"], if key == TIME { 7 } else { 5 });
        let mut data = Archive::default();
        let mut board = Dual::new()?;
        let result = data.record(&mut board, shared)?;
        assert_eq!(result["shared_parameters_verified"], 1);
        assert_eq!(board.switches, [1., 0.]);
        if key == TIME {
            assert_eq!(
                board.writes,
                vec![(1, 1.), (0, 0.), (2, 0.49), (2, 0.5), (0, 1.), (1, 0.)]
            );
        } else {
            assert_eq!(board.writes, vec![(1, 1.), (3, 1.), (3, 0.), (1, 0.)]);
        }
        let mut broken = data.clone();
        broken.rows.pop();
        assert!(
            broken
                .load(parents(false, 0)?, source()?, &preview)
                .is_err()
        );
        let mut missing = data.clone();
        missing.grids.remove(&7);
        assert!(
            missing
                .load(parents(false, 0)?, source()?, &preview)
                .is_err()
        );
        let mut book = data.load(book, source()?, &preview)?;
        // A separate synthetic shared bypass supplies this switch-only
        // model's ordinary regression candidate. Exercise both typed paths.
        book.add_observations(
            &book.target_sha()?,
            &device(),
            [(
                37,
                qc::source::repository::Measurement {
                    bypass: true,
                    ..Default::default()
                },
            )]
            .into(),
        )?;
        let summary = book.regression(1, true)?;
        assert_eq!(summary["rehearsed_extended_controls"], 3);
        let other = if key == TIME { NOTE } else { TIME };
        let value = if key == TIME {
            json!(590.)
        } else {
            json!("Long")
        };
        let draft = crate::tone::Draft::parse(
            br#"{"format":"rigzen.tone","version":1,"name":"Demo","blocks":{"R1C1":{"id":37}}}"#,
            &book,
        )?;
        let shared_change = draft.revise(&book, "R1C1", key, None, value.clone())?;
        assert!(
            draft
                .revise(&book, "R1C1", key, Some('A'), value.clone())
                .is_err()
        );
        let report = crate::tone::catalog_session::rehearse(&book, &draft, &shared_change)?;
        assert_eq!(report["revision_requests"], if key == TIME { 3 } else { 2 });
        assert_eq!(report["repeat_requests"], 0);
        let undo = crate::tone::catalog_session::rehearse(&book, &shared_change, &draft)?;
        assert_eq!(undo["revision_requests"], report["revision_requests"]);
        assert_eq!(undo["repeat_requests"], 0);
        assert!(plan(&book, other, true).is_err());
        let scene = plan(&book, key, true)?;
        let review = scene.review().clone();
        assert_eq!(review["requires_shared_plan"], preview["plan_id"]);
        assert_eq!(review["grid_requests"], if key == TIME { 8 } else { 6 });
        let mut scenes = Archive::default();
        let mut board = Dual::new()?;
        let result = scenes.record(&mut board, scene)?;
        assert_eq!(result["scene_parameters_verified"], 1);
        assert_eq!(board.switches, [1., 0.]);
        assert!(scenes.load(parents(false, 0)?, source()?, &review).is_err());
        let mut bad = scenes.clone();
        bad.grids.remove(&9);
        let shared = data.load(parents(false, 0)?, source()?, &preview)?;
        assert!(bad.load(shared, source()?, &review).is_err());
        let book = scenes.load(book, source()?, &review)?;
        // Existing v6 and v15 previews must remain stable after promotion.
        assert_eq!(plan(&book, key, false)?.review(), &preview);
        assert_eq!(plan(&book, key, true)?.review(), &review);
        let v6 = VerificationPlan::extended(source()?, 8, &[37], 0, Isolation::default())?;
        assert_eq!(v6.review()["plan_id"], preview["requires_v6_plan"]);
        assert!(book.scene_trial(37, if key == TIME { 2 } else { 3 }));
        let info = book.tone_models(Some(37))?;
        assert_eq!(
            info["models"][0]["catalog_session"]["scene_dependent_keys"],
            json!([key])
        );
        let scenes = draft.revise(&book, "R1C1", key, Some('A'), value)?;
        let report = crate::tone::catalog_session::rehearse(&book, &draft, &scenes)?;
        assert_eq!(report["revision_requests"], if key == TIME { 4 } else { 3 });
        assert_eq!(report["repeat_requests"], 0);
        assert!(
            scenes
                .revise(&book, "R1C1", "Mode", None, json!("Single"))
                .is_err()
        );
        assert!(
            scenes
                .revise(&book, "R1C1", "Sync", None, json!(key == TIME))
                .is_err()
        );
    }
    Ok(())
}

#[test]
fn two_switch_trial_stops_at_first_scope_drift() -> Result<()> {
    let book = parents(false, 0)?;
    for n in 1..=7 {
        let mut board = Dual::new()?;
        board.drift = Some(n);
        let mut evidence = Archive::default();
        let trial = plan(&book, TIME, false)?;
        let preview = trial.review().clone();
        assert!(evidence.record(&mut board, trial).is_err());
        assert_eq!(board.inner.edits, n);
        assert!(
            evidence
                .load(parents(false, 0)?, source()?, &preview)
                .is_err()
        );
    }
    Ok(())
}
