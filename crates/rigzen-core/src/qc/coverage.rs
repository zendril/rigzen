//! The scope of a recipe is independent of how many changes it proposes.
use super::Snapshot;
use crate::recipe::Section;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Default, Serialize)]
struct Totals<'a> {
    blocks: usize,
    available_rows: usize,
    selected_rows: usize,
    without_schema_1: Vec<&'a str>,
    not_selected: Vec<&'a str>,
}

#[derive(Default, Serialize)]
struct Block {
    model: u32,
    available_rows: usize,
    selected_rows: usize,
    parameters: usize,
    recipe_parameters: usize,
    unresolved_parameters: usize,
}

impl Snapshot {
    /// A row counts one scene of a scene parameter, or one static parameter.
    /// An omitted selection means a full draft, not an empty recipe.
    pub(crate) fn coverage(&self, selection: Option<&Section>) -> Value {
        let mut blocks: BTreeMap<_, _> = self
            .models
            .iter()
            .map(|(address, &model)| {
                (
                    address.as_str(),
                    Block {
                        model,
                        ..Default::default()
                    },
                )
            })
            .collect();
        for (addr, values, scene) in self.controls() {
            let Some((owner, _)) = addr.rsplit_once(".param[") else {
                continue;
            };
            let Some(block) = blocks.get_mut(owner) else {
                continue;
            };
            let info = self.describe(addr, values, scene);
            block.parameters += 1;
            if info.recipe_covered {
                block.available_rows += if scene { 8 } else { 1 };
                block.recipe_parameters += 1;
            }
            block.unresolved_parameters += usize::from(info.kind == "unresolved");
        }
        if let Some(section) = selection {
            for row in &section.controls {
                if let Some((owner, _)) = row.address.rsplit_once(".param[")
                    && let Some(block) = blocks.get_mut(owner)
                {
                    block.selected_rows += 1;
                }
            }
        }
        let mut grid = Totals::default();
        let mut lanes = Totals::default();
        for (&addr, block) in &mut blocks {
            if selection.is_none() {
                block.selected_rows = block.available_rows;
            }
            let totals = if addr.contains('.') {
                &mut lanes
            } else {
                &mut grid
            };
            totals.blocks += 1;
            totals.available_rows += block.available_rows;
            totals.selected_rows += block.selected_rows;
            if block.available_rows == 0 {
                totals.without_schema_1.push(addr);
            }
            if block.selected_rows == 0 {
                totals.not_selected.push(addr);
            }
        }
        json!({"complete_preset":false,"scope":if selection.is_some(){"plan"}else{"full_draft"},
            "grid":grid,"lanes":lanes,"blocks":blocks})
    }
}
