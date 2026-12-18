//! Rehearse the same program and direct entries without inventing device
//! observations. The simulation has no transport, target IDs or save permit.
use super::{Definition, Delta, Tone};
use crate::{digest, h90::sysex::mix};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Default)]
pub struct Rehearsal {
    current: Option<Tone>,
    revision: usize,
    saved: bool,
}

impl Rehearsal {
    pub fn current(&self) -> Result<&Tone> {
        self.current
            .as_ref()
            .context("start the H90 rehearsal with a complete program")
    }

    fn plan(&self, patch: &Tone) -> Result<(Tone, Value)> {
        ensure!(!self.saved, "H90 rehearsal already saved");
        let mut changes = Vec::new();
        let mut blockers = Vec::new();
        let next = if let Some(prior) = &self.current {
            let next = prior.revised_by(patch)?;
            let mut base = prior.definition()?;
            let wanted = next.requests(&base)?;
            let mut delta = Delta::default();
            for k in &wanted {
                // A rehearsal has no independent manual observations. The
                // accepted definition supplies both the baseline and state.
                delta.consider(k, k.base, k.base, Some(k.base), |_| None);
            }
            changes = delta.edits;
            blockers = delta.blockers;
            if blockers.is_empty() {
                let mut updates = BTreeMap::new();
                for k in delta.pending {
                    let input = k
                        .model
                        .working_input(k.side, k.index)
                        .context("missing H90 input")?;
                    // Exercise the actual forward and reverse encoders. No
                    // bytes, fabricated replies or approvals leave this path.
                    mix::encode(input, k.requested as u8)?;
                    mix::encode(input, k.base as u8)?;
                    updates.insert(format!("{}.{}", k.side, input.field.key), k.requested);
                }
                base.set_controls(&updates.iter().map(|(k, v)| (k.as_str(), *v)).collect())?;
                ensure!(base == next.definition()?, "unexplained H90 program change");
            }
            next
        } else {
            patch
                .definition()
                .context("the first simulated H90 definition must use mode program")?;
            patch.clone()
        };
        let mut review = json!({"format":"rigzen.h90.simulation_preview","version":1,"simulation":true,
            "revision":self.revision,"device_access":false,"hardware_verified":false,
            "current_observation_verified":false,"target_checks_pending":true,"device_writes":0,
            "prepares_program":self.current.is_none(),"can_apply":blockers.is_empty(),
            "working_edits":if blockers.is_empty(){changes.len()}else{0},
            "changes":changes,"blockers":blockers,"yaml":next.yaml()?,
            "definition_id":digest(&serde_json::to_vec(&next)?),
            "working":next.check()?["working"],"imports":0,"saves":0,"selections":0});
        if blockers.is_empty() {
            review["preview_id"] = digest(&serde_json::to_vec(&(
                "h90-rehearsal",
                &self.current,
                &review,
            ))?)
            .into();
        }
        Ok((next, review))
    }

    pub fn preview(&self, tone: &Tone) -> Result<Value> {
        Ok(self.plan(tone)?.1)
    }

    pub fn apply(&mut self, tone: &Tone, approval: Option<&str>) -> Result<Value> {
        let (next, mut report) = self.plan(tone)?;
        ensure!(
            report["can_apply"] == true,
            "H90 rehearsal blocked: {}",
            report["blockers"]
        );
        ensure!(
            approval.is_none_or(|key| report["preview_id"] == key),
            "stale H90 rehearsal preview"
        );
        if self.current.is_none() || report["working_edits"] != 0 {
            self.current = Some(next);
            self.revision += 1;
        }
        report["format"] = "rigzen.h90.simulation_result".into();
        report["revision"] = self.revision.into();
        let accepted = self.current()?;
        report["yaml"] = accepted.yaml()?.into();
        report["definition_id"] = digest(&serde_json::to_vec(accepted)?).into();
        Ok(report)
    }

    pub fn status(&self) -> Result<Value> {
        let current = self.current()?;
        let bytes = current.definition()?.encode()?;
        Ok(
            json!({"format":"rigzen.h90.simulation","version":1,"simulation":true,
            "definition":current,"yaml":current.yaml()?,"revision":self.revision,
            "definition_id":digest(&serde_json::to_vec(current)?),"native_sha256":digest(&bytes),
            "device_access":false,"device_writes":0,"native_roundtrip_verified":true,
            "hardware_verified":false,"recall_verified":false,
            "simulated_save":self.saved,"closed":self.saved}),
        )
    }

    pub fn save(&mut self, document: &Tone) -> Result<Value> {
        ensure!(!self.saved, "H90 rehearsal already saved");
        let expected = self.current()?.definition()?;
        ensure!(
            document.definition()? == expected,
            "supply the complete accepted H90 program for a simulated save"
        );
        let encoded = document.definition()?.encode()?;
        ensure!(
            Definition::read(&encoded)? == expected,
            "simulated H90 file round trip changed settings"
        );
        self.saved = true;
        self.status()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::h90::tone::{EXAMPLE, WORKING};

    #[test]
    fn a_rehearsal_uses_the_writer_domain_without_claiming_an_observation() -> Result<()> {
        let mut sim = Rehearsal::default();
        let sparse = |controls: &str| Tone::parse(WORKING.replace("Mix: 24", controls).as_bytes());
        let initial = Tone::parse(EXAMPLE.as_bytes())?;
        assert!(sim.apply(&sparse("Size: 49")?, None).is_err());
        let plan = sim.preview(&initial)?;
        let key = plan["preview_id"].as_str().unwrap();
        sim.apply(&initial, Some(key))?;
        let original = sim.status()?;
        for controls in ["Mix: 26, Decay: 2", "Diffusion: 30", "Mix: 31.1", "Size: 0"] {
            let request = sparse(controls)?;
            let review = sim.preview(&request)?;
            assert_eq!(review["can_apply"], false);
            assert_eq!(review["working_edits"], 0);
            assert!(sim.apply(&request, None).is_err());
            assert_eq!(original, sim.status()?);
        }
        for (i, key) in [
            ("Size: 49", "Size"),
            ("Mix: 26", "Mix"),
            ("Low Level: 70", "Low Level"),
        ] {
            let updated = sparse(i)?;
            let result = sim.apply(&updated, None)?;
            assert_eq!(result["working_edits"], 1);
            assert_eq!(result["changes"][0]["control"], key);
            assert_eq!(result["device_writes"], 0);
        }
        let original_update = sparse("Size: 70")?;
        assert!(sim.apply(&original_update, Some(key)).is_err());
        let accepted = sim.current()?.clone();
        assert_eq!(sim.apply(&accepted, None)?["revision"], 4);
        assert!(sim.save(&initial).is_err());
        let final_state = sim.save(&accepted)?;
        assert_eq!(final_state["simulated_save"], true);
        assert_eq!(final_state["hardware_verified"], false);
        assert_eq!(final_state["definition"]["a"]["controls"]["Size"], 49.);
        assert_ne!(final_state["native_sha256"], original["native_sha256"]);
        assert!(sim.apply(&accepted, None).is_err());
        Ok(())
    }
}
