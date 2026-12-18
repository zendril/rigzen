//! Rehearse the same program and direct entries without inventing device
//! observations. The simulation has no transport, target IDs or save permit.
use super::{Definition, Delta, Tone};
use crate::{digest, h90::sysex::mix};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Default, Clone)]
pub struct Rehearsal {
    start: Option<Definition>,
    manual: Option<Tone>,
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

    // An independently simulated turn can change a control that is
    // authorable but cannot be set by a working text entry.
    pub fn simulate_turn(&mut self, side: char, control: &str, value: Value) -> Result<Value> {
        ensure!(!self.saved, "H90 rehearsal already saved");
        let current = self.current()?;
        let heard = self.manual.as_ref().unwrap_or(current);
        let actual = heard.revise(side, control, value)?;
        let projection = actual.definition()?;
        if projection == heard.definition()? {
            return self.status();
        }
        let mut next = self.clone();
        next.manual = (projection != current.definition()?).then_some(actual);
        next.revision += 1;
        let status = next.status()?;
        *self = next;
        Ok(status)
    }

    fn plan(&self, patch: &Tone) -> Result<(Tone, Option<Tone>, Value)> {
        ensure!(!self.saved, "H90 rehearsal already saved");
        let mut changes = Vec::new();
        let mut blockers = Vec::new();
        let mut preserved = Vec::new();
        let mut observed = None;
        let next = if let Some(prior) = &self.current {
            let next = prior.revised_by(patch)?;
            let mut base = self.manual.as_ref().unwrap_or(prior).definition()?;
            let before = prior.requests(&base)?;
            let wanted =
                next.requests(self.start.as_ref().context("missing initial H90 program")?)?;
            ensure!(before.len() == wanted.len(), "H90 control count changed");
            let mut delta = Delta::default();
            let mut working = BTreeMap::new();
            for (k, old) in wanted.iter().zip(&before) {
                ensure!(
                    (k.side, k.index) == (old.side, old.index),
                    "H90 control address changed"
                );
                working.insert((k.side, k.index), old.base);
                // old.base is the simulated working value. k.base remains
                // the original saved value throughout the rehearsal.
                delta.consider(k, old.base, old.base, Some(old.requested as f32), |_| None);
            }
            changes = delta.edits;
            blockers = delta.blockers;
            preserved = delta.preserved;
            if blockers.is_empty() {
                let mut updates = BTreeMap::new();
                for k in delta.pending {
                    let input = k
                        .model
                        .working_input(k.side, k.index)
                        .context("missing H90 input")?;
                    mix::encode(input, k.requested as u8)?;
                    mix::encode(input, working[&(k.side, k.index)] as u8)?;
                    updates.insert(format!("{}.{}", k.side, input.field.key), k.requested);
                }
                base.set_controls(&updates.iter().map(|(k, v)| (k.as_str(), *v)).collect())?;
                if !preserved.is_empty() {
                    observed = Some(next.with_manual(&preserved)?);
                }
                ensure!(
                    base == observed.as_ref().unwrap_or(&next).definition()?,
                    "unexplained H90 program change"
                );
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
        // Preserve existing checkpoint IDs when there were no manual turns.
        if let Some(actual) = &self.manual {
            review["preserved"] = json!(preserved);
            review["working_sha256"] = digest(&actual.definition()?.encode()?).into();
            if blockers.is_empty() {
                let projected = observed.as_ref().unwrap_or(&next);
                review["projected_sha256"] = digest(&projected.definition()?.encode()?).into();
            }
        }
        if blockers.is_empty() {
            review["preview_id"] = digest(&serde_json::to_vec(&(
                "h90-rehearsal",
                &self.current,
                &review,
            ))?)
            .into();
        }
        Ok((next, observed, review))
    }

    pub fn preview(&self, tone: &Tone) -> Result<Value> {
        Ok(self.plan(tone)?.2)
    }

    pub fn apply(&mut self, tone: &Tone, approval: Option<&str>) -> Result<Value> {
        let (next, observed, mut report) = self.plan(tone)?;
        ensure!(
            report["can_apply"] == true,
            "H90 rehearsal blocked: {}",
            report["blockers"]
        );
        ensure!(
            approval.is_none_or(|key| report["preview_id"] == key),
            "stale H90 rehearsal preview"
        );
        if self.current.is_none() {
            self.start = Some(next.definition()?);
        }
        let adopt = self.manual.is_some() && next.definition()? != self.current()?.definition()?;
        if self.current.is_none() || report["working_edits"] != 0 || adopt {
            self.current = Some(next);
            self.manual = observed;
            self.revision += 1;
        }
        if let Some(projected) = report.get("projected_sha256").cloned() {
            report["working_sha256"] = projected;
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
        let mut status = json!({"format":"rigzen.h90.simulation","version":1,"simulation":true,
            "definition":current,"yaml":current.yaml()?,"revision":self.revision,
            "definition_id":digest(&serde_json::to_vec(current)?),"native_sha256":digest(&bytes),
            "device_access":false,"device_writes":0,"native_roundtrip_verified":true,
            "hardware_verified":false,"recall_verified":false,"pending_manual_changes":[],
            "simulated_save":self.saved,"closed":self.saved});
        status["working_sha256"] = status["native_sha256"].clone();
        if let Some(actual) = &self.manual {
            let (_, candidate, plan) = self.plan(current)?;
            let proposal = candidate.context("missing manual H90 adjustments")?;
            let yaml = proposal.yaml()?;
            let proof = self.preview(&Tone::parse(yaml.as_bytes())?)?;
            ensure!(
                proof["can_apply"] == true
                    && proof["working_edits"] == 0
                    && proof["preserved"] == json!([])
                    && proposal.definition()? == actual.definition()?,
                "manual H90 proposal differs from the working program"
            );
            status["working_sha256"] = plan["working_sha256"].clone();
            status["pending_manual_changes"] = plan["preserved"].clone();
            status["manual_revision"] = crate::source::manual_proposal(Ok(yaml));
            status["manual_revision"]["observation"] = "simulation".into();
        }
        Ok(status)
    }

    pub fn save(&mut self, document: &Tone) -> Result<Value> {
        ensure!(!self.saved, "H90 rehearsal already saved");
        ensure!(
            self.manual.is_none(),
            "review and accept manual H90 settings before simulating a save"
        );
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
    fn adopting_a_manual_turn_never_expands_the_original_working_range() -> Result<()> {
        let mut sim = Rehearsal::default();
        let tone = Tone::parse(EXAMPLE.as_bytes())?;
        sim.apply(&tone, None)?;
        // The simulated player can set an integer from a fractional starting
        // value. This does not make a direct text edit reversible.
        let pending = sim.simulate_turn('A', "Diffusion", json!(7))?;
        assert!(sim.save(&tone).is_err());
        assert!(sim.simulate_turn('B', "Mix", json!(44)).is_err());
        assert_eq!(sim.status()?, pending);
        let next = Tone::parse(
            pending["manual_revision"]["yaml"]
                .as_str()
                .unwrap()
                .as_bytes(),
        )?;
        assert_eq!(sim.apply(&next, None)?["working_edits"], 0);
        assert_eq!(sim.status()?["pending_manual_changes"], json!([]));
        let attempted = next.revise('A', "Diffusion", json!(8))?;
        let plan = sim.preview(&attempted)?;
        assert_eq!(plan["can_apply"], false);
        assert_eq!(
            plan["blockers"][0]["reason"],
            "requires_reversible_whole_number"
        );
        assert_eq!(plan["working_edits"], 0);
        Ok(())
    }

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
