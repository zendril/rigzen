//! Performance metadata supplements the report projection used by archived
//! captures. Preserve explicit false and zero separately from missing fields.
use super::{
    SCENES,
    preset::{Block, Param, Preset},
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(serde::Serialize)]
pub(super) struct Performance {
    pub global: Value,
    pub colors: Value,
    pub stomps: Value,
    pub blocks: BTreeMap<String, Value>,
    pub parameters: BTreeMap<String, Value>,
    pub gaps: Vec<&'static str>,
}

fn check_float(value: Option<f32>) -> Result<()> {
    ensure!(
        value.is_none_or(f32::is_finite),
        "non-finite QC performance setting"
    );
    Ok(())
}

impl Performance {
    pub fn from_preset(p: &Preset) -> Result<Self> {
        check_float(p.volume)?;
        check_float(p.pan)?;
        let mut gaps = Vec::new();
        let colors = if p.scene_colors.len() == 8 {
            json!(
                SCENES
                    .into_iter()
                    .zip(&p.scene_colors)
                    .collect::<BTreeMap<_, _>>()
            )
        } else {
            gaps.push("scene_colors");
            Value::Null
        };
        let mut seen = BTreeSet::new();
        let mut issues = Vec::new();
        let mut assignments = Vec::new();
        for (i, a) in p.stomp_mode_assignments.iter().enumerate() {
            // Coordinates and switches are zero based. An omitted coordinate
            // denotes zero. Never replace missing momentary data with false.
            let target = p
                .chains
                .get(a.row as usize)
                .and_then(|r| r.models.get(a.column as usize))
                .filter(|m| m.hash != 0);
            let role = match a.kind {
                Some(0) => Some("primary"),
                Some(1) => Some("secondary"),
                _ => None,
            };
            let status = if a.stomp_index >= 8
                || role.is_none()
                || target.is_none()
                || !seen.insert((a.stomp_index, a.row, a.column, a.kind))
            {
                issues.push(json!({"assignment":i,"reason":"invalid_or_duplicate_stomp"}));
                "unresolved"
            } else {
                "observed"
            };
            assignments.push(json!({"row":a.row,"column":a.column,
                "address":target.map(|_|format!("R{}C{}",a.row+1,a.column+1)),
                "model":target.map(|m|m.hash),"stomp_index":a.stomp_index,
                "type":a.kind,"role":role,"momentary":p.stomp_is_momentary.get(&a.stomp_index),
                "status":status,"editable":false}));
        }
        if !p.legacy_stomp_mode_stomp_data.is_empty() {
            issues.push(json!({"reason":"legacy_stomp_data"}));
        }
        for key in p
            .stomp_labels
            .keys()
            .chain(p.single_stomp_labels.keys())
            .chain(p.stomp_is_momentary.keys())
            .collect::<BTreeSet<_>>()
        {
            if *key >= 8
                || !p
                    .stomp_mode_assignments
                    .iter()
                    .any(|a| a.stomp_index == *key)
            {
                issues.push(json!({"stomp_index":key,"reason":"unmatched_stomp_metadata"}));
            }
        }
        if !issues.is_empty() {
            gaps.push("stomp_assignments");
        }
        let stomps = json!({
            "assignments":assignments,"issues":issues,"editable":false,
            "labels":p.stomp_labels,"single_labels":p.single_stomp_labels,
            "is_momentary":p.stomp_is_momentary,"legacy":p.legacy_stomp_mode_stomp_data
        });
        let global = json!({"volume":p.volume,"pan":p.pan,"tempo":p.tempo,
            "scene_tempo":p.scene_tempo,"side_chain_follow_exists":p.side_chain_follow_exists,
            "tempo_programs":p.tempo_program_data.iter().map(|b|json!({"model":b.hash,"parameters":b.params.len()})).collect::<Vec<_>>()});
        if !p.tempo_program_data.is_empty() {
            gaps.push("tempo_program_settings");
        }
        Ok(Self {
            global,
            colors,
            stomps,
            gaps,
            blocks: BTreeMap::new(),
            parameters: BTreeMap::new(),
        })
    }

    pub fn block(&mut self, addr: &str, block: &Block) -> Result<()> {
        for e in &block.bypass_expression {
            check_float(e.expression_min)?;
            check_float(e.expression_max)?;
        }
        self.blocks.insert(
            addr.to_string(),
            json!({
                "bypass_expression":block.bypass_expression,
                "expression_bypass_info":block.expression_bypass_info,
                "sidechain_sink":block.sidechain_sink_flag,
                "sidechain_source":block.sidechain_source_flag
            }),
        );
        Ok(())
    }

    pub fn parameter(&mut self, addr: &str, p: &Param) -> Result<()> {
        check_float(p.expression_min)?;
        check_float(p.expression_max)?;
        let dynamic = !p.dynamic_steps.is_empty()
            || !p.dynamic_icons.is_empty()
            || !p.dynamic_metadata.is_empty();
        if dynamic && !self.gaps.contains(&"dynamic_parameter_metadata") {
            self.gaps.push("dynamic_parameter_metadata");
        }
        if dynamic
            || p.expression.is_some()
            || p.expression_min.is_some()
            || p.expression_max.is_some()
            || p.is_led.is_some()
        {
            self.parameters.insert(
                addr.to_string(),
                json!({"expression":p.expression,
                "expression_min":p.expression_min,"expression_max":p.expression_max,
                "is_led":p.is_led,"dynamic":dynamic}),
            );
        }
        Ok(())
    }
}
