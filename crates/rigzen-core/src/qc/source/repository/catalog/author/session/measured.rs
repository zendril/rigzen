//! Pin every ordinary numeric address to a complete shared edit and reversal.
//! Recompute each exceptional step from its measured start just as in the
//! numeric subset trial. Neither defaults alone nor an unrelated receipt suffice.
use super::*;

impl Catalog {
    pub(in crate::qc) fn measured_scene_probes(&self, trial: &mut Trial) -> Result<()> {
        let id = trial.id;
        let scope = self.session_controls(trial)?;
        let evidence = self
            .1
            .get(&id)
            .context("missing QC shared numeric evidence")?;
        let mut values = BTreeMap::new();
        for p in &mut trial.probes {
            let scale = scope
                .numeric
                .get(&p.key)
                .with_context(|| format!("unmeasured QC scene control {id} {}", p.key))?;
            let raw = scale.observed.context("missing QC insertion measurement")?;
            ensure!(
                scale.index == p.index
                    && scale.verified_edit
                    && scale.extended.is_none()
                    && scale.gate.is_none()
                    && (0.0..=1.0).contains(&raw)
                    && !raw.is_sign_negative(),
                "missing verified QC numeric setting for {id} {}",
                p.key
            );
            p.measured_start = Some(raw);
            if !p.matches_insertion(raw) {
                values.insert(p.key.clone(), scale.measured_step(raw)?);
            }
        }
        let prepared = self.requested_trial(id, &values, None)?;
        for p in &mut trial.probes {
            if values.contains_key(&p.key) {
                let change = prepared
                    .probes
                    .iter()
                    .find(|q| q.index == p.index && q.key == p.key)
                    .context("unmatched measured QC setting")?;
                p.target = change.target;
                p.display = change.display;
            }
            let raw = p.measured_start.context("missing QC starting position")?;
            let proof = evidence
                .settings
                .get(&p.key)
                .context("missing QC adjustment and reversal")?;
            let bits = |field: &str| proof[field].as_f64().map(|n| (n as f32).to_bits());
            ensure!(
                p.target > 0.
                    && p.target < 1.
                    && p.target != raw
                    && proof["index"] == p.index
                    && bits("insertion_normalized") == Some(raw.to_bits())
                    && bits("tested_normalized") == Some(p.target.to_bits())
                    && proof["tested_display"] == p.tested_value(),
                "measured QC scene step differs from shared proof for {id} {}",
                p.key
            );
        }
        Ok(())
    }
}
