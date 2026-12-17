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

mod adapt;
pub use adapt::Adaptation;
mod collection;
mod defaults;
mod performance;
mod states;
mod stomp;
mod trial;
pub use collection::Revision;

/// An immutable, validated view for local commands or read-only MCP.
pub struct Session {
    source: Box<Source>,
    manual: bool,
    rig: Rig,
    report: Value,
    collection: Option<Box<collection::Binding>>,
    h90_working: Option<Box<crate::h90::install::WorkingObservation>>,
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
            collection: None,
            h90_working: None,
        })
    }
}

impl Session {
    /// Source-wide capabilities always describe both roles.
    pub fn capabilities(&self, compact: bool) -> Result<Value> {
        let mut result = self.source.capabilities(&self.report, compact)?;
        self.describe_h90_preview(&mut result);
        Ok(result)
    }

    fn describe_h90_preview(&self, result: &mut Value) {
        if self.source.h90.is_some() {
            result["h90_parameter_preview"] = json!({
                "format":"rigzen.variation","max_algorithm_controls":1,
                "archive_bound":self.h90_working.is_some(),
                "scope":if self.h90_working.is_some() {"archived_working_value"} else {"source_intent_only"},
                "mapping_edits":false,"device_write_allowed":false,
                "hardware_verified":false
            });
        }
    }

    pub fn yaml(&self) -> Result<String> {
        self.source.yaml()
    }

    /// A variation applies to the complete startup source. It can never
    /// change the loaded collection or its other users.
    pub fn variation_yaml(&self, changes: &[u8]) -> Result<String> {
        self.source.vary(changes)?.yaml()
    }

    /// Bind read-only archive evidence once at CLI/MCP startup. A variation
    /// can never supply a capture path, an address or a property index.
    pub fn with_h90_working(
        mut self,
        observed: crate::h90::install::WorkingObservation,
    ) -> Result<Self> {
        ensure!(
            self.source.h90.is_some(),
            "working preview requires an H90 source"
        );
        self.h90_working = Some(Box::new(observed));
        Ok(self)
    }

    pub fn preview_variation(&self, changes: &[u8]) -> Result<Value> {
        let base = &self.report["definition_sha256"];
        let parameter = self
            .source
            .h90_parameter(changes, base, self.h90_working.as_deref())?;
        if self.h90_working.is_some() {
            let mut review=parameter.context("working preview needs exactly one named H90 algorithm control and no other changes")?;
            review["base_sha256"] = base.clone();
            review["variation_sha256"] = digest(changes).into();
            review["candidate_rebuilt"] = false.into();
            return Ok(review);
        }
        let new = self.source.vary(changes)?;
        let yaml = new.yaml()?;
        let before = super::RevisionSnapshot::source(self.source.json()?)?;
        let after = super::RevisionSnapshot::source(yaml.as_bytes().to_vec())?;
        let report = new.build()?.report;
        let limits = new.capabilities(&report, true)?;
        let qc = &limits["qc"];
        let mut review = json!({"format":"rigzen.variation-review","version":1,
            "base_sha256":self.report["definition_sha256"],"variation_sha256":digest(changes),
            "result_sha256":report["definition_sha256"], "yaml_sha256":digest(yaml.as_bytes()),
            "diff":before.diff(&after)?,
            "qc_working_build_blockers":qc["working_build_blockers"],
            "qc_install_workflow":qc["install_workflow"],"qc_install_blockers":qc["install_blockers"],
            "qc_paired_install_blockers":qc["paired_install_blockers"],
            "h90_creation_blockers":limits["h90"]["creation_blockers"],
            "manual_h90_creation_blockers":limits["manual_h90"]["creation_blockers"],
            "pairings_preserved":true,"dependencies_preserved":true,
            "source_rebuilt":true,"offline_only":true,"device_write_allowed":false});
        if let Some(estimate) = parameter {
            review["h90_parameter"] = estimate;
        }
        Ok(review)
    }

    pub fn rig(&self) -> &Rig {
        &self.rig
    }

    pub fn compatibility(&self, target: &crate::firmware::Target) -> crate::firmware::Assessment {
        target.source_review(&self.report, self.source.qc.as_ref())
    }

    /// Rehearse the complete source, including both H90 roles even when
    /// the manual program is selected for recipe editing.
    pub fn installer(
        &self,
        target: &crate::firmware::Target,
        slot: Option<u8>,
    ) -> Result<super::Installer> {
        let installer = super::Installer::source(&self.source, target, slot)?;
        Ok(if let Some(selection) = &self.collection {
            installer.with_selection(selection.info())
        } else {
            installer
        })
    }

    pub fn info(&self) -> Value {
        let mut info = json!({"format":"rigzen.source","version":1,"offline_only":true,"hardware_ready":false,
            "definition_sha256":self.report["definition_sha256"],
            "selected_h90":if self.manual {Some("manual_h90")} else if self.source.h90.is_some() {Some("h90")} else {None},
            "pairings":self.report["pairings"],"dependencies":self.report["dependencies"],
            "blockers":self.report["blockers"]});
        self.describe_h90_preview(&mut info);
        if let Some(binding) = &self.collection {
            info["collection"] = binding.info();
        }
        info
    }

    pub fn qc_patch(&self, scene: Option<char>) -> Result<Value> {
        let mut patch = self.rig.qc_patch(scene)?;
        for field in ["scene_state_proposals", "shared_state_proposals"] {
            patch["coverage"][field] = self.report["qc"]["coverage"][field].clone();
        }
        patch["source"] = self.info();
        Ok(patch)
    }

    pub fn plan(&self, recipe: &Recipe) -> Result<Value> {
        self.plan_document(&serde_json::to_vec(recipe)?)
    }

    pub fn apply(&self, recipe: &Recipe, expected: &str) -> Result<Vec<u8>> {
        self.apply_document(&serde_json::to_vec(recipe)?, expected)
    }

    pub fn plan_document(&self, bytes: &[u8]) -> Result<Value> {
        self.review_document(bytes).map(|(plan, _)| plan)
    }

    pub fn apply_document(&self, bytes: &[u8], expected: &str) -> Result<Vec<u8>> {
        ensure!(
            self.collection.is_none(),
            "use apply_revision for a collection"
        );
        match self.apply_revision(bytes, expected)? {
            Revision::Source(bytes) => Ok(bytes),
            Revision::Collection { .. } => anyhow::bail!("expected an individual source"),
        }
    }

    pub fn apply_revision(&self, bytes: &[u8], expected: &str) -> Result<Revision> {
        let (plan, result) = self.review_document(bytes)?;
        ensure!(
            plan["plan_id"] == expected,
            "source, program selection or recipe changed since review"
        );
        result.context("review requires at least one change and no conflicts")
    }

    fn review_document(&self, bytes: &[u8]) -> Result<(Value, Option<Revision>)> {
        crate::check_size(bytes)?;
        let (mut plan, output) = if bytes.iter().find(|c| !c.is_ascii_whitespace()) == Some(&b'{')
            && let Ok(value) = serde_json::from_slice::<Value>(bytes)
            && value.get("format").is_some()
        {
            let super::strict::Unique(input) = serde_json::from_slice(bytes)?;
            match value["format"].as_str() {
                Some(collection::remap::FORMAT) => return self.review_remap(input),
                Some(states::FORMAT | states::SHARED) => self.review_states(input),
                Some(performance::FORMAT) => self.review_performance(input),
                Some(stomp::FORMAT) => self.review_stomp(input),
                _ => anyhow::bail!("unrecognized source proposal"),
            }?
        } else {
            self.review(&Recipe::parse(bytes)?)?
        };
        let Some(binding) = &self.collection else {
            return Ok((plan, output.map(Revision::Source)));
        };
        let revision = output
            .map(|bytes| binding.revision(&bytes, self.manual))
            .transpose()?;
        if let Some(Revision::Collection { review, .. }) = &revision {
            plan["collection_revision"] = review.clone();
        }
        plan["plan_id"] = json!(digest(&serde_json::to_vec(&(
            "rigzen.collection-plan.v1",
            &plan
        ))?));
        Ok((plan, revision))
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
