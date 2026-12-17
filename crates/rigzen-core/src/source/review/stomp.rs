//! A typed move changes just the index of a complete observed group.
//! The review rebuilds from JSON and checks a reverse move on decoded bytes.
use super::{Session, Source};
use crate::{digest, qc::source::Definition};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub(super) const FORMAT: &str = "rigzen.move-stomp";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Proposal {
    format: String,
    version: u8,
    definition_sha256: String,
    from: u8,
    to: u8,
    group: Value,
}

impl Session {
    fn stomp_proposal(&self, from: u8, to: u8) -> Result<Proposal> {
        let qc = self
            .source
            .qc
            .as_ref()
            .context("moving a stomp requires a QC source")?;
        Ok(Proposal {
            format: FORMAT.into(),
            version: 1,
            from,
            to,
            definition_sha256: self.report["definition_sha256"]
                .as_str()
                .context("missing definition digest")?
                .into(),
            group: qc.stomp_group(from, to)?,
        })
    }

    pub fn move_stomp(&self, from: u8, to: u8) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec_pretty(&self.stomp_proposal(from, to)?)?)
    }

    pub(super) fn review_stomp(&self, input: Value) -> Result<(Value, Option<Vec<u8>>)> {
        let p: Proposal = serde_json::from_value(input.clone())?;
        ensure!(
            input == serde_json::to_value(self.stomp_proposal(p.from, p.to)?)?,
            "stomp group, source or proposal metadata changed"
        );
        let mut next = Source::parse(&serde_json::to_vec(&self.source)?)?;
        let qc = next.qc.as_mut().context("expected a QC preset")?;
        let original = qc.encode()?;
        qc.relocate_stomp(p.from, p.to)?;
        next.protected_sha256 = next.protected()?;
        let bytes = serde_json::to_vec_pretty(&next)?;
        let built = Source::parse(&bytes)?.build()?;
        let mut fresh = Definition::read(
            built
                .files
                .get("qc-offline.pb")
                .context("missing reconstructed QC")?,
        )?;
        ensure!(
            fresh.stomp_group(p.to, p.from)? == p.group,
            "reconstructed stomp group changed"
        );
        fresh.relocate_stomp(p.to, p.from)?;
        ensure!(
            fresh.encode()? == original,
            "QC stomp reversal did not restore the original grid"
        );
        let mut plan = json!({"format":"rigzen.source-plan","version":1,"intent":FORMAT,
            "offline_only":true,"hardware_ready":false,"device_write_allowed":false,
            "source":self.info(),"changes":1,"unchanged":0,"conflicts":0,"can_apply":true,
            "differences":[{"device":"qc","status":"change","control":"stomp_index",
                "observed":p.from,"value":p.to,"group":p.group}],
            "reconstructed_group_verified":true,"reverse_grid_match":true,
            "result_definition_sha256":built.report["definition_sha256"]});
        plan["plan_id"] = digest(&serde_json::to_vec(&(
            "rigzen.move-stomp.v1",
            input,
            &plan,
        ))?)
        .into();
        Ok((plan, Some(bytes)))
    }
}
