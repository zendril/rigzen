//! Compile typed, positional operations for the offline receiver and a
//! restricted subset for the guarded unsaved builder. No full-grid
//! update, native file import, source slot or copy fallback.
use super::{
    Definition, Expression, Firmware, Model, SCENES, States, flags, parameter_in, plain_expression,
    preset,
};
use crate::qc::preset::{BypassInfo, MidiMessage, ParamValue, Split, Stomp};
use anyhow::{Context, Result, ensure};
use prost::Message;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

mod action;

// Isolated tests always use the disconnected third row of a verified blank.
pub(in crate::qc) fn test_insertion(id: u64, model: u32) -> Result<Vec<u8>> {
    isolated_insertion(id, 0, model)
}

pub(in crate::qc) fn isolated_insertion(id: u64, column: u8, model: u32) -> Result<Vec<u8>> {
    isolated_row_insertion(id, 2, column, model)
}

pub(in crate::qc) fn isolated_row_insertion(
    id: u64,
    row: u8,
    column: u8,
    model: u32,
) -> Result<Vec<u8>> {
    ensure!(
        matches!(row, 2 | 3) && column < 8,
        "invalid isolated QC address"
    );
    let (command, body) = action::Action::Insert { row, column, model }.request(id, 'A')?;
    ensure!(
        command == crate::qc::wire::GRID,
        "invalid insertion command"
    );
    Ok(body)
}

pub(in crate::qc) fn isolated_split(id: u64, points: Split) -> Result<(u16, Vec<u8>)> {
    action::Action::Split { row: 2, points }.request(id, 'A')
}

pub(in crate::qc) fn isolated_clear_split(id: u64) -> Result<(u16, Vec<u8>)> {
    grid_requests::clear_split(id, 2)
}

pub(in crate::qc) fn isolated_bypass(
    id: u64,
    column: u8,
    model: u32,
    bypassed: bool,
) -> Result<Vec<u8>> {
    ensure!(column < 8 && model != 0, "invalid QC bypass address");
    let (command, body) = action::Action::Setting {
        change: Operation::Bypass {
            at: Address::Cell { row: 2, column },
            model,
            scene: None,
            bypassed,
        },
    }
    .request(id, 'A')?;
    ensure!(command == crate::qc::wire::GRID, "invalid bypass command");
    Ok(body)
}

mod adapt;
pub(crate) use adapt::adapt;
mod capabilities;
pub(crate) use capabilities::capabilities;
mod compute;
mod defaults;
pub(crate) use defaults::Defaults;
mod observations;
pub(in crate::qc) mod on_load;
mod working;
pub(crate) use working::retain_stored_ports;
pub use working::{
    LeavePermit, PortPlan, PortResult, SavePermit, SavePlan, StudyPlan, StudyResult, WorkingPermit,
    WorkingPlan,
};
mod checkpoint;
pub(crate) use checkpoint::checkpoint;
mod grid_requests;
mod paths;
pub use paths::StudyLayout;
pub(super) fn trace(source: &Definition) -> Value {
    paths::audit(source)
}
mod readiness;
pub(crate) use readiness::{readiness, sole_pc};
mod receiver;
mod setlist;
mod sparse;
pub(in crate::qc) use sparse::isolated_asset;
pub(in crate::qc) use sparse::{catalog_assign, catalog_scalar};
mod start;
mod stomp;
pub mod tone;
use receiver::Grid;
pub(crate) use setlist::{Setlist, hardware_gaps};
pub(crate) use start::{blank_review, decode_working};
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind", deny_unknown_fields)]
enum Address {
    Cell { row: u8, column: u8 },
    Input { row: u8 },
    Output { row: u8 },
    Splitter { row: u8 },
    Combined { row: u8 },
    Mixer { row: u8 },
    Tempo,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Table {
    OnLoad,
    General,
    GeneralV2,
}

/// Internal instruction stream. CLI exports it only as a reproducible
/// receipt. The engine never accepts a caller-supplied instruction file.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "op", deny_unknown_fields)]
enum Operation {
    Begin {
        name: String,
        volume: f32,
        pan: f32,
        tempo: Option<u32>,
        scene_tempo: Vec<u32>,
        firmware: Firmware,
        layout_codes: [u32; 2],
        recompile_codes: [u32; 2],
        migration_flag: bool,
        side_chain_follow_exists: bool,
    },
    Route {
        row: u8,
        input_port: u32,
        output_port: u32,
        points: Vec<Split>,
        split_bypass: Vec<bool>,
        mix_bypass: Vec<bool>,
    },
    Insert {
        at: Address,
        model: u32,
        bypass_expression: Vec<Expression>,
        expression_bypass_info: Vec<BypassInfo>,
        notify: Option<bool>,
        sidechain_sink: Option<bool>,
        sidechain_source: Option<bool>,
    },
    Parameter {
        at: Address,
        model: u32,
        index: usize,
        scene_assigned: bool,
        expression: Expression,
    },
    Value {
        at: Address,
        model: u32,
        index: usize,
        scene: Option<char>,
        value: ParamValue,
    },
    AssignBypass {
        at: Address,
        model: u32,
        scene_assigned: bool,
    },
    Bypass {
        at: Address,
        model: u32,
        scene: Option<char>,
        bypassed: bool,
    },
    Stomp {
        mapping: Stomp,
    },
    StompLabel {
        index: u32,
        single: bool,
        label: String,
    },
    Momentary {
        index: u32,
        enabled: bool,
    },
    Midi {
        table: Table,
        index: usize,
        message: MidiMessage,
    },
    Label {
        scene: char,
        label: String,
    },
    Color {
        scene: char,
        color: u32,
    },
    DefaultScene {
        scene: char,
    },
    SelectScene {
        scene: char,
    },
    ConfirmScene {
        scene: char,
    },
    InspectUnsaved,
}

// A route may require two distinct messages. Keep the second ID
// reserved even for a row without a split point.
fn request_id(index: usize) -> u64 {
    2 * index as u64 + 1
}

#[derive(Default)]
struct Compiler {
    setup: Vec<Operation>,
    scenes: [Vec<Operation>; 8],
}

impl Compiler {
    fn values<T>(
        &mut self,
        values: &States<T>,
        make: impl Fn(Option<char>, &T) -> Result<Operation>,
    ) -> Result<()> {
        match values {
            States::Shared(v) => self.setup.push(make(None, v)?),
            States::Scenes(all) => {
                ensure!(
                    all.keys().copied().eq(SCENES),
                    "incomplete QC scene assignment"
                );
                for (i, (&scene, v)) in all.iter().enumerate() {
                    self.scenes[i].push(make(Some(scene), v)?);
                }
            }
        }
        Ok(())
    }

    fn add(&mut self, at: Address, d: &Model) -> Result<()> {
        let model = d.id;
        self.setup.push(Operation::Insert {
            at,
            model,
            bypass_expression: d.bypass_expression.clone(),
            expression_bypass_info: d.expression_bypass_info.clone(),
            notify: d.notify,
            sidechain_sink: d.sidechain_sink,
            sidechain_source: d.sidechain_source,
        });
        for p in &d.parameters {
            let index = p.index;
            self.setup.push(Operation::Parameter {
                at,
                model,
                index,
                scene_assigned: matches!(p.values, States::Scenes(_)),
                expression: p.expression.clone().unwrap_or_else(plain_expression),
            });
            self.values(&p.values, |scene, v| {
                Ok(Operation::Value {
                    at,
                    model,
                    index,
                    scene,
                    value: parameter_in(model, index, v)?,
                })
            })?;
        }
        Ok(())
    }

    fn compile(d: &Definition) -> Result<Vec<Operation>> {
        use Operation::*;
        let mut c = Self::default();
        c.setup.push(Begin {
            name: d.name.clone(),
            volume: d.volume,
            pan: d.pan,
            tempo: d.tempo,
            scene_tempo: d.scene_tempo.clone(),
            firmware: d.firmware.clone(),
            layout_codes: d.layout_codes,
            recompile_codes: d.recompile_codes,
            migration_flag: d.migration_flag,
            side_chain_follow_exists: d.side_chain_follow_exists,
        });
        for (i, r) in d.rows.iter().enumerate() {
            c.setup.push(Route {
                row: i as u8,
                input_port: r.input_port,
                output_port: r.output_port,
                points: r.split_points.clone(),
                split_bypass: r.split_bypass.clone(),
                mix_bypass: r.mix_bypass.clone(),
            });
        }
        for (i, r) in d.rows.iter().enumerate() {
            let row = i as u8;
            c.add(Address::Input { row }, &r.input)?;
            c.add(Address::Output { row }, &r.output)?;
            for (at, m) in [
                (Address::Splitter { row }, &r.splitter),
                (Address::Combined { row }, &r.combined_splitter),
                (Address::Mixer { row }, &r.mixer),
            ] {
                if let Some(m) = m {
                    c.add(at, m)?;
                }
            }
            for (j, cell) in r.cells.iter().enumerate() {
                let Some(cell) = cell else {
                    continue;
                };
                let at = Address::Cell {
                    row,
                    column: j as u8,
                };
                c.add(at, &cell.model)?;
                let model = cell.model.id;
                c.setup.push(AssignBypass {
                    at,
                    model,
                    scene_assigned: matches!(cell.bypass, States::Scenes(_)),
                });
                c.values(&cell.bypass, |scene, &bypassed| {
                    Ok(Bypass {
                        at,
                        model,
                        scene,
                        bypassed,
                    })
                })?;
            }
        }
        c.add(Address::Tempo, &d.tempo_program)?;
        for mapping in &d.stomps.assignments {
            c.setup.push(Stomp {
                mapping: mapping.clone(),
            });
        }
        for (single, labels) in [(false, &d.stomps.labels), (true, &d.stomps.single_labels)] {
            for (&index, label) in labels {
                c.setup.push(StompLabel {
                    single,
                    index,
                    label: label.clone(),
                });
            }
        }
        for (&index, &enabled) in &d.stomps.momentary {
            c.setup.push(Momentary { index, enabled });
        }
        for (table, messages) in [
            (Table::OnLoad, &d.midi.on_load),
            (Table::General, &d.midi.general),
            (Table::GeneralV2, &d.midi.general_v2),
        ] {
            for (&index, &message) in messages {
                c.setup.push(Midi {
                    table,
                    index,
                    message,
                });
            }
        }
        for (&scene, s) in &d.scenes {
            c.setup.push(Label {
                scene,
                label: s.label.clone(),
            });
            c.setup.push(Color {
                scene,
                color: s.color,
            });
        }
        c.setup.push(DefaultScene {
            scene: d.default_scene,
        });
        for (scene, edits) in SCENES.into_iter().zip(c.scenes) {
            c.setup.push(SelectScene { scene });
            c.setup.push(ConfirmScene { scene });
            c.setup.extend(edits);
        }
        c.setup.extend([
            SelectScene { scene: 'A' },
            ConfirmScene { scene: 'A' },
            InspectUnsaved,
        ]);
        Ok(c.setup)
    }
}

pub(crate) struct Product {
    pub bytes: Vec<u8>,
    pub operations: Vec<u8>,
    pub review: Value,
}

fn summary(steps: &[Operation]) -> Result<Value> {
    let mut count = BTreeMap::<String, usize>::new();
    let mut cells = BTreeMap::new();
    let mut assigned = 0;
    let mut scene_controls = 0;
    let mut scene_bypass = 0;
    let mut protected = BTreeSet::new();
    let mut live_eligible = 0;
    let mut native = 0;
    let mut switches = 0;
    let mut routes = Vec::new();
    for step in steps {
        let data = serde_json::to_value(step)?;
        let op = data["op"].as_str().context("missing QC operation name")?;
        *count.entry(op.to_string()).or_default() += 1;
        match step {
            Operation::Insert {
                at: Address::Cell { row, column },
                model,
                ..
            } => {
                cells.insert(format!("R{}C{}", row + 1, column + 1), *model);
            }
            Operation::Route { .. } => routes.push(data),
            Operation::AssignBypass {
                scene_assigned: true,
                ..
            } => assigned += 1,
            Operation::Bypass { scene: Some(_), .. } => scene_bypass += 1,
            Operation::Value {
                at,
                model,
                index,
                scene,
                ..
            } => {
                scene_controls += usize::from(scene.is_some());
                let (name, unit) = super::control_info(*model, *index);
                if unit == "switch" {
                    switches += 1;
                }
                if unit == "native" {
                    native += 1;
                    protected.insert((*model, *index, name));
                }
                if matches!(at, Address::Cell { .. })
                    && crate::qc::edit::supported(*model, *index, scene.is_some())
                {
                    live_eligible += 1;
                }
            }
            _ => {}
        }
    }
    Ok(json!({
        "operations":count,"total":steps.len(),"grid":cells,"routes":routes,
        "scene_assigned_bypasses":assigned,"scene_bypass_values":scene_bypass,
        "scene_parameter_values":scene_controls,"switch_values":switches,
        "protected_native_values":native,"native_fields":protected,
        "native_scalar_request_roundtrips":live_eligible,
        "live_install_supported":false,"full_grid_update_used":false
    }))
}

struct Instructions {
    operations: Vec<u8>,
    inbound: Vec<Operation>,
    review: Value,
}

fn instructions(d: &Definition) -> Result<Instructions> {
    let steps = Compiler::compile(d)?;
    let operations = serde_json::to_vec_pretty(&steps)?;
    crate::check_size(&operations)?;
    let mut review = summary(&steps)?;
    // Apply the values recovered from the framed sparse requests to the
    // receiver. Unsupported fields stay separate in the operation stream.
    drop(steps);
    let mut inbound: Vec<Operation> = serde_json::from_slice(&operations)?;
    review["grid_requests"] = grid_requests::exercise(&mut inbound)?;
    review["parameter_requests"] = sparse::exercise(&mut inbound)?;
    ensure!(
        review["parameter_requests"]["matches_existing_edit_encoder"]
            == review["native_scalar_request_roundtrips"],
        "inconsistent sparse QC coverage"
    );
    Ok(Instructions {
        operations,
        inbound,
        review,
    })
}

#[derive(Serialize)]
pub(crate) struct Interruptions {
    total: usize,
    after_block_insertion: Option<usize>,
    after_parameter_value: Option<usize>,
}

/// Only an in-memory grid can supply the exact intermediate state.
pub(crate) fn interruptions(d: &Definition) -> Result<Interruptions> {
    let expected = d.encode()?;
    let steps = instructions(d)?.inbound;
    let exercise = |at: Option<usize>| -> Result<Option<usize>> {
        let Some(index) = at else { return Ok(None) };
        let (prefix, remaining) = steps.split_at(index + 1);
        let mut grid = Grid::default();
        grid.receive(0, prefix.iter().cloned())?;
        ensure!(
            grid.continue_from(prefix, remaining)? == expected,
            "interrupted QC construction changed the result"
        );
        Ok(Some(prefix.len()))
    };
    use Address::Cell;
    let insert = steps.iter().position(|op| {
        matches!(
            op,
            Operation::Insert {
                at: Cell { .. },
                ..
            }
        )
    });
    let value = steps.iter().position(|op| {
        matches!(
            op,
            Operation::Value {
                at: Cell { .. },
                ..
            }
        )
    });
    Ok(Interruptions {
        total: steps.len(),
        after_block_insertion: exercise(insert)?,
        after_parameter_value: exercise(value)?,
    })
}

pub(crate) fn assemble(d: &Definition) -> Result<Product> {
    let expected = d.encode()?;
    let Instructions {
        operations,
        inbound,
        mut review,
    } = instructions(d)?;
    let bytes = Grid::execute(inbound)?;
    ensure!(
        bytes == expected,
        "QC instruction output differs from source compiler"
    );
    let mut recovered = Definition::read(&bytes)?;
    let rounding = d.check_readback(&mut recovered)?;
    review["rounding"] = json!(rounding);
    review["signal_path"] = paths::audit(&recovered);
    review["unsaved_grid_verified"] = true.into();
    review["finish_scene"] = "A".into();
    review["default_scene"] = json!(d.default_scene);
    review["simulated"] = true.into();
    Ok(Product {
        bytes,
        operations,
        review,
    })
}
