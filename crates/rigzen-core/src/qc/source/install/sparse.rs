//! Checked sparse QC parameter encodings shared by rehearsal and the
//! unsaved builder. Native data outside a verified type and address
//! stays in the source projection and cannot be sent.
use super::{Address, Operation, ParamValue};
use crate::qc::{
    edit,
    models::{self, Role},
    wire,
};
use anyhow::{Context, Result, ensure};
use prost::{Message, Oneof};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Message)]
struct Update {
    #[prost(uint32, required, tag = "1")]
    action: u32,
    #[prost(uint64, required, tag = "2")]
    id: u64,
    #[prost(message, required, tag = "3")]
    target: Target,
}

#[derive(Message)]
struct Target {
    #[prost(message, required, tag = "11")]
    chain: Chain,
}

#[derive(Message)]
struct Chain {
    #[prost(oneof = "Location", tags = "5,8,9,13")]
    location: Option<Location>,
    #[prost(uint32, required, tag = "14")]
    row: u32,
}

#[derive(Oneof)]
enum Location {
    #[prost(message, tag = "5")]
    Cell(Block),
    #[prost(message, tag = "8")]
    Mixer(Block),
    #[prost(message, tag = "9")]
    Output(Block),
    #[prost(message, tag = "13")]
    Input(Block),
}

#[derive(Message)]
struct Block {
    #[prost(message, required, tag = "2")]
    parameter: Parameter,
    #[prost(uint32, required, tag = "5")]
    column: u32,
}

#[derive(Message)]
struct Parameter {
    #[prost(oneof = "Action", tags = "4,5")]
    action: Option<Action>,
    #[prost(uint32, required, tag = "6")]
    index: u32,
}

#[derive(Oneof)]
enum Action {
    #[prost(bool, tag = "4")]
    Assign(bool),
    #[prost(message, tag = "5")]
    Set(ParamValue),
}

impl Update {
    fn new(id: u64, at: Address, index: usize, op: Action) -> Result<Self> {
        let make = |column: u32| Block {
            column,
            parameter: Parameter {
                index: index as u32,
                action: Some(op),
            },
        };
        let (row, location) = match at {
            Address::Cell { row, column } if column < 8 => {
                (row, Location::Cell(make(column.into())))
            }
            Address::Mixer { row } => (row, Location::Mixer(make(0))),
            Address::Output { row } => (row, Location::Output(make(0))),
            Address::Input { row } => (row, Location::Input(make(0))),
            _ => anyhow::bail!("unsupported QC sparse address"),
        };
        ensure!(
            id > 0 && row < 4 && index < 128,
            "invalid QC request or parameter address"
        );
        Ok(Self {
            action: 1,
            id,
            target: Target {
                chain: Chain {
                    row: row.into(),
                    location: Some(location),
                },
            },
        })
    }

    fn unpack(bytes: &[u8], id: u64, at: Address, index: usize) -> Result<Action> {
        let value = Self::decode(bytes)?;
        ensure!(
            value.id == id && value.action == 1 && value.encode_to_vec() == bytes,
            "noncanonical or misdirected QC sparse operation"
        );
        let chain = value.target.chain;
        let row = u8::try_from(chain.row)?;
        let (actual, block) = match chain.location.context("missing QC model")? {
            Location::Cell(b) => (
                Address::Cell {
                    row,
                    column: u8::try_from(b.column)?,
                },
                b,
            ),
            Location::Input(b) => (Address::Input { row }, b),
            Location::Output(b) => (Address::Output { row }, b),
            Location::Mixer(b) => (Address::Mixer { row }, b),
        };
        ensure!(
            at == actual
                && (matches!(at, Address::Cell { .. }) || block.column == 0)
                && block.parameter.index as usize == index,
            "QC request address changed"
        );
        block
            .parameter
            .action
            .context("missing QC parameter action")
    }
}

// Exact native values need no dB conversion or pitch quantization.
// It stays protected by the source checksum. Only a shared float may cross
// this boundary, never a selector, mode change or arbitrary raw write.
pub(super) fn exact_shared(op: &Operation) -> bool {
    matches!(op,Operation::Value { at:Address::Cell{..}, model,index,scene:None,.. }
        if models::control(*model,*index).is_some_and(|c|c.replay_shared()))
}

pub(super) fn one(id: u64, op: &Operation) -> Result<Vec<u8>> {
    // Offline transport rehearsal includes selectors. Live construction
    // requires them to match the actual defaults until selection and asset
    // changes have independently verified semantics.
    if let Operation::Parameter { model, index, .. } | Operation::Value { model, index, .. } = op {
        ensure!(
            !matches!(
                super::super::control_info(*model, *index).1,
                "selector" | "mic_selector"
            ),
            "QC selector differs from the observed default"
        );
    }
    if let Operation::Parameter { model, index, .. } | Operation::Value { model, index, .. } = op {
        ensure!(
            models::control(*model, *index).is_some_and(|c| c.build) || exact_shared(op),
            "QC field requires an observed default"
        );
    }
    if let Operation::Value { value, .. } = op {
        value.normalized()?;
    }
    let (at, index, action) = match op {
        Operation::Parameter {
            at,
            model,
            index,
            scene_assigned: true,
            ..
        } if support(*at, *model, *index) => (*at, *index, Action::Assign(true)),
        Operation::Value {
            at,
            model,
            index,
            value,
            ..
        } if support(*at, *model, *index) || exact_shared(op) => {
            (*at, *index, Action::Set(value.clone()))
        }
        Operation::AssignBypass {
            at: at @ Address::Cell { .. },
            model,
            scene_assigned: true,
        } => (
            *at,
            models::bypass(*model).context("unverified QC scene bypass address")?,
            Action::Assign(true),
        ),
        _ => anyhow::bail!("unsupported QC setting or assignment"),
    };
    let original = Update::new(id, at, index, action)?.encode_to_vec();
    let data = wire::check_grid_report(&original)?;
    let verified = Update::unpack(&data, id, at, index)?;
    ensure!(
        Update::new(id, at, index, verified)?.encode_to_vec() == original,
        "QC setting changed"
    );
    Ok(data)
}

/// Only the tone compiler can bind a shared factory key to a checked
/// cabinet and its channel. The generic encoder rejects all selectors.
pub(super) fn factory_mic(id: u64, selection: &super::tone::FactoryMic) -> Result<Vec<u8>> {
    let Operation::Value {
        at: at @ Address::Cell { .. },
        model,
        index,
        scene: None,
        value,
    } = selection.operation()
    else {
        anyhow::bail!("invalid QC microphone address")
    };
    ensure!(
        models::factory_cabinet(*model)
            && matches!(*index, 1 | 9)
            && super::super::control_info(*model, *index).1 == "mic_selector",
        "unverified microphone channel"
    );
    let key = super::super::parameter_out(*model, *index, value.clone())?;
    ensure!(
        key.is_string() && key != selection.from,
        "unexpected microphone key"
    );
    microphone_body(id, *at, *index, value)
}

// Generated cabinets have no registered parameter codec. Only a typed pair
// from the two declared selectors may reach the shared string encoder.
pub(super) fn declared_mic(
    id: u64,
    menu: &crate::qc::catalog_mic::Menu,
    row: u8,
    column: u8,
    from: &str,
    to: &str,
) -> Result<Vec<u8>> {
    ensure!(
        menu.generated_pair()
            && matches!(row, 0 | 2 | 3)
            && column < 8
            && from != to
            && menu.choices.contains_key(from)
            && menu.choices.contains_key(to),
        "unsupported QC factory default exchange"
    );
    microphone_body(
        id,
        Address::Cell { row, column },
        menu.index,
        &ParamValue::from_text(to.into()),
    )
}

fn microphone_body(id: u64, at: Address, index: usize, value: &ParamValue) -> Result<Vec<u8>> {
    let raw = Update::new(id, at, index, Action::Set(value.clone()))?.encode_to_vec();
    let data = wire::check_grid_report(&raw)?;
    let Action::Set(actual) = Update::unpack(&data, id, at, index)? else {
        anyhow::bail!("microphone changed type")
    };
    ensure!(
        data == raw && actual.encode_to_vec() == value.encode_to_vec(),
        "QC microphone request changed"
    );
    Ok(data)
}

/// Catalog sessions have independently checked the address and observed
/// control layout. Require both encoders to agree before every shared edit.
pub(in crate::qc) fn catalog_scalar(
    id: u64,
    row: u8,
    column: u8,
    index: usize,
    normalized: f32,
) -> Result<Vec<u8>> {
    ensure!((0.0..=1.0).contains(&normalized), "invalid QC scalar");
    let at = Address::Cell { row, column };
    let update = Update::new(
        id,
        at,
        index,
        Action::Set(ParamValue::from_float(normalized)),
    )?;
    let data = wire::check_grid_report(&update.encode_to_vec())?;
    wire::match_scalar(&data, id, row, column, index, normalized)?;
    Ok(data)
}

/// Catalog scene assignments are only reachable through a scoped trial or
/// through that precise model and key's verified connected binding.
pub(in crate::qc) fn catalog_assign(id: u64, row: u8, column: u8, index: usize) -> Result<Vec<u8>> {
    let at = Address::Cell { row, column };
    let raw = Update::new(id, at, index, Action::Assign(true))?.encode_to_vec();
    let data = wire::check_grid_report(&raw)?;
    ensure!(
        data == raw && matches!(Update::unpack(&data, id, at, index)?, Action::Assign(true)),
        "QC assignment packet changed"
    );
    Ok(data)
}

/// Only a selector resolved from the local library can reach this encoder.
pub(in crate::qc) fn isolated_asset(
    id: u64,
    column: u8,
    field: &crate::qc::assets::Selector,
) -> Result<Vec<u8>> {
    asset(id, 2, column, field)
}

pub(super) fn asset(
    id: u64,
    row: u8,
    column: u8,
    field: &crate::qc::assets::Selector,
) -> Result<Vec<u8>> {
    ensure!(
        matches!(
            (field.model, field.index),
            (14000 | 14001, 5) | (29001..=29008, 2) | (29003 | 29004 | 29007 | 29008, 10)
        ),
        "invalid QC file key address"
    );
    let at = Address::Cell { row, column };
    let value = field.value();
    let raw = Update::new(id, at, field.index, Action::Set(value.clone()))?.encode_to_vec();
    let data = wire::check_grid_report(&raw)?;
    let Action::Set(actual) = Update::unpack(&data, id, at, field.index)? else {
        anyhow::bail!("QC asset request changed type")
    };
    ensure!(
        data == raw && actual.encode_to_vec() == value.encode_to_vec(),
        "QC asset request changed"
    );
    Ok(data)
}

pub(super) fn support(at: Address, model: u32, index: usize) -> bool {
    let role = match at {
        Address::Cell { .. } => Role::Cell,
        Address::Input { .. } => Role::Input,
        Address::Output { .. } => Role::Output,
        Address::Mixer { .. } => Role::Mixer,
        _ => return false,
    };
    models::model(model).is_some_and(|m| m.role == role)
        && super::super::control_info(model, index).1 != "native"
}

// Round-trip only the supported part of an operation. Expressions and the
// model identity are separate checks, never inferred from the value payload.
pub(super) fn exercise(steps: &mut [Operation]) -> Result<Value> {
    receive(steps, wire::check_grid_report)
}

fn receive(
    steps: &mut [Operation],
    mut exchange: impl FnMut(&[u8]) -> Result<Vec<u8>>,
) -> Result<Value> {
    let mut counts = BTreeMap::new();
    let mut pedal_controls = BTreeMap::<(Address, u32), usize>::new();
    let mut bypass_assignments = 0usize;
    let mut checked = 0;
    let mut unchanged_scope = 0;
    let mut skipped = BTreeMap::new();
    let mut largest = 0;
    for (n, op) in steps.iter_mut().enumerate() {
        let id = super::request_id(n);
        // The bypass address is verified separately per model. Account
        // for the entire observed table, including its protected trailer.
        match op {
            Operation::Parameter {
                at: at @ Address::Cell { .. },
                model,
                index,
                ..
            } if models::bypass(*model).is_some() => {
                let count = pedal_controls.entry((*at, *model)).or_default();
                ensure!(*count == *index, "unexpected QC parameter order");
                *count += 1;
            }
            Operation::AssignBypass {
                at: at @ Address::Cell { .. },
                model,
                scene_assigned,
            } if *scene_assigned && models::bypass(*model).is_some() => {
                let index = pedal_controls
                    .remove(&(*at, *model))
                    .context("missing QC controls")?;
                ensure!(
                    models::bypass(*model) == Some(index),
                    "unexpected QC bypass address"
                );
                let request = Update::new(id, *at, index, Action::Assign(true))?.encode_to_vec();
                let payload = exchange(&request)?;
                largest = largest.max(payload.len());
                let Action::Assign(received) = Update::unpack(&payload, id, *at, index)? else {
                    anyhow::bail!("bypass assignment changed type");
                };
                ensure!(received, "bypass assignment changed");
                *scene_assigned = received;
                bypass_assignments += 1;
                continue;
            }
            _ => {}
        }
        let (at, model, index) = match op {
            Operation::Parameter {
                at, model, index, ..
            }
            | Operation::Value {
                at, model, index, ..
            } => (*at, *model, *index),
            _ => continue,
        };
        if !support(at, model, index) {
            let why = match at {
                Address::Tempo => "tempo",
                Address::Splitter { .. } | Address::Combined { .. } => "splitter",
                _ => "protected_native",
            };
            *skipped.entry(why).or_insert(0usize) += 1;
            continue;
        }
        let (action, kind) = match op {
            Operation::Parameter { scene_assigned, .. } => {
                (Action::Assign(*scene_assigned), "assignment_flag")
            }
            Operation::Value { value, .. } => {
                let kind = match super::super::control_info(model, index).1 {
                    "switch" => "switch",
                    "selector" => "selector",
                    "mic_selector" => "microphone",
                    _ => "continuous",
                };
                (Action::Set(value.clone()), kind)
            }
            _ => unreachable!(),
        };
        let bytes = Update::new(id, at, index, action)?.encode_to_vec();
        let payload = exchange(&bytes)?;
        largest = largest.max(payload.len());
        let decoded = Update::unpack(&payload, id, at, index)?;
        match (op, decoded) {
            (Operation::Parameter { scene_assigned, .. }, Action::Assign(value)) => {
                ensure!(*scene_assigned == value, "QC assignment changed");
                *scene_assigned = value;
            }
            (Operation::Value { value, scene, .. }, Action::Set(decoded)) => {
                ensure!(
                    value.encode_to_vec() == decoded.encode_to_vec(),
                    "typed QC value changed"
                );
                if let Address::Cell { row, column } = at
                    && edit::supported(model, index, scene.is_some())
                {
                    wire::match_scalar(&bytes, id, row, column, index, value.normalized()?)?;
                    unchanged_scope += 1;
                }
                *value = decoded;
            }
            _ => anyhow::bail!("QC parameter operation changed type"),
        }
        checked += 1;
        *counts.entry(kind).or_insert(0usize) += 1;
    }
    Ok(
        json!({"offline_only":true,"transmitted":false,"live_scope_extended":false,
        "hid_roundtrips":checked,"by_type":counts,"model_parameter_operations_skipped":skipped,
        "matches_existing_edit_encoder":unchanged_scope,"largest_body_bytes":largest,
        "received_by_simulated_grid":true,"additional_bypass_assignment_hid_roundtrips":bypass_assignments,
        "bypass_values_transported":false,"includes_expression_metadata":false,
        "scope":"parameter_requests_only"}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rehearsed_selectors_and_invalid_scalars_cannot_be_sent_to_the_working_grid() {
        let request = |model, index, value| {
            one(
                1,
                &Operation::Value {
                    at: Address::Cell { row: 0, column: 0 },
                    model,
                    index,
                    scene: None,
                    value: ParamValue::from_float(value),
                },
            )
        };
        assert!(request(46, 3, 0.).is_err());
        assert!(request(12079, 1, 0.).is_err());
        assert!(request(46, 0, 1.1).is_err());
        assert!(request(46, 0, f32::NAN).is_err());
        assert!(request(46, 0, 0.).is_ok());
    }

    #[test]
    fn protected_shared_values_round_trip_without_display_or_assignment_edits() -> Result<()> {
        let at = Address::Cell { row: 1, column: 6 };
        let op = |model, index, scene, n| Operation::Value {
            at,
            model,
            index,
            scene,
            value: ParamValue::from_float(n),
        };
        for (model, indexes) in [
            (12025, [2, 10]),
            (12033, [2, 10]),
            (12036, [2, 10]),
            (12079, [2, 10]),
            (12081, [2, 10]),
            (32078, [2, 10]),
            (18001, [1, 2]),
        ] {
            for index in indexes {
                for n in [0.0, 0.1875, 0.5, 0.638_726_3, 1.] {
                    let data = one(9, &op(model, index, None, n))?;
                    let Action::Set(value) = Update::unpack(&data, 9, at, index)? else {
                        panic!("expected normalized value")
                    };
                    assert_eq!(value.normalized()?.to_bits(), n.to_bits());
                    assert!(Update::unpack(&data, 9, at, index + 1).is_err());
                }
                for value in [f32::NAN, -0.1, 1.01] {
                    assert!(one(9, &op(model, index, None, value)).is_err());
                }
                assert!(one(9, &op(model, index, Some('B'), 0.5)).is_err());
                assert!(!support(at, model, index));
                assert!(
                    one(
                        9,
                        &Operation::Parameter {
                            at,
                            model,
                            index,
                            scene_assigned: true,
                            expression: super::super::super::plain_expression()
                        }
                    )
                    .is_err()
                );
            }
        }
        for (model, index) in [
            (32078, 19),
            (12079, 1),
            (12025, 9),
            (18001, 3),
            (24003, 5),
            (24003, 7),
            (6012, 23),
        ] {
            assert!(one(9, &op(model, index, None, 0.5)).is_err());
        }
        Ok(())
    }

    #[test]
    fn zero_coordinates_and_explicit_false_must_survive_and_cannot_redirect() -> Result<()> {
        let at = Address::Cell { row: 0, column: 0 };
        let bytes = Update::new(1, at, 0, Action::Assign(false))?.encode_to_vec();
        assert!(matches!(
            Update::unpack(&bytes, 1, at, 0)?,
            Action::Assign(false)
        ));
        assert!(Update::unpack(&bytes, 2, at, 0).is_err());
        assert!(Update::unpack(&bytes, 1, at, 1).is_err());
        assert!(Update::unpack(&bytes, 1, Address::Input { row: 0 }, 0).is_err());
        assert!(Update::unpack(&[bytes, vec![8, 1]].concat(), 1, at, 0).is_err());
        let value = ParamValue::from_float(0.);
        let body = Update::new(1, at, 0, Action::Set(value))?.encode_to_vec();
        wire::match_scalar(&body, 1, 0, 0, 0, 0.)?;
        assert!(wire::match_scalar(&body, 1, 0, 1, 0, 0.).is_err());
        assert!(wire::check_grid_report(&[1; 119]).is_err());
        Ok(())
    }

    #[test]
    fn a_lost_or_redirected_sparse_operation_stops_at_the_first_disagreement() -> Result<()> {
        let a = Address::Cell { row: 0, column: 0 };
        let item = || Operation::Value {
            at: a,
            model: 46,
            index: 1,
            scene: None,
            value: ParamValue::from_float(0.25),
        };
        for case in ["drop", "redirect", "repeat", "replace", "wrong_type"] {
            let mut steps = [item(), item(), item()];
            let mut calls = 0;
            let result = receive(&mut steps, |body| {
                calls += 1;
                if calls != 2 {
                    return wire::check_grid_report(body);
                }
                let action = match case {
                    "drop" => anyhow::bail!("lost response"),
                    "wrong_type" => Action::Assign(true),
                    "replace" => Action::Set(ParamValue::from_float(0.5)),
                    _ => Action::Set(ParamValue::from_float(0.25)),
                };
                Ok(Update::new(
                    if case == "repeat" {
                        1
                    } else {
                        super::super::request_id(1)
                    },
                    a,
                    if case == "redirect" { 0 } else { 1 },
                    action,
                )?
                .encode_to_vec())
            });
            assert!(result.is_err(), "{case}");
            assert_eq!(calls, 2);
        }
        Ok(())
    }

    #[test]
    fn bypass_assignments_require_the_whole_native_table_per_model() -> Result<()> {
        let at = Address::Cell { row: 1, column: 0 };
        for entry in models::registry()["models"].as_array().unwrap() {
            let model = entry["model"]["id"].as_u64().unwrap() as u32;
            let Some(width) = models::bypass(model) else {
                continue;
            };
            let packet = |n: usize| {
                let mut steps = (0..n)
                    .map(|index| Operation::Parameter {
                        at,
                        model,
                        index,
                        scene_assigned: false,
                        expression: super::super::super::plain_expression(),
                    })
                    .collect::<Vec<_>>();
                steps.push(Operation::AssignBypass {
                    at,
                    model,
                    scene_assigned: true,
                });
                steps
            };
            let mut last = vec![];
            let report = receive(&mut packet(width), |bytes| {
                last = bytes.to_vec();
                wire::check_grid_report(bytes)
            })?;
            assert_eq!(report["additional_bypass_assignment_hid_roundtrips"], 1);
            assert!(matches!(
                Update::unpack(&last, super::super::request_id(width), at, width)?,
                Action::Assign(true)
            ));
            assert!(Update::unpack(&last, super::super::request_id(width), at, width - 1).is_err());
            for n in [0, width - 1, width + 1] {
                assert!(exercise(&mut packet(n)).is_err());
            }
        }
        Ok(())
    }

    #[test]
    fn independent_lane_tags_and_selector_type_survive_the_host_report() -> Result<()> {
        for (at, tag) in [
            (Address::Output { row: 2 }, 9),
            (Address::Input { row: 2 }, 13),
            (Address::Mixer { row: 2 }, 8),
        ] {
            let typed: ParamValue = serde_json::from_value(json!({"string_value":"Example"}))?;
            let bytes = Update::new(9, at, 1, Action::Set(typed))?.encode_to_vec();
            let body = wire::check_grid_report(&bytes)?;
            let root = edit::fields(&body, 0..body.len())?;
            let preset = edit::fields(&body, root[2].body.clone())?;
            let chain = edit::fields(&body, preset[0].body.clone())?;
            assert_eq!((preset[0].tag, chain[0].tag, chain[1].tag), (11, tag, 14));
            let Action::Set(typed) = Update::unpack(&body, 9, at, 1)? else {
                panic!("wrong QC value type")
            };
            assert_eq!(typed.into_raw()?, json!({"string_value":"Example"}));
        }
        Ok(())
    }
}
