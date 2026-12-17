//! Match only the changes the settings planner would actually send.
//! This is historical coverage of a kind of operation on a model. It
//! cannot establish delivery, asset presence, or a particular value.
use super::*;
use crate::qc::models;
use action::Action;

fn history(id: u32) -> Option<&'static models::Readback> {
    models::model(id)?.readback.as_ref()
}

struct Requirement {
    at: Address,
    model: u32,
    operation: &'static str,
    index: Option<usize>,
    observed: bool,
}

impl Requirement {
    fn gap(&self, step: usize) -> Value {
        json!({"step":step,"address":capabilities::owner(self.at),"model":self.model,
            "operation":self.operation,"index":self.index,
            "key":self.index.map(|i|crate::qc::source::author::setting_key(self.model,i))})
    }
}

// Shared values, scene values and enabling scene control are independent
// observations. Bypass history is recorded by scope, not by scene letter.
fn needed(d: &Definition, op: &Operation) -> Result<Requirement> {
    let (at, model, operation, index, observed) = match op {
        Operation::Parameter {
            at,
            model,
            index,
            scene_assigned: true,
            ..
        } => (
            *at,
            *model,
            "assign",
            Some(*index),
            history(*model).is_some_and(|h| h.assign.contains(index)),
        ),
        Operation::Value {
            at,
            model,
            index,
            scene: Some(_),
            ..
        } => (
            *at,
            *model,
            "scene",
            Some(*index),
            history(*model).is_some_and(|h| h.scene.contains(index)),
        ),
        Operation::Value {
            at,
            model,
            index,
            scene: None,
            ..
        } => (
            *at,
            *model,
            "shared",
            Some(*index),
            history(*model).is_some_and(|h| h.shared.contains(index)),
        ),
        Operation::AssignBypass {
            at,
            model,
            scene_assigned: true,
        } => (
            *at,
            *model,
            "assign_bypass",
            None,
            history(*model).is_some_and(|h| h.scene_bypass),
        ),
        Operation::Bypass {
            at,
            model,
            scene: Some(_),
            ..
        } => (
            *at,
            *model,
            "scene_bypass",
            None,
            history(*model).is_some_and(|h| h.scene_bypass),
        ),
        Operation::Bypass {
            at,
            model,
            scene: None,
            ..
        } => (
            *at,
            *model,
            "shared_bypass",
            None,
            history(*model).is_some_and(|h| h.shared_bypass),
        ),
        Operation::Stomp { mapping } if stomp::primary(mapping) => {
            let (row, column) = (mapping.row as u8, mapping.column as u8);
            let model = d.rows[usize::from(row)].cells[usize::from(column)]
                .as_ref()
                .context("missing QC footswitch target")?
                .model
                .id;
            (
                Address::Cell { row, column },
                model,
                "primary_latch",
                None,
                history(model).is_some_and(|h| h.primary_latch),
            )
        }
        _ => anyhow::bail!("unclassified QC model setting"),
    };
    Ok(Requirement {
        at,
        model,
        operation,
        index,
        observed,
    })
}

pub(super) fn coverage(stage: &Definition, steps: &[Action]) -> Result<Value> {
    let mut insertions = 0;
    let mut missing_insertions = Vec::new();
    stage.visit_layout(|address, m, role| {
        if role.is_none() {
            insertions += 1;
            if !history(m.id).is_some_and(|r| r.insert) {
                missing_insertions.push(json!({"address":address,"model":m.id}));
            }
        }
    });
    let mut gaps = Vec::new();
    let mut tracked = 0;
    let mut other = BTreeMap::<_, usize>::new();
    for (i, step) in steps.iter().enumerate() {
        let Action::Setting { change } = step else {
            anyhow::bail!("unexpected action in QC settings")
        };
        let key = match change {
            Operation::SelectScene { .. } => "select_scene",
            Operation::Label { .. } => "label",
            Operation::Color { .. } => "color",
            _ => {
                let requirement = needed(stage, change)?;
                tracked += 1;
                if !requirement.observed {
                    gaps.push(requirement.gap(i + 1));
                }
                continue;
            }
        };
        *other.entry(key).or_default() += 1;
    }
    Ok(
        json!({"firmware":models::BOOK.firmware,"registry_version":models::BOOK.version,
        "scope":"historical_model_operations_only","grid_insertions":insertions,
        "missing_insertions":missing_insertions,"model_setting_requests":tracked,
        "with_prior_readback":tracked-gaps.len(),"missing_setting_readbacks":gaps,
        "non_model_requests":other,"device_write_allowed":false,"physical_verification":false}),
    )
}

// Only compare placement metadata when every occupied cell and lane
// model agrees. Preserve all mismatches even when routing blocks planning.
pub(super) fn differences(
    target: &Definition,
    layout: &Definition,
    shape: Vec<Value>,
) -> Option<Value> {
    if shape
        .iter()
        .any(|v| !matches!(v["role"].as_str(), Some("ports" | "split_points")))
    {
        return None;
    }
    let mut fields = BTreeMap::new();
    let mut field = |k, source: Value, example: Value| {
        if source != example {
            fields.insert(k, json!({"source":source,"example":example}));
        }
    };
    field("firmware", json!(target.firmware), json!(layout.firmware));
    field(
        "layout_codes",
        json!(target.layout_codes),
        json!(layout.layout_codes),
    );
    field(
        "recompile_codes",
        json!(target.recompile_codes),
        json!(layout.recompile_codes),
    );
    field(
        "migration_flag",
        json!(target.migration_flag),
        json!(layout.migration_flag),
    );
    field(
        "side_chain_follow_exists",
        json!(target.side_chain_follow_exists),
        json!(layout.side_chain_follow_exists),
    );
    let mut flags = BTreeMap::new();
    for (r, (source, example)) in target.rows.iter().zip(&layout.rows).enumerate() {
        for (c, (a, b)) in source.cells.iter().zip(&example.cells).enumerate() {
            let (Some(a), Some(b)) = (a, b) else { continue };
            let (a, b) = (&a.model, &b.model);
            let row = BTreeMap::from([
                ("notify", (a.notify, b.notify)),
                ("sidechain_source", (a.sidechain_source, b.sidechain_source)),
                ("sidechain_sink", (a.sidechain_sink, b.sidechain_sink)),
            ])
            .into_iter()
            .filter(|(_, (a, b))| a != b)
            .map(|(k, (a, b))| (k, json!({"source":a,"example":b})))
            .collect::<BTreeMap<_, _>>();
            if !row.is_empty() {
                flags.insert(
                    format!("R{}C{}", r + 1, c + 1),
                    json!({"model":a.id,"fields":row}),
                );
            }
        }
    }
    if shape.is_empty() && fields.is_empty() && flags.is_empty() {
        return None;
    }
    Some(json!({"routing":shape,"metadata":fields,"model_flags":flags}))
}
