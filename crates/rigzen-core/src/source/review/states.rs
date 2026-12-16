//! Standalone source proposals for existing QC scene switch assignments.
//! No numeric recipe, staging, live edit or assignment changes use this path.
use super::{Session, Source, selected};
use crate::digest;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) const FORMAT: &str = "rigzen.scene-states";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Proposal {
    format: String,
    version: u8,
    definition_sha256: String,
    controls: Vec<State>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct State {
    address: String,
    model: u32,
    control: String,
    scene: char,
    base: bool,
    value: bool,
}

impl Session {
    /// A focused draft may omit rows. Every requested row must still match
    /// this exact validated definition, including any paired programs.
    pub fn scene_states(&self, block: Option<&str>, scene: Option<char>) -> Result<Vec<u8>> {
        let scene = scene.map(|c| c.to_ascii_uppercase());
        let mut controls = vec![];
        let mut qc = self
            .source
            .qc
            .clone()
            .context("scene states require a QC source")?;
        qc.visit_scene_states(|address, model, name, letter, state| {
            if block.is_none_or(|b| address.split('.').next() == Some(b))
                && scene.is_none_or(|s| s == letter)
            {
                controls.push(State {
                    address: address.into(),
                    model,
                    control: name.into(),
                    scene: letter,
                    base: *state,
                    value: *state,
                });
            }
            Ok(())
        })?;
        ensure!(
            !controls.is_empty(),
            "no supported QC scene switches or bypass for this selection"
        );
        let draft = Proposal {
            format: FORMAT.into(),
            version: 1,
            definition_sha256: self.report["definition_sha256"]
                .as_str()
                .context("missing definition digest")?
                .into(),
            controls,
        };
        Ok(serde_json::to_vec_pretty(&draft)?)
    }

    pub(super) fn review_states(&self, value: Value) -> Result<(Value, Option<Vec<u8>>)> {
        let input: Proposal = serde_json::from_value(value.clone())?;
        ensure!(
            value == serde_json::to_value(&input)?,
            "invalid scene state fields"
        );
        ensure!(
            input.format == FORMAT && input.version == 1 && !input.controls.is_empty(),
            "invalid scene state proposal"
        );
        ensure!(
            self.report["definition_sha256"] == input.definition_sha256,
            "source changed since the scene draft"
        );
        let mut requests = BTreeMap::new();
        for row in &input.controls {
            ensure!(
                requests
                    .insert((row.address.clone(), row.scene), row)
                    .is_none(),
                "duplicate scene state"
            );
        }
        let mut next = Source::parse(&serde_json::to_vec(&self.source)?)?;
        let mut differences = vec![];
        let grid = next
            .qc
            .as_mut()
            .context("scene states require a QC source")?;
        grid.visit_scene_states(|key, model, name, scene, observed| {
            let Some(row) = requests.remove(&(key.to_owned(), scene)) else {
                return Ok(());
            };
            ensure!(
                row.model == model && row.control == name && row.base == *observed,
                "scene state metadata or base mismatch at {key} scene {scene}"
            );
            if row.value != *observed {
                differences.push(
                    json!({"device":"qc","status":"change","control":name,"model":model,
                    "scene":scene,"address":key,"observed":*observed,"value":row.value}),
                );
                *observed = row.value;
            }
            Ok(())
        })?;
        ensure!(
            requests.is_empty(),
            "unsupported or unassigned QC scene state"
        );
        let count = differences.len();
        let mut plan = json!({"format":"rigzen.source-plan","version":1,"intent":FORMAT,
            "offline_only":true,"hardware_ready":false,"source":self.info(),
            "changes":count,"unchanged":input.controls.len()-count,"conflicts":0,
            "differences":differences,"can_apply":count>0});
        let output = if count == 0 {
            None
        } else {
            // The original protected checksum was verified on session open.
            // Only the typed boolean traversal above can refresh it here.
            next.protected_sha256 = next.protected()?;
            let bytes = serde_json::to_vec_pretty(&next)?;
            let built = Source::parse(&bytes)?.build()?;
            let fresh = selected(&built, self.manual)?.qc_patch(None)?;
            for row in &input.controls {
                let item = &fresh["qc"]["controls"][&row.address];
                ensure!(
                    item["scene_mode"] == true
                        && item["model"] == row.model
                        && item["name"] == row.control
                        && item["values"][row.scene.to_string()] == row.value,
                    "scene state failed readback at {} scene {}",
                    row.address,
                    row.scene
                );
            }
            plan["result_definition_sha256"] = built.report["definition_sha256"].clone();
            Some(bytes)
        };
        plan["plan_id"] = json!(digest(&serde_json::to_vec(&(
            "rigzen.scene-states.v1",
            input,
            &plan
        ))?));
        Ok((plan, output))
    }
}
