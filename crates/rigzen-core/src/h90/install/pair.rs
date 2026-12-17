//! A pair is one review of two exact candidates. The second individual
//! permit cannot exist until the first verified saved playlist replaces
//! the initial one. Historical stages are usable only for reconciliation.
use super::{Creation, Permit, Plan, Playlist, Policy, Staged};
use crate::digest;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[cfg(test)]
pub(super) mod tests;

pub enum PairInput {
    Joint(Staged),
    Historical([Staged; 2]),
}

#[cfg_attr(test, derive(Clone))]
pub struct PairObservation {
    pub preview: Vec<u8>,
    pub before: Playlist,
    pub intent: Vec<u8>,
    pub after: Playlist,
    pub response: Option<Vec<u8>>,
}

pub struct Pair {
    plan: Plan,
    stage: Staged,
    order: [u8; 2],
    sources: BTreeMap<u8, String>,
    historical: Option<[Value; 2]>,
    review: Value,
}

pub struct PairReceipt {
    pub(super) order: [u8; 2],
    pub(super) saved: Playlist,
    report: Value,
}

impl Plan {
    pub(crate) fn pair(
        self,
        order: [u8; 2],
        sources: BTreeMap<u8, String>,
        input: PairInput,
    ) -> Result<Pair> {
        ensure!(
            self.all_new(&order) && self.create.keys().eq(sources.keys()),
            "review two new distinct INIT slots, with a verified H90 target and both role sources"
        );
        let (stage, historical) = match input {
            PairInput::Joint(s) => (s, None),
            PairInput::Historical([mut a, mut b]) => {
                ensure!(
                    a.programs.len() == 1 && b.programs.len() == 1,
                    "expected two single-role stages"
                );
                let programs = BTreeMap::from([
                    (
                        order[0],
                        a.programs
                            .remove(&order[0])
                            .context("wrong first staged program")?,
                    ),
                    (
                        order[1],
                        b.programs
                            .remove(&order[1])
                            .context("wrong second staged program")?,
                    ),
                ]);
                let report = self.stage_report(&programs)?;
                (Staged { report, programs }, Some([a.report, b.report]))
            }
        };
        let stage_id = self.stage_id(&stage)?;
        let mut pair = Pair {
            plan: self,
            stage,
            order,
            sources,
            historical,
            review: Value::Null,
        };
        // Reject an unusable second candidate before issuing the first
        // permit. No ID derived from this preflight can authorize slot two.
        for slot in order {
            pair.single(&pair.plan.before, slot)?;
        }
        let p = pair.plan.report();
        let mut review = json!({
            "format":"rigzen.h90-pair-plan","version":1,"experimental":true,
            "historical_only":pair.historical.is_some(),
            "source_sha256":p["source_sha256"],"collection_selection":p["collection_selection"],
            "plan_id":p["plan_id"],"stage_id":stage_id,"target_sha256":pair.plan.before.fingerprint()?,
            "init_sha256":p["init_sha256"],"actions":p["actions"],"candidates":pair.stage.report["programs"],
            "standalone_sources":pair.sources,"import_order":order,"on_load_slot":order[0],"manual_slot":order[1],
            "max_persistent_imports":2,"preserve_other_slots":97,
            "requires_clean_working_confirmation":true,"requires_first_saved_readback":true,
            "automatic_recall":false,"overwrite":false,"automatic_retry":false,"automatic_rollback":false,
            "physical_pairings_verified":false,"hardware_acceptance_passed":false
        });
        review["pair_id"] = digest(&serde_json::to_vec(&review)?).into();
        pair.review = review;
        Ok(pair)
    }
}

impl Pair {
    pub fn review(&self) -> &Value {
        &self.review
    }

    fn single(&self, baseline: &Playlist, slot: u8) -> Result<(Creation, Value)> {
        let staged = BTreeMap::from([(slot, self.stage.programs[&slot].clone())]);
        let policy = Policy {
            allowed: [slot].into(),
            init_sha256: Some(
                self.plan.report()["init_sha256"]
                    .as_str()
                    .context("missing INIT pin")?
                    .into(),
            ),
        };
        let definition = BTreeMap::from([(slot, self.plan.create[&slot].clone())]);
        let next = baseline.plan(&self.sources[&slot], &definition, &policy)?;
        let report = next.stage_report(&staged)?;
        let creation = next.creation(Staged {
            programs: staged,
            report: report.clone(),
        })?;
        Ok((creation, report))
    }

    fn check(creation: &Creation, log: &PairObservation, strict: bool) -> Result<Value> {
        ensure!(
            log.preview == serde_json::to_vec_pretty(creation.preview())?,
            "H90 pair child preview mismatch"
        );
        let evidence = creation.reconcile(
            &log.before,
            &log.intent,
            &log.after,
            log.response.as_deref(),
        )?;
        if strict {
            ensure!(
                evidence["matching_candidate_and_preservation"] == true
                    && evidence["response"] == "matches_saved_change"
                    && evidence["working_unchanged"] == true,
                "incomplete H90 verification at slot {}. Inspect both programs without resubmitting",
                creation.preview()["slot"]
            );
        }
        Ok(evidence)
    }

    /// Inspect the last intent after an interruption. No continuation,
    /// completion receipt or permission can be obtained from this report.
    pub fn reconcile(
        &self,
        prior: Option<&PairObservation>,
        pending: &PairObservation,
    ) -> Result<Value> {
        ensure!(
            self.historical.is_none(),
            "use the individual stage for a historical interruption"
        );
        let (first, _) = self.single(&self.plan.before, self.order[0])?;
        let (result, completed) = if let Some(prev) = prior {
            Self::check(&first, prev, true)?;
            let (second, _) = self.single(&prev.after, self.order[1])?;
            (Self::check(&second, pending, false)?, 1)
        } else {
            (Self::check(&first, pending, false)?, 0)
        };
        Ok(
            json!({"format":"rigzen.h90-pair-check","version":1,"pair_id":self.review["pair_id"],
            "verified_predecessors":completed,"last_intent":result,
            "offline_only":true,"continuation_allowed":false,"retry_allowed":false,
            "device_write_allowed":false,"hardware_acceptance_passed":false}),
        )
    }

    /// Consume the review even when no submissions can be verified.
    pub fn deliver(
        self,
        id: &str,
        clean: bool,
        mut send: impl FnMut(u8, Permit) -> Result<PairObservation>,
    ) -> Result<PairReceipt> {
        ensure!(
            clean && self.historical.is_none() && self.review["pair_id"] == id,
            "historical, stale or unconfirmed H90 pair"
        );
        self.run(true, |slot, permit| {
            send(slot, permit.context("missing creation permit")?)
        })
    }

    pub fn verify(
        self,
        mut read: impl FnMut(u8) -> Result<PairObservation>,
    ) -> Result<PairReceipt> {
        self.run(false, |slot, _| read(slot))
    }

    fn run(
        self,
        execute: bool,
        mut step: impl FnMut(u8, Option<Permit>) -> Result<PairObservation>,
    ) -> Result<PairReceipt> {
        let mut state = self.plan.before.clone();
        let mut transitions = Vec::new();
        for (i, slot) in self.order.into_iter().enumerate() {
            let (creation, report) = self.single(&state, slot)?;
            if let Some(old) = &self.historical {
                ensure!(
                    old[i] == report,
                    "historical stage differs from the checked source or predecessor"
                );
            }
            let permit = if execute {
                let id = creation.preview()["create_id"]
                    .as_str()
                    .context("missing child review")?;
                Some(self.single(&state, slot)?.0.authorize(id, true)?)
            } else {
                None
            };
            let log = step(slot, permit)?;
            let evidence = Self::check(&creation, &log, true)?;
            transitions.push(json!({"slot":slot,"prior_sha256":state.fingerprint()?,
                "after_sha256":log.after.fingerprint()?,"response_sha256":log.response.as_deref().map(digest),"check":evidence}));
            state = log.after;
        }
        // This also catches identity reuse across candidates or between
        // roles after a device remaps one of the offered IDs.
        let comparison = self.plan.compare_saved(&self.stage, &state)?;
        let report = json!({"format":"rigzen.h90-pair-result","version":1,"pair_id":self.review["pair_id"],
            "source_sha256":self.review["source_sha256"],"import_order":self.order,"offline_only":!execute,
            "historical_stages":self.historical.is_some(),"transitions":transitions,
            "final_target_sha256":state.fingerprint()?,"saved":comparison,"both_saved_checked":true,
            "active_programs_checked":false,"manual_pairing_verified":false,
            "freshness_proven":false,"hardware_acceptance_passed":false});
        Ok(PairReceipt {
            order: self.order,
            saved: state,
            report,
        })
    }
}

impl PairReceipt {
    pub fn report(&self) -> &Value {
        &self.report
    }

    /// Working observations for each role are optional, separate from
    /// both import receipts and the later manual QC pairing demonstration.
    pub fn with_recalls(mut self, load: &Playlist, manual: &Playlist) -> Result<Self> {
        let saved = self.saved.fingerprint()?;
        self.report["program_observations"] = json!({
            "on_preset_load":self.saved.check_selection(&saved,load,Some(self.order[0]))?,
            "manual":self.saved.check_selection(&saved,manual,Some(self.order[1]))?
        });
        self.report["active_programs_checked"] = true.into();
        Ok(self)
    }
}
