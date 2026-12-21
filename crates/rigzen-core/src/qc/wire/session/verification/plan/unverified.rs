//! Replay a numeric subset without relying on any earlier trial directory.
//! Earlier observations narrow the work and pin measured starts when
//! declarations disagree. The current catalog supplies addresses, curves,
//! steps and bounds. An earlier receipt alone cannot authorize any write.
use super::*;
use crate::qc::Catalog;

type Starts = BTreeMap<u32, BTreeMap<String, u32>>;

impl VerificationPlan {
    pub fn unverified(
        source: VacantGrid,
        spare: u8,
        ids: &[u32],
        isolation: Isolation,
        measured: &Catalog,
    ) -> Result<Self> {
        measured.check_trial_device(source.device())?;
        ensure!(
            !ids.is_empty() && ids.len() <= 1024,
            "select one or more QC models"
        );
        ensure!(
            Catalog::from_target(source.target_data().1)?.draft_sha() == measured.draft_sha(),
            "QC trial catalog differs from the selected unit"
        );
        let mut keys = BTreeMap::new();
        let mut starts = Starts::new();
        let mut models = vec![];
        let mut seen = std::collections::BTreeSet::new();
        for &id in ids {
            ensure!(seen.insert(id), "repeated QC model");
            let pending = measured.unverified_numeric_keys(id)?;
            if !pending.is_empty() {
                let trial = measured.trial(id)?;
                let scope = measured.numeric_candidates(&trial)?;
                for p in &trial.probes {
                    if pending.contains(&p.key)
                        && let Some(raw) = scope.numeric.get(&p.key).and_then(|s| s.observed)
                        && !p.matches_insertion(raw)
                    {
                        starts
                            .entry(id)
                            .or_default()
                            .insert(p.key.clone(), raw.to_bits());
                    }
                }
                models.push(id);
                keys.insert(id, pending);
            }
        }
        ensure!(
            !models.is_empty(),
            "no remaining shared numeric controls for those models"
        );
        Self::numeric_subset(source, spare, &models, isolation, keys, starts)
    }

    pub(in crate::qc::wire::session::verification) fn numeric_subset(
        source: VacantGrid,
        spare: u8,
        ids: &[u32],
        isolation: Isolation,
        keys: BTreeMap<u32, Vec<String>>,
        starts: Starts,
    ) -> Result<Self> {
        ensure!(
            !ids.is_empty() && ids.len() == keys.len(),
            "incomplete numeric trial scope"
        );
        let mut plan = Self::new(source, spare, ids, 0, false, isolation)?;
        let catalog = Catalog::from_target(plan.source.target_data().1)?;
        ensure!(
            starts.keys().all(|id| keys.contains_key(id)),
            "unexpected measured QC model"
        );
        let mut total = 0;
        for trial in &mut plan.trials {
            let selected = keys
                .get(&trial.id)
                .context("missing numeric trial controls")?;
            let unique = selected.iter().collect::<std::collections::BTreeSet<_>>();
            ensure!(
                !trial.bypass_test && !selected.is_empty() && unique.len() == selected.len(),
                "expected distinct numeric controls"
            );
            trial.probes.retain(|p| unique.contains(&p.key));
            ensure!(
                trial.probes.len() == selected.len(),
                "unsupported numeric control in QC trial"
            );
            if let Some(fields) = starts.get(&trial.id) {
                ensure!(!fields.is_empty(), "empty QC measurements");
                let scope = catalog.numeric_candidates(trial)?;
                let mut values = BTreeMap::new();
                for (key, &bits) in fields {
                    let raw = f32::from_bits(bits);
                    let probe = trial
                        .probes
                        .iter()
                        .find(|p| &p.key == key)
                        .context("unexpected measured QC key")?;
                    let scale = scope.numeric.get(key).context("missing QC numeric scale")?;
                    ensure!(
                        (0.0..=1.0).contains(&raw)
                            && !raw.is_sign_negative()
                            && scale.index == probe.index
                            && !probe.matches_insertion(raw),
                        "invalid measured QC starting position"
                    );
                    values.insert(key.clone(), scale.measured_step(raw)?);
                }
                // Re-enter through the ordinary musical-value validator and
                // registry cross-check. The plan has no raw target input.
                let prepared = catalog.requested_trial(trial.id, &values, None)?;
                for change in prepared.probes {
                    let p = trial
                        .probes
                        .iter_mut()
                        .find(|p| p.index == change.index && p.key == change.key)
                        .context("unmatched measured QC field")?;
                    let raw = f32::from_bits(fields[&p.key]);
                    ensure!(
                        change.target != raw && change.target > 0. && change.target < 1.,
                        "unsafe measured QC test step"
                    );
                    p.measured_start = Some(raw);
                    p.display = change.display;
                    p.target = change.target;
                }
            }
            total += trial.probes.len();
        }
        let review = &mut plan.review;
        review
            .as_object_mut()
            .context("missing QC trial review")?
            .remove("plan_id");
        review["version"] = 7.into();
        review["numeric_keys"] = json!(keys);
        if !starts.is_empty() {
            review["measured_start_bits"] = json!(starts);
        }
        review["max_control_tests"] = total.into();
        if plan.trials.len() == 1 {
            review["trial"] = serde_json::to_value(&plan.trials[0])?;
        }
        review["rehearsal"] = rehearse::check(&plan.trials)?;
        gated::review(&plan.trials, review)?;
        review["method"] = json!(
            "Change and reverse the listed numeric settings lacking adjustments in the supplied evidence. Check the complete grid after each write on the disconnected row."
        );
        plan.approval = crate::digest(&serde_json::to_vec(&(
            &*review,
            &plan.trials,
            plan.source.report(true)?,
        ))?);
        review["plan_id"] = plan.approval.clone().into();
        Ok(plan)
    }
}
