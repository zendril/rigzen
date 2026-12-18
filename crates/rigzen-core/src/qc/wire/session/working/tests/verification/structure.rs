//! The receiver interprets the expected wire bytes independently. The
//! verification request encoder never supplies the synthetic response.
use super::*;
use crate::qc::{source::repository::tests::structure_catalog, wire::StructuralTest};
use StructuralTest::{Move, Remove, Replace};
mod proof;
use std::collections::BTreeMap;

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
        structure_catalog(),
    )
}
fn preview(kind: StructuralTest) -> Result<VerificationPlan> {
    VerificationPlan::structure(source()?, 8, kind, Isolation::default())
}

#[derive(Clone, Copy)]
enum Fault {
    Uncertain,
    Neighbor,
    OldBypass,
    WrongDefault,
    BrokenReturn,
    Route,
}
struct Board {
    receiver: Receiver,
    kind: StructuralTest,
    fault: Option<(usize, Fault)>,
}
impl Board {
    fn new(kind: StructuralTest) -> Result<Self> {
        Ok(Self {
            receiver: Receiver::new(Failure::None, false)?,
            kind,
            fault: None,
        })
    }
    fn grid(&mut self, raw: &[u8]) -> Result<()> {
        let request = Request::decode(raw)?;
        let count = self.receiver.edits;
        let (id, col) = match (self.kind, count) {
            (Replace, 1) => (4003u32, 2),
            (Replace, 2) | (Move | Remove, 1) => (16005, 0),
            (Replace, 3 | 5) | (Move | Remove, 2) | (Remove, 4) => (10, 2),
            (Replace, 4) => (4003, 2),
            (Remove, 3) => (0, 2),
            _ => panic!("unexpected QC grid operation"),
        };
        let mut cell = vec![];
        if id != 0 {
            cell.push(8);
            prost::encoding::encode_varint(id.into(), &mut cell);
        }
        cell.extend([40, col]);
        let expected = bytes(26, &bytes(90, &[bytes(42, &cell), vec![112, 2]].concat()));
        assert_eq!(request.action, if id == 0 { 2 } else { 1 });
        assert!(request.id > 0);
        assert_eq!(&raw[request.encoded_len()..], &expected);
        let grid = &mut self.receiver.grid;
        let i = col as usize;
        if id == 0 {
            let mut blank = buffer(0)?;
            grid.chains[2].models[i] = blank.chains[2].models.remove(i);
            grid.bypass[2].columns[i] = blank.bypass[2].columns.remove(i);
        } else {
            grid.chains[2].models[i] = Block {
                hash: id,
                params: std::iter::repeat_n(
                    if id == 4003 { 0.625 } else { 0.5 },
                    if id == 4003 { 5 } else { 3 },
                )
                .chain([0.])
                .map(|value| qc::preset::Param {
                    param_values: vec![ParamValue::from_float(value); 8],
                    ..Default::default()
                })
                .collect(),
                ..Default::default()
            };
            grid.bypass[2].columns[i].scene_mode = Some(false);
            grid.bypass[2].columns[i].scenes = vec![qc::preset::Flag { bypass: false }; 8];
        }
        Ok(())
    }
    fn drop_cell(&mut self, raw: &[u8]) {
        assert_eq!(self.kind, Move);
        let (from, to) = match self.receiver.edits {
            3 => (2u8, 4u8),
            4 => (4, 2),
            _ => panic!("unplanned move"),
        };
        let mut lanes = vec![];
        for row in 0..4 {
            let mut ids = vec![];
            for col in 0..8 {
                let id = match (row, col) {
                    (2, 0) => 16005,
                    (2, c) if c == from => 10,
                    _ => 0,
                };
                prost::encoding::encode_varint(id, &mut ids);
            }
            lanes.extend(bytes(10, &bytes(10, &ids)));
        }
        assert_eq!(
            raw,
            [
                bytes(18, &[8, 2, 16, from, 24, 2, 32, to, 40, 1]),
                bytes(26, &lanes)
            ]
            .concat()
        );
        self.receiver.grid.chains[2]
            .models
            .swap(from as usize, to as usize);
        self.receiver.grid.bypass[2]
            .columns
            .swap(from as usize, to as usize);
    }
}
impl Transport for Board {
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
            let mut payload = Request {
                action: UPDATE,
                id: request.id,
            }
            .encode_to_vec();
            payload.extend(bytes(26, &structure_catalog()));
            self.receiver.bus.reply(command, payload);
            return Ok(());
        }
        if !matches!(command, GRID | 12) {
            return self.receiver.send(report);
        }
        self.receiver.edits += 1;
        self.receiver.dirty = true;
        if command == 12 {
            self.drop_cell(raw);
        } else {
            self.grid(raw)?;
        }
        if let Some((n, fault)) = self.fault
            && self.receiver.edits == n
        {
            let grid = &mut self.receiver.grid;
            match fault {
                Fault::Uncertain => anyhow::bail!("uncertain structural write"),
                Fault::Neighbor => {
                    grid.chains[2].models[0].params[0].param_values[3] = ParamValue::from_float(0.9)
                }
                Fault::OldBypass => {
                    grid.bypass[2].columns[2].scenes = vec![qc::preset::Flag { bypass: true }; 8]
                }
                Fault::WrongDefault => grid.chains[2].models[2].params[0]
                    .param_values
                    .fill(ParamValue::from_float(0.75)),
                Fault::BrokenReturn => {
                    grid.chains[2].models[2].params[1].param_values[2] = ParamValue::from_float(1.)
                }
                Fault::Route => grid.chains[2].out_portid = 19,
            }
        }
        Ok(())
    }
}

#[derive(Default, Clone)]
struct Archive {
    events: Vec<Value>,
    grids: BTreeMap<usize, Vec<u8>>,
}
impl Archive {
    fn run(&mut self, device: &mut Board) -> Result<Value> {
        let plan = preview(device.kind)?;
        let approval = plan.review()["plan_id"].as_str().unwrap().to_owned();
        verify_models(device, plan.approve(&approval)?, |mut row, grid| {
            let n = self.events.len() + 1;
            row["sequence"] = n.into();
            if let Some(data) = grid {
                row["file"] = format!("grid-{n:06}.pb").into();
                self.grids.insert(n, data.to_vec());
            }
            self.events.push(row);
            Ok(())
        })
    }
    fn replay(&self, catalog: qc::Catalog, review: &Value) -> Result<qc::Catalog> {
        let mut journal = vec![];
        for row in &self.events {
            serde_json::to_writer(&mut journal, row)?;
            journal.push(b'\n');
        }
        catalog.with_trials(
            source()?,
            &serde_json::to_vec_pretty(review)?,
            &journal,
            |n| {
                self.grids
                    .get(&n)
                    .cloned()
                    .context("missing structural readback")
            },
        )
    }
}

#[test]
fn each_operation_needs_its_own_exact_reversible_trial() -> Result<()> {
    let mut book = qc::Catalog::from_target(&structure_catalog())?;
    for kind in [Remove, Replace, Move] {
        assert!(!book.structure_verified(kind));
        let plan = preview(kind)?;
        let review = plan.review();
        let id = review["plan_id"].as_str().unwrap();
        assert!(
            preview(if kind == Move { Remove } else { Move })?
                .approve(id)
                .is_err()
        );
        assert_eq!(review["saved_preset_writes"], 0);
        assert_eq!(review["disconnected_row"], 3);
        let mut bench = Board::new(kind)?;
        let mut evidence = Archive::default();
        let result = evidence.run(&mut bench)?;
        assert_eq!(result["clean_blank"], true);
        assert_eq!(result["cell_restored"], true);
        assert_eq!(bench.receiver.edits, if kind == Replace { 5 } else { 4 });
        assert_eq!(bench.receiver.recalls, 2);
        assert_eq!(bench.receiver.position, 7);
        assert!(!bench.receiver.dirty);
        assert_eq!(
            bench.receiver.grid.encode_to_vec(),
            source()?.working_grid()
        );
        book = evidence.replay(book, review)?;
        assert!(book.structure_verified(kind));
        assert!(book.check_trial_device(&digest(b"different")).is_err());
        assert!(
            evidence
                .replay(qc::Catalog::from_target(&verification_catalog())?, review)
                .is_err()
        );
    }
    assert!(!book.has_model_trials());
    Ok(())
}

#[test]
fn first_structural_discrepancy_or_unknown_delivery_stops_without_a_retry() -> Result<()> {
    for (kind, n, fault) in [
        (Move, 3, Fault::Uncertain),
        (Move, 3, Fault::Neighbor),
        (Move, 4, Fault::BrokenReturn),
        (Remove, 3, Fault::OldBypass),
        (Remove, 4, Fault::BrokenReturn),
        (Replace, 4, Fault::WrongDefault),
        (Replace, 5, Fault::BrokenReturn),
        (Replace, 2, Fault::Route),
    ] {
        let mut board = Board::new(kind)?;
        board.fault = Some((n, fault));
        let mut archive = Archive::default();
        assert!(archive.run(&mut board).is_err());
        assert_eq!(board.receiver.edits, n);
        assert_eq!(board.receiver.recalls, usize::from(kind == Replace));
        assert!(
            archive
                .replay(
                    qc::Catalog::from_target(&structure_catalog())?,
                    preview(kind)?.review()
                )
                .is_err()
        );
    }
    Ok(())
}
