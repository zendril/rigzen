//! Reviewed changes to standalone definitions. A source plan binds
//! both programs and the pairing even when only one knob is in the recipe.
use super::{Built, Source};
use crate::{
    Rig, digest,
    recipe::{Recipe, Status},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeMap;

mod performance;
mod states;

/// An immutable, validated view for local commands or read-only MCP.
pub struct Session {
    source: Box<Source>,
    manual: bool,
    rig: Rig,
    report: Value,
}

fn selected(built: &Built, manual: bool) -> Result<Rig> {
    let program = if manual {
        "manual-h90-offline.pgm90"
    } else {
        "h90-offline.pgm90"
    };
    let h90 = built.files.get(program).map(Vec::as_slice);
    ensure!(
        !manual || h90.is_some(),
        "no manual H90 pairing in this source"
    );
    Rig::inspect(built.files.get("qc-offline.pb").map(Vec::as_slice), h90)
}

impl Source {
    pub fn session(self, manual: bool) -> Result<Session> {
        let built = self.build()?;
        Ok(Session {
            rig: selected(&built, manual)?,
            source: Box::new(self),
            manual,
            report: built.report,
        })
    }
}

impl Session {
    pub fn rig(&self) -> &Rig {
        &self.rig
    }

    pub fn info(&self) -> Value {
        json!({"format":"rigzen.source","version":1,"offline_only":true,"hardware_ready":false,
            "definition_sha256":self.report["definition_sha256"],
            "selected_h90":if self.manual {Some("manual_h90")} else if self.source.h90.is_some() {Some("h90")} else {None},
            "pairings":self.report["pairings"],"dependencies":self.report["dependencies"],
            "blockers":self.report["blockers"]})
    }

    pub fn qc_patch(&self, scene: Option<char>) -> Result<Value> {
        let mut patch = self.rig.qc_patch(scene)?;
        patch["coverage"]["scene_state_proposals"] =
            self.report["qc"]["coverage"]["scene_state_proposals"].clone();
        patch["source"] = self.info();
        Ok(patch)
    }

    pub fn plan(&self, recipe: &Recipe) -> Result<Value> {
        self.review(recipe).map(|(review, _)| review)
    }

    pub fn apply(&self, recipe: &Recipe, expected: &str) -> Result<Vec<u8>> {
        Self::approved(self.review(recipe)?, expected)
    }

    pub fn plan_document(&self, bytes: &[u8]) -> Result<Value> {
        self.review_document(bytes).map(|(plan, _)| plan)
    }

    pub fn apply_document(&self, bytes: &[u8], expected: &str) -> Result<Vec<u8>> {
        Self::approved(self.review_document(bytes)?, expected)
    }

    fn review_document(&self, bytes: &[u8]) -> Result<(Value, Option<Vec<u8>>)> {
        crate::check_size(bytes)?;
        if bytes.iter().find(|c| !c.is_ascii_whitespace()) == Some(&b'{')
            && let Ok(value) = serde_json::from_slice::<Value>(bytes)
            && value.get("format").is_some()
        {
            let super::strict::Unique(input) = serde_json::from_slice(bytes)?;
            return match value["format"].as_str() {
                Some(states::FORMAT) => self.review_states(input),
                Some(performance::FORMAT) => self.review_performance(input),
                _ => anyhow::bail!("unrecognized source proposal"),
            };
        }
        self.review(&Recipe::parse(bytes)?)
    }

    fn approved((plan, result): (Value, Option<Vec<u8>>), expected: &str) -> Result<Vec<u8>> {
        ensure!(
            plan["plan_id"] == expected,
            "source, program selection or recipe changed since review"
        );
        result.context("review requires at least one change and no conflicts")
    }

    fn review(&self, recipe: &Recipe) -> Result<(Value, Option<Vec<u8>>)> {
        let mut analysis = recipe.compare_settings(&self.rig)?;
        recipe.include_coverage(&self.rig, &mut analysis);
        let mut qc = BTreeMap::new();
        let mut h90 = BTreeMap::new();
        for d in &analysis.differences {
            if !matches!(d.status, Status::Change) {
                continue;
            }
            let s = &d.setting;
            match d.device {
                "qc" => {
                    qc.insert((s.address.clone(), s.scene), s.value);
                }
                "h90" => {
                    h90.insert(s.address.as_str(), s.value);
                }
                _ => anyhow::bail!("unexpected recipe target"),
            }
        }
        let count = qc.len() + h90.len();
        let mut plan = json!({
            "format":"rigzen.source-plan","version":1,"offline_only":true,"hardware_ready":false,
            "source":self.info(),"unchanged":analysis.unchanged,"conflicts":analysis.conflicts,
            "changes":count,"differences":analysis.differences,"qc_coverage":analysis.qc_coverage,
            "h90_coverage":analysis.h90_coverage,"can_apply":false
        });
        let mut output = None;
        if analysis.conflicts == 0 && count > 0 {
            let mut next = Source::parse(&serde_json::to_vec(&self.source)?)?;
            if !qc.is_empty() {
                let grid = next.qc.as_mut().context("missing QC")?;
                grid.visit_controls(|key, scene, _, v| {
                    if let Some(n) = qc.remove(&(key.to_owned(), scene)) {
                        *v = json!(n);
                    }
                    Ok(())
                })?;
                ensure!(qc.is_empty(), "one or more QC settings were not updated");
            }
            if !h90.is_empty() {
                let program = if self.manual {
                    &mut next.manual_h90
                } else {
                    &mut next.h90
                };
                program
                    .as_mut()
                    .context("missing H90")?
                    .set_controls(&h90)?;
            }
            let bytes = serde_json::to_vec_pretty(&next)?;
            let built = Source::parse(&bytes)?.build()?;
            let fresh = selected(&built, self.manual)?;
            let verified = recipe.compare_settings(&fresh)?;
            ensure!(
                verified.conflicts == 0
                    && verified
                        .differences
                        .iter()
                        .all(|d| !matches!(d.status, Status::Change)),
                "source changes did not survive reconstruction"
            );
            plan["can_apply"] = json!(true);
            plan["result_definition_sha256"] = built.report["definition_sha256"].clone();
            plan["rounding"] = built.report["qc"]["rounding"].clone();
            output = Some(bytes);
        }
        plan["plan_id"] = json!(digest(&serde_json::to_vec(&(
            "rigzen.source-plan.v1",
            recipe,
            &plan
        ))?));
        Ok((plan, output))
    }
}
