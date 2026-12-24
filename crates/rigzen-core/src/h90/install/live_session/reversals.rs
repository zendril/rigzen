//! Inventory-only evidence. These observations are never consulted by a
//! writer, the selection review, or the code that enables measured points.
use super::*;
use std::collections::BTreeMap;

type Address = [u32; 3];

#[derive(Default)]
pub(super) struct Reversals {
    complete: BTreeMap<Address, &'static str>,
    pending: Option<(Address, &'static str)>,
}

impl LiveRevision {
    // Called only after validating every retained step, the final full read
    // and all saved positions. A historical prefix can end mid-pair.
    pub(super) fn record_reversals(&self, session: &mut LiveSession, restored: bool) {
        let log = &mut session.exercised;
        let pending = log.pending.take();
        if self.evidence.len() != self.steps.len() {
            return;
        }
        if session.restore_only
            && restored
            && self.review["request"]["operation"] == "restore"
            && let Some((address, method)) = pending
            && let [step] = self.steps.as_slice()
            && step.reverse
            && step.address == address
            && self.evidence[0]["verified"] == true
        {
            log.complete.entry(address).or_insert(method);
        }
        if !self.is_exercise() || self.review["require_restoration"] != true {
            return;
        }
        let interrupted = self.review.get("interrupted_after").is_some();
        if interrupted && self.review["request"]["operation"] == "exercise_positions" {
            return;
        }
        for (pair, proof) in self.steps.chunks(2).zip(self.evidence.chunks(2)) {
            let forward = &pair[0];
            if !forward.repeat
                || forward.reverse
                || proof[0]["verified"] != true
                || !proof[0]["repeat_sha256"].is_string()
            {
                continue;
            }
            let at = forward.address;
            let same_return = pair
                .get(1)
                .is_some_and(|s| s.reverse && !s.repeat && s.address == at);
            if same_return && proof[1]["verified"] == true {
                // observe() already compared the complete reversal against
                // the pre-exercise body. A later stop cannot erase this pair.
                let label = if interrupted {
                    "verified_pair_before_stop"
                } else {
                    "verified_pair"
                };
                log.complete.entry(at).or_insert(label);
            } else if interrupted
                && !restored
                && self.review.get("probe_difference").is_none()
                && (pair.len() == 1 || same_return && self.review.get("position_residue").is_some())
            {
                // One precise forward read can qualify only after a separate
                // restoration of the same address to the original full body.
                let label = if self.review.get("rechecked_probe").is_some() {
                    "two_reads_and_separate_restoration"
                } else {
                    "repeat_and_separate_restoration"
                };
                log.pending = Some((at, label));
            }
        }
    }
}

impl LiveSession {
    /// An exact reversal can still have an unrecognized forward display.
    /// Keep its proof, but don't recommend the same isolated experiment.
    /// This changes only the inventory copy, never the primary session.
    pub(crate) fn exclude_unconfirmed_inventory_trials(&self, report: &mut Value) {
        let Some(rows) = report["read_only_controls"].as_array_mut() else {
            return;
        };
        for rejected in &self.read_only {
            if rejected["position_trial_blocker"] != "unconfirmed_object_grid" {
                continue;
            }
            let Ok(at) = serde_json::from_value::<Address>(rejected["address"].clone()) else {
                continue;
            };
            if !self.exercised.complete.contains_key(&at) {
                continue;
            }
            for row in rows.iter_mut().filter(|r| {
                r["position_trial"].is_object()
                    && r["standalone_trial"] == true
                    && [
                        "address",
                        "algorithm",
                        "side",
                        "control",
                        "current",
                        "position",
                    ]
                    .iter()
                    .all(|&k| !rejected[k].is_null() && r[k] == rejected[k])
            }) {
                if let Some(obj) = row.as_object_mut() {
                    obj.remove("position_trial");
                    obj.remove("standalone_trial");
                    obj.insert(
                        "position_trial_blocker".into(),
                        "unconfirmed_object_grid".into(),
                    );
                }
            }
        }
    }

    pub(crate) fn inventory_reversals(
        &self,
        others: &[LiveSession],
    ) -> Result<BTreeMap<Address, (&'static str, bool)>> {
        self.inventory_pair()?;
        let mut result = BTreeMap::new();
        let mut seen = BTreeSet::new();
        for (index, session) in std::iter::once(self).chain(others).enumerate() {
            ensure!(seen.insert(&session.chain), "duplicate H90 exercise chain");
            let other = index != 0;
            if other {
                // Only aggregate reversal evidence. A lookup by algorithm,
                // matching slot number, or a similar display is insufficient.
                session.restored()?;
                let prior = &session.current;
                let now = &self.current;
                ensure!(
                    !session.exercised.complete.is_empty()
                        && session.source == self.source
                        && session.baseline == self.baseline
                        && prior.slot == now.slot
                        && prior.inventory.device_profile()? == now.inventory.device_profile()?
                        && prior.inventory.list == now.inventory.list
                        && prior.inventory.name == now.inventory.name
                        && prior.inventory.entries.get(&prior.slot)
                            == now.inventory.entries.get(&now.slot),
                    "different H90 example or missing exact reversal"
                );
            }
            for (&address, &method) in &session.exercised.complete {
                result.entry(address).or_insert((method, other));
            }
        }
        Ok(result)
    }
}
