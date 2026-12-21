//! Evidence for the ordinary shared numeric keys only. A measured insertion,
//! a completed shared adjustment and reversal, and a scene trial are distinct.
use super::*;

#[derive(Default, Serialize)]
struct Counts {
    numeric_controls: usize,
    measured_insertion_defaults: usize,
    adjusted_and_reversed: usize,
    unverified_adjustments: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pending_band_gains: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pending_after_bypass: usize,
    scene_trials: usize,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

#[derive(Default, Serialize)]
struct Model {
    id: u32,
    #[serde(flatten)]
    counts: Counts,
    unverified_keys: Vec<String>,
    unmeasured_keys: Vec<String>,
    scene_trial_keys: Vec<String>,
}

#[derive(Default, Serialize)]
pub(super) struct Report {
    #[serde(flatten)]
    totals: Counts,
    models: Vec<Model>,
}

impl Catalog {
    /// Exact numeric candidates, including pending band gains, without a completed
    /// shared adjustment and reversal in the supplied model trial journals.
    /// This is a selection aid only. It does not authorize a trial.
    pub fn unverified_numeric_keys(&self, id: u32) -> Result<Vec<String>> {
        Ok(self.numeric_model_coverage(id)?.unverified_keys)
    }

    fn numeric_model_coverage(&self, id: u32) -> Result<Model> {
        let trial = self.trial(id)?;
        let scope = self.numeric_candidates(&trial)?;
        let pending = self.bypass_without_numeric(&trial);
        let mut model = Model {
            id,
            ..Default::default()
        };
        // Intersect the scalar trial with the session scope. The latter can
        // also contain verified switches, named choices and dependent knobs.
        for probe in trial.probes {
            let Some(scale) = scope.numeric.get(&probe.key) else {
                continue;
            };
            ensure!(
                scale.index == probe.index,
                "numeric address changed for QC model {id}"
            );
            if let Some(receipt) = self.1.get(&id) {
                for observations in [&receipt.defaults, &receipt.settings] {
                    ensure!(
                        observations
                            .get(&probe.key)
                            .is_none_or(|v| v["index"] == probe.index),
                        "numeric evidence address changed for QC model {id}"
                    );
                }
            }
            model.counts.numeric_controls += 1;
            if scale.pending_band_gain(id) {
                model.counts.pending_band_gains += 1;
            } else if scale.withheld(id, pending) {
                model.counts.pending_after_bypass += 1;
            }
            if scale.observed.is_some() {
                model.counts.measured_insertion_defaults += 1;
            } else {
                model.unmeasured_keys.push(probe.key.clone());
            }
            // Count only the replayed model receipt. A matching declaration,
            // a supported scene address or an offline rehearsal is insufficient.
            if scale.verified_edit {
                model.counts.adjusted_and_reversed += 1;
            } else {
                model.unverified_keys.push(probe.key.clone());
            }
            if self.scene_trial(id, probe.index) {
                model.scene_trial_keys.push(probe.key);
            }
        }
        model.unverified_keys.sort();
        model.unmeasured_keys.sort();
        model.scene_trial_keys.sort();
        model.counts.unverified_adjustments = model.unverified_keys.len();
        model.counts.scene_trials = model.scene_trial_keys.len();
        Ok(model)
    }
}

impl Report {
    pub(super) fn rehearsable_controls(&self) -> usize {
        self.totals.numeric_controls
            - self.totals.pending_band_gains
            - self.totals.pending_after_bypass
    }

    pub(super) fn record(&mut self, catalog: &Catalog, id: u32, session: &Value) -> Result<()> {
        let model = if let Some(expected) = session.get("shared_numeric") {
            let model = catalog.numeric_model_coverage(id)?;
            ensure!(
                *expected
                    == model.counts.numeric_controls
                        - model.counts.pending_band_gains
                        - model.counts.pending_after_bypass,
                "numeric coverage and discovery disagree for QC model {id}"
            );
            model
        } else {
            // A draft may include a cell outside the insertion profile.
            // Preserve that model without claiming any supported numeric keys.
            Model {
                id,
                ..Default::default()
            }
        };
        self.totals.numeric_controls += model.counts.numeric_controls;
        self.totals.pending_band_gains += model.counts.pending_band_gains;
        self.totals.pending_after_bypass += model.counts.pending_after_bypass;
        self.totals.measured_insertion_defaults += model.counts.measured_insertion_defaults;
        self.totals.adjusted_and_reversed += model.counts.adjusted_and_reversed;
        self.totals.unverified_adjustments += model.counts.unverified_adjustments;
        self.totals.scene_trials += model.counts.scene_trials;
        self.models.push(model);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::qc::source::repository::{
        Measurement,
        tests::{extended_catalog, scene_catalog, verification_catalog},
    };

    #[test]
    fn scene_support_and_replayed_scene_trials_are_distinct_from_shared_edits() -> Result<()> {
        let mut book = Catalog::from_target(&scene_catalog())?;
        let digest = book.target_sha()?;
        let device = crate::digest(b"synthetic scene test");
        assert_eq!(book.session_summary(10, true)?["scene_numeric"], 3);
        let start = book.regression(1, false)?;
        assert_eq!(start["numeric_coverage"]["scene_trials"], 0);
        for _ in 0..2 {
            book.record_scene_trial(&digest, &device, 10, 1)?;
        }
        let scene_only = book.regression(1, false)?;
        let coverage = &scene_only["numeric_coverage"];
        assert_eq!(coverage["scene_trials"], 1);
        assert_eq!(coverage["adjusted_and_reversed"], 0);
        assert_eq!(coverage["measured_insertion_defaults"], 0);
        assert_eq!(coverage["models"][0]["scene_trial_keys"], json!(["TONE"]));
        assert_eq!(
            book.unverified_numeric_keys(10)?,
            ["DISTORTION", "LEVEL", "TONE"]
        );

        for index in [0, 0, 2, 1] {
            let mut m = Measurement::default();
            for (i, key) in ["DISTORTION", "TONE", "LEVEL"].into_iter().enumerate() {
                m.defaults
                    .insert(key.into(), json!({"index":i,"insertion_normalized":0.5}));
                if i == index {
                    m.settings
                        .insert(key.into(), json!({"index":i,"tested_normalized":0.49}));
                }
            }
            book.add_observations(&digest, &device, [(10, m)].into())?;
            let result = book.regression(1, true)?;
            let coverage = &result["numeric_coverage"];
            assert_eq!(coverage["scene_trials"], 1);
            assert_eq!(coverage["measured_insertion_defaults"], 3);
            assert_eq!(coverage["numeric_controls"], 3);
            let keys = book.unverified_numeric_keys(10)?;
            assert_eq!(coverage["unverified_adjustments"], keys.len());
            assert_eq!(coverage["adjusted_and_reversed"], 3 - keys.len());
            assert_eq!(coverage["models"][0]["unverified_keys"], json!(keys));
            if index == 0 {
                assert_eq!(keys, ["LEVEL", "TONE"]);
            }
            assert!(!result.to_string().contains(&device));
            assert!(!result.to_string().contains("tested_normalized"));
        }
        assert!(book.unverified_numeric_keys(10)?.is_empty());
        Ok(())
    }

    #[test]
    fn switches_and_gated_numbers_do_not_inflate_shared_numeric_coverage() -> Result<()> {
        let mut book = Catalog::from_target(&extended_catalog())?;
        let settings = book
            .trial_for_schema(37, 6)?
            .probes
            .into_iter()
            .map(|p| {
                (
                    p.key.clone(),
                    json!({
                        "index":p.index, "tested_display":p.tested_value(),
                        "tested_normalized":p.target, "insertion_normalized":p.expected
                    }),
                )
            })
            .collect();
        let m = Measurement {
            settings,
            ..Default::default()
        };
        book.add_observations(
            &book.target_sha()?,
            &crate::digest(b"synthetic"),
            [(37, m)].into(),
        )?;
        assert_eq!(book.session_summary(37, true)?["shared_extended"], 3);
        let result = book.regression(1, false)?;
        assert_eq!(result["numeric_coverage"]["numeric_controls"], 0);
        assert_eq!(result["numeric_coverage"]["adjusted_and_reversed"], 0);
        assert!(book.unverified_numeric_keys(37)?.is_empty());
        Ok(())
    }

    #[test]
    fn a_receipt_for_another_address_cannot_remove_a_pending_key() -> Result<()> {
        for (observed, adjusted) in [(1, 0), (0, 1)] {
            let mut book = Catalog::from_target(&verification_catalog())?;
            let m = Measurement {
                defaults: [(
                    "Level (dB)".into(),
                    json!({"index":observed,"insertion_normalized":0.25}),
                )]
                .into(),
                settings: [("Level (dB)".into(), json!({"index":adjusted}))].into(),
                ..Default::default()
            };
            book.add_observations(
                &book.target_sha()?,
                &crate::digest(b"synthetic"),
                [(37, m)].into(),
            )?;
            assert!(book.unverified_numeric_keys(37).is_err());
            assert!(book.regression(2, false).is_err());
        }
        Ok(())
    }
}
