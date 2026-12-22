//! Checked encoders for topology, grid bypass and scene commands. The
//! offline receiver decodes the framed body. The working-grid builder
//! can only take one update at a time and requires independent readback.
use super::{Address, Operation, SCENES, Split};
use crate::qc::{preset::Flag, wire};
use anyhow::{Context, Result, ensure};
use prost::{Message, Oneof};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const UPDATE: u32 = 1;
const READ: u32 = 3;

#[derive(Message, PartialEq)]
struct Change {
    #[prost(uint32, required, tag = "1")]
    action: u32,
    #[prost(uint64, required, tag = "2")]
    id: u64,
    #[prost(message, required, tag = "3")]
    preset: Patch,
}

#[derive(Message, PartialEq)]
struct Patch {
    #[prost(oneof = "Target", tags = "11,18,27,35")]
    target: Option<Target>,
}

#[derive(Oneof, PartialEq)]
enum Target {
    #[prost(message, tag = "11")]
    Chain(Lane),
    #[prost(message, tag = "18")]
    Bypass(Row),
    #[prost(message, tag = "27")]
    Stomp(super::Stomp),
    #[prost(message, tag = "35")]
    Latch(Latch),
}

// Required fields preserve a zero switch number and an explicit false.
#[derive(Message, PartialEq)]
struct Latch {
    #[prost(uint32, required, tag = "1")]
    index: u32,
    #[prost(bool, required, tag = "2")]
    momentary: bool,
}

// Port zero must be explicit when setting ports, and absent in an
// insertion or split. Sparse edits never include neighboring settings.
#[derive(Message, PartialEq)]
struct Lane {
    #[prost(uint32, optional, tag = "1")]
    input: Option<u32>,
    #[prost(uint32, optional, tag = "2")]
    output: Option<u32>,
    #[prost(oneof = "Part", tags = "5,6")]
    part: Option<Part>,
    #[prost(uint32, required, tag = "14")]
    row: u32,
}

#[derive(Oneof, PartialEq)]
enum Part {
    #[prost(message, tag = "5")]
    Add(Place),
    #[prost(message, tag = "6")]
    Points(Split),
}

#[derive(Message, PartialEq)]
struct Place {
    #[prost(uint32, required, tag = "1")]
    model: u32,
    #[prost(uint32, required, tag = "5")]
    column: u32,
}

#[derive(Message, PartialEq)]
struct Row {
    #[prost(message, required, tag = "1")]
    cell: Cell,
    #[prost(uint32, required, tag = "2")]
    row: u32,
}

#[derive(Message, PartialEq)]
struct Cell {
    // Off is an empty flag *inside a present record*.
    #[prost(message, required, tag = "1")]
    active_scene: Flag,
    #[prost(uint32, required, tag = "2")]
    column: u32,
}

#[derive(Message, PartialEq)]
struct Scene {
    #[prost(uint32, required, tag = "1")]
    action: u32,
    #[prost(uint64, required, tag = "2")]
    id: u64,
    #[prost(uint32, optional, tag = "3")]
    selected: Option<u32>,
}

#[derive(Message, PartialEq)]
struct Label {
    #[prost(uint32, required, tag = "1")]
    action: u32,
    #[prost(uint64, required, tag = "2")]
    id: u64,
    #[prost(int32, tag = "3")]
    index: i32,
    #[prost(string, tag = "4")]
    label: String,
}

#[derive(Message, PartialEq)]
struct Color {
    #[prost(uint32, required, tag = "1")]
    action: u32,
    #[prost(uint64, required, tag = "2")]
    id: u64,
    #[prost(int32, tag = "3")]
    index: i32,
    #[prost(uint32, tag = "4")]
    color: u32,
}

fn index(s: char) -> Result<u32> {
    let pos = SCENES
        .iter()
        .position(|&v| v == s)
        .context("unknown QC scene")?;
    Ok(pos as u32)
}

fn letter(index: u32) -> Result<char> {
    SCENES
        .get(index as usize)
        .copied()
        .context("invalid QC scene reply")
}

type Exchange<'a> = dyn FnMut(u16, &[u8]) -> Result<Vec<u8>> + 'a;

struct Receiver<'a, 'b> {
    frame: &'a mut Exchange<'b>,
    counts: BTreeMap<&'static str, usize>,
    selected: Option<u32>,
    confirmed: Option<char>,
    last_id: u64,
    largest: usize,
}

fn decode<M: Message + Default + PartialEq>(expected: &M, data: &[u8]) -> Result<M> {
    let got = M::decode(data)?;
    ensure!(
        got == *expected && got.encode_to_vec() == data,
        "changed or ambiguous QC request"
    );
    Ok(got)
}

impl Receiver<'_, '_> {
    fn roundtrip<M: Message + Default + PartialEq>(
        &mut self,
        kind: &'static str,
        id: u64,
        command: u16,
        msg: M,
    ) -> Result<M> {
        ensure!(id > self.last_id, "duplicate QC request ID");
        let sent = msg.encode_to_vec();
        let data = (self.frame)(command, &sent)?;
        let decoded = decode(&msg, &data)?;
        self.largest = self.largest.max(sent.len());
        *self.counts.entry(kind).or_default() += 1;
        self.last_id = id;
        Ok(decoded)
    }

    fn grid(&mut self, kind: &'static str, id: u64, target: Target) -> Result<Target> {
        let msg = Change {
            action: UPDATE,
            id,
            preset: Patch {
                target: Some(target),
            },
        };
        self.roundtrip(kind, id, wire::GRID, msg)?
            .preset
            .target
            .context("missing grid target")
    }

    fn lane(
        &mut self,
        kind: &'static str,
        id: u64,
        row: u8,
        ports: Option<(u32, u32)>,
        part: Option<Part>,
    ) -> Result<Lane> {
        ensure!(
            row < 4 && (ports.is_some() != part.is_some()),
            "ambiguous QC lane operation"
        );
        let target = Target::Chain(Lane {
            row: row.into(),
            input: ports.map(|p| p.0),
            output: ports.map(|p| p.1),
            part,
        });
        let Target::Chain(lane) = self.grid(kind, id, target)? else {
            anyhow::bail!("unexpected QC bypass")
        };
        Ok(lane)
    }

    fn apply(&mut self, id: u64, op: &mut Operation) -> Result<()> {
        match op {
            Operation::Stomp { mapping } if super::stomp::primary(mapping) => {
                let Target::Stomp(got) = self.grid("stomp", id, Target::Stomp(mapping.clone()))?
                else {
                    anyhow::bail!("missing QC stomp mapping")
                };
                *mapping = got;
            }
            Operation::Momentary { index, enabled } if *index < 8 && !*enabled => {
                let Target::Latch(got) = self.grid(
                    "latch",
                    id,
                    Target::Latch(Latch {
                        index: *index,
                        momentary: false,
                    }),
                )?
                else {
                    anyhow::bail!("missing QC stomp mode")
                };
                *index = got.index;
                *enabled = got.momentary;
            }
            Operation::Route {
                row,
                input_port,
                output_port,
                points,
                ..
            } => {
                let lane = self.lane("ports", id, *row, Some((*input_port, *output_port)), None)?;
                *input_port = lane.input.context("missing QC input port")?;
                *output_port = lane.output.context("missing QC output port")?;
                *row = u8::try_from(lane.row)?;
                if let [point] = points.as_mut_slice() {
                    let lane = self.lane(
                        "split_points",
                        id + 1,
                        *row,
                        None,
                        Some(Part::Points(point.clone())),
                    )?;
                    let Some(Part::Points(data)) = lane.part else {
                        anyhow::bail!("missing QC split points")
                    };
                    *point = data;
                } else {
                    ensure!(points.is_empty(), "multiple QC split records");
                }
            }
            Operation::Insert {
                at: Address::Cell { row, column },
                model,
                ..
            } => {
                ensure!(*model != 0 && *column < 8, "invalid QC model insertion");
                let part = Part::Add(Place {
                    model: *model,
                    column: (*column).into(),
                });
                let lane = self.lane("insert", id, *row, None, Some(part))?;
                let Some(Part::Add(place)) = lane.part else {
                    anyhow::bail!("missing QC insertion")
                };
                *model = place.model;
                *row = u8::try_from(lane.row)?;
                *column = u8::try_from(place.column)?;
            }
            Operation::Bypass {
                at: Address::Cell { row, column },
                bypassed,
                scene,
                ..
            } => {
                ensure!(
                    *row < 4 && *column < 8 && *scene == self.confirmed && self.selected.is_none(),
                    "unconfirmed QC bypass destination"
                );
                let cell = Cell {
                    column: (*column).into(),
                    active_scene: Flag { bypass: *bypassed },
                };
                let target = Target::Bypass(Row {
                    row: (*row).into(),
                    cell,
                });
                let Target::Bypass(mask) = self.grid("bypass", id, target)? else {
                    anyhow::bail!("missing QC bypass")
                };
                *row = u8::try_from(mask.row)?;
                *column = u8::try_from(mask.cell.column)?;
                *bypassed = mask.cell.active_scene.bypass;
            }
            Operation::Label { scene, label } => {
                let msg = Label {
                    action: UPDATE,
                    id,
                    index: index(*scene)? as i32,
                    label: label.clone(),
                };
                let got = self.roundtrip("scene_label", id, wire::SCENE_LABEL, msg)?;
                *scene = letter(got.index as u32)?;
                *label = got.label;
            }
            Operation::Color { scene, color } => {
                let msg = Color {
                    action: UPDATE,
                    id,
                    index: index(*scene)? as i32,
                    color: *color,
                };
                let got = self.roundtrip("scene_color", id, wire::SCENE_COLOR, msg)?;
                *scene = letter(got.index as u32)?;
                *color = got.color;
            }
            Operation::SelectScene { scene } => {
                ensure!(self.selected.is_none(), "QC scene selection still pending");
                let msg = Scene {
                    action: UPDATE,
                    id,
                    selected: Some(index(*scene)?),
                };
                let received = self.roundtrip("scene_select", id, wire::SCENE, msg)?;
                self.selected = received.selected;
                self.confirmed = None;
                *scene = letter(self.selected.context("missing selected scene")?)?;
            }
            Operation::ConfirmScene { scene } => {
                let query = Scene {
                    action: READ,
                    id,
                    selected: None,
                };
                let requested = self.roundtrip("scene_read", id, wire::SCENE, query)?;
                // This reply comes from simulated receiver state, never the
                // expected scene in the instruction being verified.
                let reply = Scene {
                    action: UPDATE,
                    id: requested.id,
                    selected: self.selected.take(),
                };
                *scene = confirm(&reply.encode_to_vec(), id, *scene)?;
                self.confirmed = Some(*scene);
            }
            Operation::Value { scene, .. } => {
                ensure!(
                    self.selected.is_none() && *scene == self.confirmed,
                    "QC value without the expected scene"
                );
            }
            _ => {}
        }
        Ok(())
    }
}

fn confirm(bytes: &[u8], id: u64, expected: char) -> Result<char> {
    let got = decode(
        &Scene {
            action: UPDATE,
            id,
            selected: Some(index(expected)?),
        },
        bytes,
    )?;
    letter(got.selected.context("absent active QC scene")?)
}

fn receive(ops: &mut [Operation], frame: &mut Exchange<'_>) -> Result<Value> {
    let mut r = Receiver {
        frame,
        counts: BTreeMap::new(),
        selected: None,
        confirmed: None,
        last_id: 0,
        largest: 0,
    };
    for (i, op) in ops.iter_mut().enumerate() {
        r.apply(super::request_id(i), op)
            .with_context(|| format!("QC topology or scene operation {}", i + 1))?;
    }
    ensure!(
        r.selected.is_none() && r.confirmed == Some('A'),
        "unconfirmed final QC scene"
    );
    Ok(
        json!({"offline_only":true,"transmitted":false,"verified_on_device":false,
        "hid_roundtrips":r.counts.values().sum::<usize>(),"by_type":r.counts,
        "largest_body_bytes":r.largest,"scene_feedback":"simulated","finish_scene":"A",
        "includes_grid_bypass_values":true,"includes_lane_bypass_flags":false,
        "includes_midi":false,"includes_model_defaults":false}),
    )
}

/// Encode one independently framed operation. No batch or arbitrary
/// instruction bytes are accepted from the caller.
pub(super) fn one(id: u64, scene: char, step: &super::action::Action) -> Result<(u16, Vec<u8>)> {
    encode(id, scene, step, false)
}

// Clearing a split requires the prior checked branch and its own evidence.
// A regular Action::Split must never implicitly erase one.
pub(super) fn clear_split(id: u64, row: u8) -> Result<(u16, Vec<u8>)> {
    ensure!(id > 0, "invalid QC message ID");
    encode(
        id,
        'A',
        &super::action::Action::Split {
            row,
            points: Split { split: -1, mix: -1 },
        },
        true,
    )
}

fn encode(
    id: u64,
    scene: char,
    step: &super::action::Action,
    clearing: bool,
) -> Result<(u16, Vec<u8>)> {
    use super::action::Action;
    let mut result = None;
    let mut frame = |command: u16, data: &[u8]| {
        ensure!(result.is_none(), "multiple QC working messages");
        let bytes = wire::check_report(command, data)?;
        result = Some((command, bytes.clone()));
        Ok(bytes)
    };
    let mut r = Receiver {
        frame: &mut frame,
        counts: BTreeMap::new(),
        selected: None,
        confirmed: None,
        last_id: 0,
        largest: 0,
    };
    match step {
        Action::Ports { row, input, output } => {
            r.lane("ports", id, *row, Some((*input, *output)), None)?;
        }
        Action::Split { row, points } => {
            ensure!(
                matches!(*row, 0 | 2)
                    && (clearing
                        || ((1..8).contains(&points.split)
                            && (points.split + 1..8).contains(&points.mix))),
                "unsupported QC split"
            );
            r.lane(
                "split_points",
                id,
                *row,
                None,
                Some(Part::Points(points.clone())),
            )?;
        }
        Action::Insert { row, column, model } => {
            ensure!(*column < 8 && *model != 0, "invalid QC insertion");
            let part = Part::Add(Place {
                model: *model,
                column: u32::from(*column),
            });
            r.lane("insert", id, *row, None, Some(part))?;
        }
        Action::Setting {
            change: op @ Operation::Stomp { .. },
        } => {
            ensure!(scene == 'A', "stomp creation requires scene A");
            r.apply(id, &mut op.clone())?;
        }
        Action::Setting {
            change:
                op @ (Operation::Label { .. }
                | Operation::Color { .. }
                | Operation::SelectScene { .. }
                | Operation::Bypass { .. }),
        } => {
            if matches!(op, Operation::Bypass { scene: Some(_), .. }) {
                r.confirmed = Some(scene);
            }
            r.apply(id, &mut op.clone())?;
        }
        _ => anyhow::bail!("unsupported QC working operation"),
    }
    result.context("missing QC working message")
}

pub(super) fn exercise(ops: &mut [Operation]) -> Result<Value> {
    receive(ops, &mut wire::check_report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::qc::source::install::{Compiler, Definition};
    use crate::qc::source::tests::grid;

    fn example() -> Result<Vec<Operation>> {
        Compiler::compile(&Definition::read(&grid())?)
    }

    #[test]
    fn explicit_grid_zeroes_and_omitted_label_index_are_distinct() -> Result<()> {
        let mut ops = vec![
            Operation::Route {
                row: 0,
                input_port: 0,
                output_port: 0,
                points: vec![Split { split: 0, mix: 3 }],
                split_bypass: vec![],
                mix_bypass: vec![],
            },
            Operation::Insert {
                at: Address::Cell { row: 0, column: 0 },
                model: 45,
                bypass_expression: vec![],
                expression_bypass_info: vec![],
                notify: None,
                sidechain_sink: None,
                sidechain_source: None,
            },
            Operation::Bypass {
                at: Address::Cell { row: 0, column: 0 },
                model: 45,
                bypassed: false,
                scene: None,
            },
            Operation::Label {
                scene: 'A',
                label: "X".into(),
            },
            Operation::Color {
                scene: 'A',
                color: 15,
            },
            Operation::SelectScene { scene: 'A' },
            Operation::ConfirmScene { scene: 'A' },
        ];
        let mut packets = vec![];
        receive(&mut ops, &mut |code, body| {
            packets.push((code, body.to_owned()));
            wire::check_report(code, body)
        })?;
        // Hand-written wire expectations. A sparse row never expands to the
        // entire grid. A scene READ contains no proposed active index.
        let expected: &[(u16, &[u8])] = &[
            (1, &[8, 1, 16, 1, 26, 8, 90, 6, 8, 0, 16, 0, 112, 0]),
            (1, &[8, 1, 16, 2, 26, 8, 90, 6, 50, 2, 16, 3, 112, 0]),
            (
                1,
                &[8, 1, 16, 3, 26, 10, 90, 8, 42, 4, 8, 45, 40, 0, 112, 0],
            ),
            (
                1,
                &[8, 1, 16, 5, 26, 11, 146, 1, 8, 10, 4, 10, 0, 16, 0, 16, 0],
            ),
            (23, &[8, 1, 16, 7, 34, 1, b'X']),
            (48, &[8, 1, 16, 9, 32, 15]),
            (13, &[8, 1, 16, 11, 24, 0]),
            (13, &[8, 3, 16, 13]),
        ];
        assert_eq!(packets.len(), expected.len());
        for ((code, body), &(want, data)) in packets.into_iter().zip(expected) {
            assert_eq!((code, body.as_slice()), (want, data));
        }
        Ok(())
    }

    #[test]
    fn topology_scene_or_bypass_corruption_stops_at_that_message() -> Result<()> {
        let mut packets = vec![];
        let report = receive(&mut example()?, &mut |command, bytes| {
            packets.push((command, bytes.to_vec()));
            wire::check_report(command, bytes)
        })?;
        assert_eq!(report["by_type"]["scene_read"], 9);
        assert_eq!(report["by_type"]["bypass"], 9);
        assert_eq!(report["by_type"]["insert"], 2);
        for i in 0..packets.len() {
            let mut seen = 0;
            let failed = receive(&mut example()?, &mut |command, bytes| {
                let mut copy = wire::check_report(command, bytes)?;
                if seen == i {
                    *copy.last_mut().unwrap() ^= 1;
                }
                seen += 1;
                Ok(copy)
            });
            assert!(failed.is_err(), "accepted mutation at {i}");
            assert_eq!(seen, i + 1, "continued after failure");
        }
        Ok(())
    }

    #[test]
    fn scene_a_needs_a_fresh_explicit_zero_and_false_bypass_needs_a_flag() -> Result<()> {
        assert_eq!(confirm(&[8, 1, 16, 9, 24, 0], 9, 'A')?, 'A');
        for input in [
            &[8, 3, 16, 9][..],
            &[8, 1, 16, 9],
            &[8, 1, 16, 8, 24, 0],
            &[8, 1, 16, 9, 24, 1],
            &[8, 1, 16, 9, 24, 0, 24, 0],
        ] {
            assert!(confirm(input, 9, 'A').is_err());
        }
        let mut ops = example()?;
        let i = ops
            .iter()
            .position(|step| matches!(step, Operation::ConfirmScene { scene: 'B' }))
            .unwrap();
        ops.remove(i);
        assert!(exercise(&mut ops).is_err());
        let off = Cell {
            column: 0,
            active_scene: Flag { bypass: false },
        };
        assert!(decode(&off, &[16, 0]).is_err());
        assert!(decode(&off, &[10, 0, 16, 1]).is_err());
        Ok(())
    }
}
