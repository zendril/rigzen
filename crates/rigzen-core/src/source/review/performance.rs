//! Offline performance proposals bind the exact source and H90 program.
//! A read-only report never serves as a change request.
use super::{Session, Source};
use crate::digest;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) const FORMAT: &str = "rigzen.h90-performance";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Proposal {
    format: String,
    version: u8,
    definition_sha256: String,
    program: String,
    controls: BTreeMap<String, Change>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Change {
    base: Value,
    value: Value,
}

impl Session {
    fn role(&self) -> &'static str {
        if self.manual { "manual_h90" } else { "h90" }
    }

    pub fn h90_patch(&self) -> Result<Value> {
        let mut patch = self.rig.h90_patch()?;
        patch["coverage"]["performance_proposals"] =
            self.report[self.role()]["coverage"]["performance_proposals"].clone();
        patch["source"] = self.info();
        Ok(patch)
    }

    pub fn h90_performance(&self, block: Option<&str>) -> Result<Vec<u8>> {
        let program = if self.manual {
            &self.source.manual_h90
        } else {
            &self.source.h90
        };
        let controls = program
            .as_ref()
            .context("performance proposals require an H90 program")?
            .performance_controls()
            .into_iter()
            .filter(|(name, _)| {
                block.is_none_or(|b| matches!(b, "A" | "B") && name.split('.').next() == Some(b))
            })
            .map(|(key, value)| {
                (
                    key,
                    Change {
                        base: value.clone(),
                        value,
                    },
                )
            })
            .collect::<BTreeMap<_, _>>();
        ensure!(
            !controls.is_empty(),
            "no supported H90 performance settings for this selection"
        );
        let proposal = Proposal {
            format: FORMAT.into(),
            version: 1,
            program: self.role().into(),
            definition_sha256: self.report["definition_sha256"]
                .as_str()
                .context("missing definition digest")?
                .into(),
            controls,
        };
        Ok(serde_json::to_vec_pretty(&proposal)?)
    }

    pub(super) fn review_performance(&self, document: Value) -> Result<(Value, Option<Vec<u8>>)> {
        let input: Proposal = serde_json::from_value(document.clone())?;
        ensure!(
            input.format == FORMAT
                && input.version == 1
                && !input.controls.is_empty()
                && document == serde_json::to_value(&input)?,
            "invalid H90 performance proposal"
        );
        ensure!(
            self.report["definition_sha256"] == input.definition_sha256
                && self.role() == input.program,
            "source or program changed since the performance draft"
        );
        let mut next = Source::parse(&serde_json::to_vec(&self.source)?)?;
        let program = if self.manual {
            &mut next.manual_h90
        } else {
            &mut next.h90
        };
        let program = program.as_mut().context("missing H90 program")?;
        let original = program.performance_controls();
        let mut differences = vec![];
        for (address, row) in &input.controls {
            ensure!(
                original.get(address) == Some(&row.base),
                "unsupported performance setting or stale base at {address}"
            );
            if row.base == row.value {
                continue;
            }
            program
                .revise_performance(address, &row.value)
                .with_context(|| format!("reviewing {address}"))?;
            let actual = program
                .performance_controls()
                .remove(address)
                .context("missing revised H90 setting")?;
            ensure!(
                actual != row.base,
                "requested change has no effect at native precision for {address}"
            );
            differences.push(json!({"device":"h90","status":"change","address":address,
                "observed":row.base,"value":row.value,"reconstructed":actual}));
        }
        let count = differences.len();
        let mut plan = json!({"format":"rigzen.source-plan","version":1,"intent":FORMAT,
            "offline_only":true,"hardware_ready":false,"source":self.info(),
            "changes":count,"unchanged":input.controls.len()-count,"conflicts":0,
            "differences":differences,"can_apply":count>0});
        let output = if count > 0 {
            // Start from a verified source. Refresh protected fields only
            // after validating every proposed assignment and its side.
            next.protected_sha256 = next.protected()?;
            let bytes = serde_json::to_vec_pretty(&next)?;
            let built = Source::parse(&bytes)?.build()?;
            // The encoder re-reads the complete program, including both
            // algorithm and binary copies of assignment endpoints.
            plan["result_definition_sha256"] = built.report["definition_sha256"].clone();
            Some(bytes)
        } else {
            None
        };
        plan["plan_id"] = json!(digest(&serde_json::to_vec(&(
            "rigzen.h90-performance.v1",
            input,
            &plan
        ))?));
        Ok((plan, output))
    }
}
