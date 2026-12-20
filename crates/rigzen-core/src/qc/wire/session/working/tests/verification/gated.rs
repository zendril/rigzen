//! A synthetic disconnected delay has a binary Sync switch, a Note selector
//! when on and a continuous Time when off. Refuse inactive writes.
use super::*;
use crate::qc::source::repository::tests::extended_catalog;
use std::collections::BTreeMap;

mod dependent;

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
        extended_catalog(),
    )
}

fn trial() -> Result<VerificationPlan> {
    VerificationPlan::extended(source()?, 8, &[37], 0, Isolation::default())
}

struct Delay {
    inner: Receiver,
    sync: f32,
    drift: Option<usize>,
    writes: Vec<(u8, f32)>,
}

impl Delay {
    fn new() -> Result<Self> {
        Ok(Self {
            inner: Receiver::new(Failure::None, false)?,
            sync: 0.,
            drift: None,
            writes: vec![],
        })
    }

    fn apply(&mut self, body: &[u8]) -> Result<()> {
        self.inner.dirty = true;
        let cell = &mut self.inner.grid.chains[2].models[0];
        if cell.hash == 0 {
            assert_eq!(body, &[26, 10, 90, 8, 42, 4, 8, 37, 40, 0, 112, 2]);
            cell.hash = 37;
            cell.params = [self.sync, 0.5, 0.5, 0., 0.]
                .into_iter()
                .map(|value| qc::preset::Param {
                    param_values: vec![ParamValue::from_float(value); 8],
                    ..Default::default()
                })
                .collect();
            return Ok(());
        }
        assert_eq!(&body[..11], &[26, 19, 90, 17, 42, 13, 18, 9, 42, 5, 21]);
        let value = f32::from_le_bytes(body[11..15].try_into()?);
        let index = body[16];
        assert_eq!(&body[15..], &[48, index, 40, 0, 112, 2]);
        match index {
            0 => self.sync = value,
            1 => assert_eq!(self.sync, 1.),
            2 => assert_eq!(self.sync, 0.),
            _ => panic!("unexpected hidden parameter write"),
        }
        self.writes.push((index, value));
        cell.params[usize::from(index)]
            .param_values
            .fill(ParamValue::from_float(value));
        if self.drift == Some(self.writes.len()) {
            cell.params[3].param_values[2] = ParamValue::from_float(0.8);
        }
        Ok(())
    }
}

impl Transport for Delay {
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
            reply.extend(bytes(26, &extended_catalog()));
            self.inner.bus.reply(command, reply);
            return Ok(());
        }
        if command == GRID {
            let request = Request::decode(raw)?;
            assert_eq!(request.action, UPDATE);
            return self.apply(&raw[request.encoded_len()..]);
        }
        self.inner.send(report)
    }
}

#[derive(Default, Clone)]
struct Archive {
    events: Vec<Value>,
    grids: BTreeMap<usize, Vec<u8>>,
}

impl Archive {
    fn run(&mut self, device: &mut Delay) -> Result<Value> {
        let plan = trial()?;
        let id = plan.review()["plan_id"].as_str().unwrap().to_owned();
        verify_models(device, plan.approve(&id)?, |mut row, grid| {
            let n = self.events.len() + 1;
            row["sequence"] = n.into();
            if let Some(bytes) = grid {
                self.grids.insert(n, bytes.to_vec());
                row["file"] = format!("grid-{n:06}.pb").into();
            }
            self.events.push(row);
            Ok(())
        })
    }

    fn replay(&self) -> Result<qc::Catalog> {
        let mut log = vec![];
        for event in &self.events {
            serde_json::to_writer(&mut log, event)?;
            log.push(b'\n');
        }
        qc::Catalog::from_target(&extended_catalog())?.with_trials(
            source()?,
            &serde_json::to_vec_pretty(trial()?.review())?,
            &log,
            |n| self.grids.get(&n).cloned().context("missing QC readback"),
        )
    }
}

#[test]
fn activate_probe_restore_and_deactivate_have_separate_bound_readbacks() -> Result<()> {
    let plan = trial()?;
    assert_eq!(plan.review()["version"], 6);
    assert_eq!(plan.review()["gated_control_tests"], 2);
    assert_eq!(plan.review()["max_gate_activations"], 1);
    assert_eq!(plan.review()["max_parameter_writes"], 8);
    assert_eq!(plan.review()["rehearsal"]["request_encodings"], 9);
    let other = VerificationPlan::extended(source()?, 8, &[37], 1, Isolation::default())?;
    assert_eq!(other.review()["max_parameter_writes"], 2);
    assert!(
        other
            .approve(plan.review()["plan_id"].as_str().unwrap())
            .is_err()
    );
    let mut device = Delay::new()?;
    let mut journal = Archive::default();
    let report = journal.run(&mut device)?;
    assert_eq!(
        device.writes,
        vec![
            (0, 1.),
            (0, 0.),
            (0, 1.),
            (1, 0.),
            (1, 0.5),
            (0, 0.),
            (2, 0.49),
            (2, 0.5)
        ]
    );
    assert_eq!(report["gated_controls_verified"], 2);
    assert_eq!(report["gate_activations"], 1);
    assert_eq!(report["shared_parameters_verified"], 3);
    assert_eq!(report["saved_preset_writes"], 0);
    let book = journal.replay()?;
    assert_eq!(
        book.summary()["isolated_tests"]["shared_parameters_verified"],
        3
    );
    for stage in ["activate_gate", "probe", "restore", "restore_gate"] {
        let mut bad = journal.clone();
        let i = bad
            .events
            .iter()
            .position(|e| e["intent"] == stage && e["probe_index"] == 1)
            .unwrap();
        bad.events[i]["index"] = 3.into();
        assert!(bad.replay().is_err());
        let mut missing = journal.clone();
        missing.grids.remove(&(i + 2));
        assert!(missing.replay().is_err());
    }
    let mut wrong = journal.clone();
    wrong.events[0]["plan_id"] = "stale".into();
    assert!(wrong.replay().is_err());
    journal.events.truncate(5);
    assert!(journal.replay().is_err());
    Ok(())
}

#[test]
fn an_unverified_switch_skips_both_dependent_probes() -> Result<()> {
    let mut device = Delay::new()?;
    device.sync = f32::from_bits(1);
    let mut journal = Archive::default();
    let report = journal.run(&mut device)?;
    assert!(device.writes.is_empty());
    assert_eq!(report["gate_activations"], 0);
    assert_eq!(report["gated_controls_verified"], 0);
    assert_eq!(
        report["models"][0]["skipped"][1]["skipped"],
        "unverified_gate"
    );
    assert_eq!(
        journal.replay()?.summary()["isolated_tests"]["shared_parameters_verified"],
        0
    );
    Ok(())
}

#[test]
fn collateral_on_gate_activation_stops_before_the_child() -> Result<()> {
    let mut device = Delay::new()?;
    device.drift = Some(3);
    let mut journal = Archive::default();
    assert!(journal.run(&mut device).is_err());
    assert_eq!(device.writes, vec![(0, 1.), (0, 0.), (0, 1.)]);
    assert_eq!(device.inner.recalls, 0);
    assert!(journal.replay().is_err());
    Ok(())
}
