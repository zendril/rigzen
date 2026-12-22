//! The receiver interprets the expected wire bytes independently. The
//! verification request encoder never supplies the synthetic response.
use super::*;
use crate::qc::{source::repository::tests::structure_catalog, wire::StructuralTest};
use StructuralTest::{Collapse, Move, Remove, Replace, Transfer};
mod parallel;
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
    parallel: bool,
    receiver: Receiver,
    kind: StructuralTest,
    fault: Option<(usize, Fault)>,
}
impl Board {
    fn new(kind: StructuralTest) -> Result<Self> {
        Ok(Self {
            parallel: false,
            receiver: Receiver::new(Failure::None, false)?,
            kind,
            fault: None,
        })
    }
    fn grid(&mut self, raw: &[u8]) -> Result<()> {
        let request = Request::decode(raw)?;
        let count = self.receiver.edits;
        if self.parallel && (count == 1 || (self.kind == Replace && count == 6)) {
            assert!(request.id > 0);
            assert_eq!(request.action, 1);
            assert_eq!(
                &raw[request.encoded_len()..],
                &bytes(26, &bytes(90, &[50, 4, 8, 1, 16, 4, 112, 2]))
            );
            self.receiver.grid.chains[2].split_control_points = vec![Split { split: 1, mix: 4 }];
            return Ok(());
        }
        if self.kind == Collapse && count == 5 {
            assert_eq!(request.action, 1);
            assert!(request.id > 0);
            let mut split = vec![8];
            prost::encoding::encode_varint(u64::MAX, &mut split);
            split.push(16);
            prost::encoding::encode_varint(u64::MAX, &mut split);
            assert_eq!(
                &raw[request.encoded_len()..],
                &bytes(26, &bytes(90, &[bytes(50, &split), vec![112, 2]].concat()))
            );
            self.receiver.grid.chains[2].split_control_points = vec![Split { split: -1, mix: -1 }];
            return Ok(());
        }
        let (id, row, col) = if self.parallel {
            match (self.kind, count) {
                (_, 2) | (Replace, 7) => (16005, 2u8, 1u8),
                (Collapse, 3) => (10, 3, 2),
                (Collapse, 4) => (0, 3, 2),
                (_, 3) | (Replace, 8) => (16005, 3, 1),
                (Replace, 4 | 10) => (4003, 2, 2),
                (Replace, 5 | 13) => (4003, 3, 2),
                (Replace, 9 | 11) | (Move | Remove | Transfer, 4) | (Remove, 6) => (10, 2, 2),
                (Replace, 12 | 14) | (Move | Remove | Transfer, 7) | (Remove, 9) => (10, 3, 2),
                (Remove, 5) => (0, 2, 2),
                (Remove, 8) => (0, 3, 2),
                _ => panic!("unexpected QC parallel request"),
            }
        } else {
            let (id, col) = match (self.kind, count) {
                (Replace, 1) => (4003u32, 2),
                (Replace, 2) | (Move | Remove, 1) => (16005, 0),
                (Replace, 3 | 5) | (Move | Remove, 2) | (Remove, 4) => (10, 2),
                (Replace, 4) => (4003, 2),
                (Remove, 3) => (0, 2),
                _ => panic!("unexpected QC grid operation"),
            };
            (id, 2, col)
        };
        let mut cell = vec![];
        if id != 0 {
            cell.push(8);
            prost::encoding::encode_varint(id.into(), &mut cell);
        }
        cell.extend([40, col]);
        let expected = bytes(26, &bytes(90, &[bytes(42, &cell), vec![112, row]].concat()));
        assert_eq!(request.action, if id == 0 { 2 } else { 1 });
        assert!(request.id > 0);
        assert_eq!(&raw[request.encoded_len()..], &expected);
        let grid = &mut self.receiver.grid;
        let i = col as usize;
        let row = usize::from(row);
        if id == 0 {
            let mut blank = buffer(0)?;
            grid.chains[row].models[i] = blank.chains[row].models.remove(i);
            grid.bypass[row].columns[i] = blank.bypass[row].columns.remove(i);
        } else {
            grid.chains[row].models[i] = Block {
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
            grid.bypass[row].columns[i].scene_mode = Some(false);
            grid.bypass[row].columns[i].scenes = vec![qc::preset::Flag { bypass: false }; 8];
        }
        Ok(())
    }
    fn drop_cell(&mut self, raw: &[u8]) {
        assert!(matches!(self.kind, Move | Transfer));
        let (row, from, to) = match (self.parallel, self.receiver.edits) {
            (false, 3) | (true, 5) => (2u8, 2u8, 4u8),
            (false, 4) | (true, 6) => (2, 4, 2),
            (true, 8) => (3, 2, 4),
            (true, 9) => (3, 4, 2),
            _ => panic!("unplanned QC move"),
        };
        let (row, target) = match (self.kind, self.receiver.edits) {
            (Transfer, 5 | 9) => (2, 3),
            (Transfer, 6 | 8) => (3, 2),
            _ => (row, row),
        };
        let mut lanes = vec![];
        for lane in &self.receiver.grid.chains {
            let mut ids = vec![];
            for block in &lane.models {
                prost::encoding::encode_varint(block.hash.into(), &mut ids);
            }
            lanes.extend(bytes(10, &bytes(10, &ids)));
        }
        assert_eq!(
            raw,
            [
                bytes(18, &[8, row, 16, from, 24, target, 32, to, 40, 1]),
                bytes(26, &lanes)
            ]
            .concat()
        );
        if self.kind == Transfer {
            let grid = &mut self.receiver.grid;
            let (from, to) = (from as usize, to as usize);
            let (row, target) = (row as usize, target as usize);
            let moved = std::mem::take(&mut grid.chains[row].models[from]);
            grid.chains[row].models[from] =
                std::mem::replace(&mut grid.chains[target].models[to], moved);
            let mask = std::mem::take(&mut grid.bypass[row].columns[from]);
            grid.bypass[row].columns[from] =
                std::mem::replace(&mut grid.bypass[target].columns[to], mask);
            return;
        }
        self.receiver.grid.chains[usize::from(row)]
            .models
            .swap(from as usize, to as usize);
        self.receiver.grid.bypass[usize::from(row)]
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
        let plan = if device.parallel {
            parallel::preview_pair(device.kind)?
        } else {
            preview(device.kind)?
        };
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
