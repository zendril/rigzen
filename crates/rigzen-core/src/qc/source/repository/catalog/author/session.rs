//! Narrow shared controls available to a new catalog tone on a verified
//! blank. A declaration or an isolated probe cannot mint a write permit.
use super::super::domain::Curve;
use super::*;

#[derive(Serialize, PartialEq)]
pub(in crate::qc) struct Scale {
    pub index: usize,
    pub unit: String,
    pub observed: Option<f32>,
    pub declared: f32,
    pub verified_edit: bool,
    min: f64,
    max: f64,
    integer: bool,
    skew: f64,
}

impl Scale {
    /// A suggested manual adjustment must encode back to the same f32.
    /// Display rounding is never a change detector.
    pub(in crate::qc) fn display(&self, value: f32) -> Option<f64> {
        let x = self.min + f64::from(value).powf(1. / self.skew) * (self.max - self.min);
        let accepts = |n: f64| {
            (self.min..=self.max).contains(&n)
                && (!self.integer || n.fract() == 0.)
                && ((((n - self.min) / (self.max - self.min)).powf(self.skew)) as f32).to_bits()
                    == value.to_bits()
        };
        (0..=10)
            .map(|digits| {
                let factor = 10f64.powi(digits);
                (x * factor).round() / factor
            })
            .chain([x])
            .find(|&n| accepts(n))
    }
}

#[derive(Serialize, PartialEq)]
pub(in crate::qc) struct SessionControls {
    pub numeric: BTreeMap<String, Scale>,
    pub bypass: bool,
    pub requires_trial: bool,
}

impl Catalog {
    pub(in crate::qc) fn has_model_trials(&self) -> bool {
        !self.1.is_empty()
    }

    pub(in crate::qc) fn session_controls(&self, trial: &Trial) -> Result<SessionControls> {
        let id = trial.id;
        let generated = self.spec(id)?.generated();
        let evidence = self.1.get(&id);
        let requires_trial =
            generated && evidence.is_none_or(|m| !m.bypass && m.settings.is_empty());
        let params = self.0.definitions.layout(id, &mut vec![])?;
        let mut numeric = BTreeMap::new();
        for p in &trial.probes {
            let Some(Domain::Continuous {
                min,
                max,
                integer,
                curve: Curve::Power { skew },
                ..
            }) = Domain::parse(params[p.index])
            else {
                anyhow::bail!("unexpected QC numeric control domain")
            };
            let observed = evidence
                .and_then(|m| m.defaults.get(&p.key))
                .and_then(|row| row["insertion_normalized"].as_f64())
                .map(|n| n as f32);
            if generated && evidence.is_some() && observed.is_none() {
                continue;
            }
            let scale = Scale {
                index: p.index,
                unit: p.unit.clone(),
                observed,
                declared: p.expected,
                verified_edit: evidence.is_some_and(|m| m.settings.contains_key(&p.key)),
                min,
                max,
                integer,
                skew,
            };
            ensure!(
                numeric.insert(p.key.clone(), scale).is_none(),
                "duplicate QC setting name"
            );
        }
        let bypass = id != 27000
            && (models::bypass(id).is_some()
                || (trial.bypass_test && evidence.is_none_or(|m| m.bypass)));
        Ok(SessionControls {
            numeric,
            bypass,
            requires_trial,
        })
    }

    pub(super) fn session_summary(&self, id: u32, detail: bool) -> Result<Value> {
        let Ok(trial) = self.trial(id) else {
            return Ok(
                json!({"eligible":false,"reason":"outside the supported insertion profile"}),
            );
        };
        let controls = self.session_controls(&trial)?;
        let needs_library = self.spec(id)?.assets.is_some() && self.library().is_none();
        let mut info = json!({
            "eligible":!controls.requires_trial && !needs_library && self.0.firmware_source != super::super::Origin::Declared,
            "requires_model_trial":controls.requires_trial, "requires_library":needs_library,
            "shared_numeric":controls.numeric.len(), "shared_bypass":controls.bypass, "scenes":false,
            "requires_fresh_insertion":true, "working_only":true
        });
        if detail {
            info["numeric_keys"] = json!(controls.numeric.keys().collect::<Vec<_>>());
        }
        if info["eligible"] == true
            && let Ok(candidate) = self.candidate(&trial, &controls)
            && candidate["verified_edit"] == true
            && candidate["observed_default"] == true
        {
            info["session_candidate"] = candidate;
        }
        Ok(info)
    }

    /// A small reversible change for the offline regression matrix.
    /// A synthetic rehearsal never contributes to device evidence.
    pub fn session_candidate(&self, id: u32) -> Result<Value> {
        let trial = self.trial(id)?;
        let controls = self.session_controls(&trial)?;
        self.candidate(&trial, &controls)
    }

    fn candidate(&self, trial: &Trial, controls: &SessionControls) -> Result<Value> {
        let id = trial.id;
        let assets = self.spec(id)?.assets.map_or(0, |files| files.count);
        let candidate = trial
            .probes
            .iter()
            .filter_map(|p| {
                let scale = controls.numeric.get(&p.key)?;
                (scale.observed.unwrap_or(p.expected) != p.target).then_some((p, scale))
            })
            .max_by_key(|(_, s)| s.verified_edit);
        if let Some((p, scale)) = candidate {
            return Ok(json!({
                "control":p.key,"value":p.display,"unit":p.unit,"required_assets":assets,
                "verified_edit":scale.verified_edit,"observed_default":scale.observed.is_some()
            }));
        }
        ensure!(
            controls.bypass,
            "no eligible QC session change for model {id}"
        );
        let tested = self.1.get(&id).is_some_and(|m| m.bypass);
        Ok(json!({"control":"bypass","value":true,"unit":null,
            "required_assets":assets,"verified_edit":tested,"observed_default":tested}))
    }
}
