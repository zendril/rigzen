//! A synthetic cabinet acknowledges exactly one model insertion and
//! six one-field string edits. No request is decoded by the verifier
//! under test to generate these responses.
use super::*;
use qc::catalog_mic;
use std::collections::BTreeMap;

mod cabinet;

const MODEL: u32 = 12079;
const SWITCH_CAB: u32 = 12033;
const DEFAULT: &str = "Series_Example_A";
const SECOND: &str = "Series_Example_B";
const THIRD: &str = "Series_Example_C";
const WRITES: [(usize, &str); 6] = [
    (1, SECOND),
    (1, DEFAULT),
    (1, THIRD),
    (1, DEFAULT),
    (9, SECOND),
    (9, DEFAULT),
];

struct Sample {
    target: Vec<u8>,
    menu: Vec<u8>,
    cabinet: Vec<u8>,
    observed_us: u64,
}

impl Sample {
    fn new() -> Result<Self> {
        let (cabinet, menu) = catalog_mic::fixture()?;
        let target = example_for(&cabinet, "token", false);
        Ok(Self {
            target,
            menu,
            cabinet,
            observed_us: 1,
        })
    }
    fn source(&self) -> Result<VacantGrid> {
        VacantGrid::new(
            Observation {
                device: device(),
                observed_us: self.observed_us,
                position: 7,
                active_scene: 0,
                dirty: false,
            },
            buffer(0)?.encode_to_vec(),
            listing(),
            self.target.clone(),
        )
    }
    fn plan(&self) -> Result<VerificationPlan> {
        VerificationPlan::microphones(self.source()?, 8, MODEL, &self.menu, Isolation::default())
    }
    fn catalog(&self) -> Result<qc::Catalog> {
        qc::Catalog::from_target(&self.target)
    }
}

#[derive(Clone, Copy)]
enum Fault {
    Delivery,
    WrongInitial,
    SceneMode,
    WrongChannel,
    Drift,
    Route,
    Hidden(usize),
}

struct Cabinet<'a> {
    sample: &'a Sample,
    inner: Receiver,
    fault: Option<(usize, Fault)>,
    switches: bool,
    block_bypass: bool,
    scalars: Option<u32>,
    exchanges: Vec<u32>,
    room: Option<u32>,
}

impl<'a> Cabinet<'a> {
    fn new(sample: &'a Sample) -> Result<Self> {
        Ok(Self {
            sample,
            inner: Receiver::new(Failure::None, false)?,
            fault: None,
            switches: false,
            block_bypass: false,
            scalars: None,
            exchanges: vec![],
            room: None,
        })
    }

    fn update(&mut self, body: &[u8]) -> Result<()> {
        self.inner.edits += 1;
        let n = self.inner.edits;
        self.inner.dirty = true;
        let grid = &mut self.inner.grid;
        let exchange = self.exchanges.get((n - 1) / 5).copied();
        if n == 1 || exchange.is_some() && (n - 1).is_multiple_of(5) {
            let mut model = vec![8];
            let id = exchange
                .or(self.scalars)
                .or(self.room)
                .unwrap_or(if self.switches { SWITCH_CAB } else { MODEL });
            prost::encoding::encode_varint(id.into(), &mut model);
            model.extend([40, 0]);
            let row = [bytes(42, &model), vec![112, 2]].concat();
            assert_eq!(body, bytes(26, &bytes(90, &row)));
            let mut origin = Preset::decode(self.sample.cabinet.as_slice())?;
            grid.chains[2].models[0] = origin.chains[0].models.remove(1);
            grid.bypass[2].columns[0] = origin.bypass[0].columns.remove(1);
            if let Some(id) = self.room {
                cabinet::room::insert(&mut grid.chains[2].models[0], id);
            } else if exchange.is_some() {
                let cell = &mut grid.chains[2].models[0];
                cell.hash = id;
                cell.params[9]
                    .param_values
                    .fill(ParamValue::from_text(THIRD.into()));
            } else if let Some(id) = self.scalars {
                cabinet::insert(&mut grid.chains[2].models[0], id);
            } else if self.switches {
                for i in [0, 8] {
                    grid.chains[2].models[0].params[i]
                        .param_values
                        .fill(ParamValue::from_float(0.));
                }
            }
        } else if self.block_bypass {
            assert!(matches!(n, 2 | 3));
            let expected: &[u8] = if n == 2 {
                &[26, 13, 146, 1, 10, 10, 6, 10, 2, 8, 1, 16, 0, 16, 2]
            } else {
                &[26, 11, 146, 1, 8, 10, 4, 10, 0, 16, 0, 16, 2]
            };
            assert_eq!(body, expected);
            grid.bypass[2].columns[0]
                .scenes
                .fill(qc::preset::Flag { bypass: n == 2 });
        } else if self.switches || self.scalars.is_some() || self.room.is_some() {
            let (index, value) = if let Some(id) = self.room {
                cabinet::room::write(id, n - 2)
            } else if let Some(id) = self.scalars {
                cabinet::write(id, n - 2)
            } else {
                [(0, 1f32), (0, 0.), (8, 1.), (8, 0.)][n - 2]
            };
            assert_eq!(&body[..11], &[26, 19, 90, 17, 42, 13, 18, 9, 42, 5, 21]);
            assert_eq!(&body[11..15], &value.to_le_bytes());
            assert_eq!(&body[15..], &[48, index as u8, 40, 0, 112, 2]);
            grid.chains[2].models[0].params[index]
                .param_values
                .fill(ParamValue::from_float(value));
        } else {
            let (index, key) = if exchange.is_some() {
                [(1, THIRD), (1, DEFAULT), (9, DEFAULT), (9, THIRD)][(n - 2) % 5]
            } else {
                WRITES[n - 2]
            };
            let parameter = [bytes(42, &bytes(26, key.as_bytes())), vec![48, index as u8]].concat();
            let model = [bytes(18, &parameter), vec![40, 0]].concat();
            let row = [bytes(42, &model), vec![112, 2]].concat();
            assert_eq!(body, bytes(26, &bytes(90, &row)));
            grid.chains[2].models[0].params[index]
                .param_values
                .fill(ParamValue::from_text(key.into()));
        }
        if let Some((edit, fault)) = self.fault
            && edit == n
        {
            let fields = &mut grid.chains[2].models[0].params;
            match fault {
                Fault::Delivery => anyhow::bail!("unknown QC delivery"),
                Fault::WrongInitial => fields[9]
                    .param_values
                    .fill(ParamValue::from_text(SECOND.into())),
                Fault::SceneMode => fields[9].scene_mode = true,
                Fault::WrongChannel => {
                    fields[9].param_values[3] = ParamValue::from_text(SECOND.into())
                }
                Fault::Drift => fields[2].param_values.fill(ParamValue::from_float(0.917)),
                Fault::Route => grid.chains[2].out_portid = 19,
                Fault::Hidden(i) => fields[i].param_values.fill(ParamValue::from_float(0.39)),
            }
        }
        Ok(())
    }
}

impl Transport for Cabinet<'_> {
    fn receive(&mut self, wait: Duration) -> Result<Option<[u8; 129]>> {
        self.inner.receive(wait)
    }
    fn send(&mut self, report: &[u8; 129]) -> Result<()> {
        let end = 3 + usize::from(report[1]) - 8;
        let command = u16::from_le_bytes([report[end], report[end + 1]]);
        let raw = &report[3..end];
        if command == MODEL_REPO {
            let read = Request::decode(raw)?;
            assert_eq!(read.action, READ);
            let mut data = Request {
                action: UPDATE,
                id: read.id,
            }
            .encode_to_vec();
            data.extend(bytes(26, &self.sample.target));
            self.inner.bus.reply(command, data);
            return Ok(());
        }
        if command == GRID {
            let request = Request::decode(raw)?;
            assert_eq!(request.action, UPDATE);
            return self.update(&raw[request.encoded_len()..]);
        }
        self.inner.send(report)
    }
}

#[derive(Clone, Default)]
struct Archive {
    events: Vec<Value>,
    snapshots: BTreeMap<usize, Vec<u8>>,
}

impl Archive {
    fn run(&mut self, board: &mut Cabinet<'_>) -> Result<Value> {
        let plan = if let Some(id) = board.room {
            VerificationPlan::hidden_room(board.sample.source()?, 8, &[id], Isolation::default())?
        } else if !board.exchanges.is_empty() {
            VerificationPlan::mic_exchange(
                board.sample.source()?,
                8,
                &board.exchanges,
                Isolation::default(),
            )?
        } else if let Some(id) = board.scalars {
            VerificationPlan::cabinet(board.sample.source()?, 8, &[id], Isolation::default())?
        } else if board.switches {
            VerificationPlan::mic_bypass(
                board.sample.source()?,
                8,
                SWITCH_CAB,
                Isolation::default(),
            )?
        } else {
            board.sample.plan()?
        };
        self.record(board, plan)
    }
    fn record(&mut self, board: &mut impl Transport, plan: VerificationPlan) -> Result<Value> {
        let approval = plan.review()["plan_id"].as_str().unwrap().to_owned();
        verify_models(board, plan.approve(&approval)?, |mut event, observation| {
            let n = self.events.len() + 1;
            event["sequence"] = n.into();
            if let Some(bytes) = observation {
                event["file"] = format!("grid-{n:06}.pb").into();
                self.snapshots.insert(n, bytes.to_vec());
            }
            self.events.push(event);
            Ok(())
        })
    }
    fn replay(
        &self,
        sample: &Sample,
        catalog: qc::Catalog,
        preview: &Value,
    ) -> Result<qc::Catalog> {
        let mut events = vec![];
        for event in &self.events {
            serde_json::to_writer(&mut events, event)?;
            events.push(b'\n');
        }
        catalog.with_trials(
            sample.source()?,
            &serde_json::to_vec_pretty(preview)?,
            &events,
            |n| {
                self.snapshots
                    .get(&n)
                    .cloned()
                    .context("missing QC readback")
            },
        )
    }
}

#[test]
fn mic_bypass_requires_two_exact_reversals_and_complete_return() -> Result<()> {
    let mut sample = Sample::new()?;
    let plan =
        |s: &Sample| VerificationPlan::mic_bypass(s.source()?, 8, SWITCH_CAB, Isolation::default());
    assert!(plan(&sample).is_err());
    // The plain two-mic cabinet omits the plugin room and mode fields.
    let mut grid = Preset::decode(sample.cabinet.as_slice())?;
    let cab = &mut grid.chains[0].models[1];
    cab.hash = SWITCH_CAB;
    cab.params.drain(19..29);
    sample.cabinet = grid.encode_to_vec();
    sample.target = qc::source::repository::tests::cabinet_switches(&sample.cabinet);
    let scope = plan(&sample)?;
    assert_eq!(scope.review()["max_parameter_writes"], 4);
    assert_eq!(scope.review()["max_bypass_writes"], 0);
    let mut board = Cabinet::new(&sample)?;
    board.switches = true;
    let mut log = Archive::default();
    let result = log.run(&mut board)?;
    assert_eq!(result["shared_parameters_verified"], 2);
    assert_eq!((board.inner.edits, board.inner.recalls), (5, 2));
    let book = log.replay(&sample, sample.catalog()?, scope.review())?;
    let summary = |book: &qc::Catalog| -> Result<Value> {
        Ok(book.tone_models(Some(SWITCH_CAB))?["models"][0]["catalog_session"].clone())
    };
    assert_eq!(summary(&sample.catalog()?)?["shared_extended"], 0);
    let session = summary(&book)?;
    assert_eq!(
        session["extended_keys"],
        json!(["MIC BYPASS [0]", "MIC BYPASS [8]"])
    );
    assert_eq!(session["scene_switches"], 0);
    let draft = crate::tone::Draft::parse(
        &serde_json::to_vec(&json!({
            "format":"rigzen.tone","version":1,"name":"Cab test","blocks":{"R1C1":{"id":SWITCH_CAB}}
        }))?,
        &book,
    )?;
    let revision = draft.revise(&book, "R1C1", "MIC BYPASS [8]", None, json!(true))?;
    let rehearsal = crate::tone::catalog_session::rehearse(&book, &draft, &revision)?;
    assert_eq!(rehearsal["revision_requests"], 1);
    assert_eq!(rehearsal["repeat_requests"], 0);
    assert!(crate::tone::catalog_session::rehearse(&sample.catalog()?, &draft, &revision).is_err());
    let mut count = 0;
    for row in &log.events {
        if row["observed"] == "scalar_readback" {
            let mut damaged = log.clone();
            damaged
                .snapshots
                .remove(&(row["sequence"].as_u64().unwrap() as usize));
            assert!(
                damaged
                    .replay(&sample, sample.catalog()?, scope.review())
                    .is_err()
            );
            count += 1;
        }
    }
    assert_eq!(count, 4);
    log.events.pop();
    assert!(
        log.replay(&sample, sample.catalog()?, scope.review())
            .is_err()
    );
    Ok(())
}

#[test]
fn only_one_reviewed_cabinet_and_two_complete_menus_can_be_approved() -> Result<()> {
    let sample = Sample::new()?;
    let plan = |model: u32, spare: u8, raw: &[u8]| {
        VerificationPlan::microphones(sample.source()?, spare, model, raw, Isolation::default())
    };
    assert!(plan(12081, 8, &sample.menu).is_err());
    assert!(plan(10, 8, &sample.menu).is_err());
    assert!(plan(MODEL, 7, &sample.menu).is_err());
    assert!(plan(MODEL, 0, &sample.menu).is_err());
    let menu: Value = serde_json::from_slice(&sample.menu)?;
    for selector in ["IR SELECTOR [1]", "IR SELECTOR [9]"] {
        let mut missing = menu.clone();
        missing["cabinets"][0]["selectors"]
            .as_object_mut()
            .unwrap()
            .remove(selector);
        assert!(plan(MODEL, 8, &serde_json::to_vec(&missing)?).is_err());
        let mut single = menu.clone();
        single["cabinets"][0]["selectors"][selector] = json!([{"key":DEFAULT,"label":"A"}]);
        assert!(plan(MODEL, 8, &serde_json::to_vec(&single)?).is_err());
    }
    let mut extra = menu.clone();
    let mut other = menu["cabinets"][0].clone();
    other["id"] = 12081.into();
    other["model"] = qc::models::model(12081).unwrap().name.into();
    extra["cabinets"].as_array_mut().unwrap().push(other);
    let selected = plan(MODEL, 8, &serde_json::to_vec(&extra)?)?;
    assert_eq!(
        selected.review()["operator_menu"]["cabinets"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        sample.plan()?.review()["plan_id"],
        selected.review()["plan_id"]
    );
    for fault in [Failure::Changed, Failure::LiveOutput] {
        let mut board = Cabinet::new(&sample)?;
        board.inner = Receiver::new(fault, false)?;
        assert!(Archive::default().run(&mut board).is_err());
        assert_eq!((board.inner.edits, board.inner.recalls), (0, 0));
    }
    Ok(())
}

#[test]
fn each_channel_tests_nondefaults_once_and_restores_the_inserted_cabinet() -> Result<()> {
    let sample = Sample::new()?;
    let plan = sample.plan()?;
    let review = plan.review();
    assert_eq!(review["channels"][0]["alternatives"], 2);
    assert_eq!(review["channels"][1]["alternatives"], 1);
    assert_eq!(review["microphone_writes"], 6);
    assert_eq!(review["grid_requests"], 7);
    assert_eq!(review["selection_requests"], 2);
    assert_eq!(review["rehearsal"]["device_access"], false);
    let mut board = Cabinet::new(&sample)?;
    let mut archive = Archive::default();
    let result = archive.run(&mut board)?;
    assert_eq!(
        (board.inner.edits, board.inner.recalls, board.inner.position),
        (7, 2, 7)
    );
    assert!(!board.inner.dirty);
    assert_eq!(result["alternatives_verified"], 3);
    assert_eq!(result["operator_menu"], review["operator_menu"]);
    assert_eq!(result["saved_preset_writes"], 0);
    assert_eq!(result["audio_verified"], false);
    let catalog = archive.replay(&sample, sample.catalog()?, review)?;
    assert_eq!(
        catalog.verified_mics(MODEL),
        catalog_mic::menus(&catalog, MODEL, &sample.menu)?
    );
    assert!(catalog.verified_mics(12081).is_empty());
    assert!(catalog.check_trial_device(&digest(b"other")).is_err());
    assert!(!catalog.has_model_trials());
    archive.replay(&sample, catalog, review)?;
    Ok(())
}

#[test]
fn stale_menus_cannot_approve_or_replay_and_partial_trials_grant_neither_channel() -> Result<()> {
    let sample = Sample::new()?;
    let plan = sample.plan()?;
    let review = plan.review();
    let mut changed = review["operator_menu"].clone();
    changed["cabinets"][0]["selectors"]["IR SELECTOR [1]"][1]["label"] = "Other".into();
    let altered = VerificationPlan::microphones(
        sample.source()?,
        8,
        MODEL,
        &serde_json::to_vec(&changed)?,
        Isolation::default(),
    )?;
    assert_ne!(altered.review()["plan_id"], review["plan_id"]);
    assert!(
        altered
            .approve(review["plan_id"].as_str().unwrap())
            .is_err()
    );
    let mut archive = Archive::default();
    archive.run(&mut Cabinet::new(&sample)?)?;
    let replay = |a: &Archive, plan: &Value| a.replay(&sample, sample.catalog()?, plan);
    let mut bad = review.clone();
    bad["operator_menu"] = changed;
    assert!(replay(&archive, &bad).is_err());
    assert!(
        archive
            .replay(
                &sample,
                qc::Catalog::from_target(&verification_catalog())?,
                review
            )
            .is_err()
    );
    for n in [0, 7, 13, 15, 17, 19] {
        let mut short = archive.clone();
        short.events.truncate(n);
        assert!(replay(&short, review).is_err());
    }
    let mut damage = archive.clone();
    damage.snapshots.remove(&9);
    assert!(replay(&damage, review).is_err());
    let mut damage = archive.clone();
    damage.events[4]["request_sha256"] = "modified".into();
    assert!(replay(&damage, review).is_err());
    let mut damage = archive.clone();
    damage.events.last_mut().unwrap()["defaults_restored"] = false.into();
    assert!(replay(&damage, review).is_err());
    // A changed readback cannot be legitimized by recomputing the digest.
    let mut damage = archive.clone();
    let data = damage.snapshots.get_mut(&5).unwrap();
    let mut grid = Preset::decode(data.as_slice())?;
    grid.chains[2].models[0].params[9].param_values[1] = ParamValue::from_text(SECOND.into());
    *data = grid.encode_to_vec();
    damage.events[4]["sha256"] = digest(data).into();
    assert!(replay(&damage, review).is_err());
    Ok(())
}

#[test]
fn bad_second_default_stops_before_first_edit_and_failures_never_trigger_cleanup() -> Result<()> {
    let sample = Sample::new()?;
    for (n, fault) in [
        (1, Fault::WrongInitial),
        (1, Fault::SceneMode),
        (2, Fault::Delivery),
        (2, Fault::WrongChannel),
        (3, Fault::Drift),
        (6, Fault::Route),
    ] {
        let mut board = Cabinet::new(&sample)?;
        board.fault = Some((n, fault));
        let mut archive = Archive::default();
        assert!(archive.run(&mut board).is_err());
        assert_eq!((board.inner.edits, board.inner.recalls), (n, 0));
        assert!(
            archive
                .replay(&sample, sample.catalog()?, sample.plan()?.review())
                .is_err()
        );
    }
    Ok(())
}
