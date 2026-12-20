//! Additional scalar trials are opt-in. A declared choice is not itself
//! authority to write a live setting. The caller must first observe a
//! reversible test on this model and device, including the insertion value.
use super::super::domain::Curve;
use super::{verification::Probe, *};
#[cfg(test)]
mod tests;

#[derive(Clone, PartialEq, Serialize)]
pub(super) struct Extended {
    pub labels: Vec<Value>,
    pub mode: Option<String>,
    pub from: Value,
    pub to: Value,
}

impl Extended {
    pub fn decode(&self, raw: f32) -> Option<Value> {
        let last = (self.labels.len().checked_sub(1)?) as f32;
        let step = (raw * last).round();
        ((step / last).to_bits() == raw.to_bits())
            .then(|| self.labels.get(step as usize).cloned())?
    }

    pub fn encode(&self, value: &Value) -> Result<f32> {
        let index = self
            .labels
            .iter()
            .position(|v| v == value)
            .context("use a boolean or an exact QC choice label")?;
        Ok(index as f32 / (self.labels.len() - 1) as f32)
    }
}

impl Probe {
    pub(super) fn choice(
        index: usize,
        key: String,
        labels: Vec<Value>,
        mode: Option<String>,
        declared: f64,
        base: i32,
    ) -> Option<Self> {
        let ordinal = declared - f64::from(base);
        if labels.len() < 2
            || !ordinal.is_finite()
            || ordinal.fract() != 0.
            || ordinal < 0.
            || ordinal >= labels.len() as f64
        {
            return None;
        }
        let source = ordinal as usize;
        let target = if source == 0 { 1 } else { source - 1 };
        let last = (labels.len() - 1) as f32;
        let from = labels[source].clone();
        let to = labels[target].clone();
        Some(Self {
            gate: None,
            index,
            key,
            unit: if from.is_boolean() {
                "switch"
            } else {
                "choice"
            }
            .into(),
            declared,
            display: f64::from(base) + target as f64,
            expected: source as f32 / last,
            measured_start: None,
            target: target as f32 / last,
            extended: Some(Extended {
                labels,
                mode,
                from,
                to,
            }),
        })
    }

    pub(crate) fn matches_insertion(&self, raw: f32) -> bool {
        if let Some(extra) = &self.extended
            && !extra.labels.is_empty()
        {
            return raw.to_bits() == self.expected.to_bits();
        }
        (raw - self.expected).abs() <= 0.000002
    }

    pub(crate) fn tested_value(&self) -> Value {
        self.extended
            .as_ref()
            .map_or_else(|| json!(self.display), |e| e.to.clone())
    }
}

impl Catalog {
    pub(super) fn gated_trial(&self, id: u32) -> Result<Trial> {
        let mut trial = self.extended_trial(id)?;
        let spec = self.spec(id)?;
        let gates: BTreeMap<_, _> = trial
            .probes
            .iter()
            .filter_map(|p| {
                p.extended
                    .as_ref()
                    .filter(|e| e.mode.is_none() && e.labels.len() == 2)
                    .map(|e| (p.key.clone(), (p.index, p.expected, e.clone())))
            })
            .collect();
        for p in &mut trial.probes {
            let Some(key) = p.extended.as_ref().and_then(|e| e.mode.as_ref()) else {
                continue;
            };
            let (index, initial, domain) =
                gates.get(key).context("missing eligible QC mode switch")?;
            let req = spec
                .fields
                .as_ref()
                .and_then(|fields| fields.iter().find(|f| f.index == p.index))
                .and_then(|f| f.requires.as_ref())
                .context("missing QC switch dependency")?;
            ensure!(req.control == *key, "QC switch address changed");
            p.gate = Some(verification::Gate {
                index: *index,
                key: key.clone(),
                initial: *initial,
                required: domain.encode(&req.value)?,
            });
        }
        Ok(trial)
    }

    pub(super) fn extended_trial(&self, id: u32) -> Result<Trial> {
        let mut trial = self.trial(id)?;
        trial.bypass_test = false;
        let spec = self.spec(id)?;
        let params = self.0.definitions.layout(id, &mut vec![])?;
        let mut probes = vec![];
        // No transports, external routes, asset loaders, or action buttons.
        if !matches!(spec.category, 13 | 14 | 27 | 29) {
            for (index, p) in params.into_iter().enumerate() {
                if Self::coupled_settings(id, index).is_some()
                    || trial.probes.iter().any(|existing| existing.index == index)
                {
                    continue;
                }
                let Some(domain) = Domain::parse(p) else {
                    continue;
                };
                let (key, mode) = if let Some(fields) = &spec.fields {
                    let Some(f) = fields
                        .iter()
                        .find(|f| f.index == index && f.draft_only.is_none())
                    else {
                        continue;
                    };
                    (
                        f.key.clone(),
                        f.requires.as_ref().map(|r| r.control.clone()),
                    )
                } else {
                    // The registered path has its own protected selectors.
                    // Only reviewed, buildable shared switches qualify here.
                    let Some(c) = models::control(id, index) else {
                        continue;
                    };
                    if !c.build
                        || c.condition.is_some()
                        || !(c.switch_edit(false) || c.tone_gate)
                        || !matches!(domain, Domain::Switch)
                        || !matches!(c.domain, models::Domain::Switch { .. })
                    {
                        continue;
                    }
                    (crate::qc::source::author::setting_key(id, index), None)
                };
                let Some(declared) = p
                    .default
                    .as_deref()
                    .and_then(|v| v.parse::<f64>().ok())
                    .filter(|v| v.is_finite())
                else {
                    continue;
                };
                let (labels, base) = match &domain {
                    Domain::Switch => (vec![json!(false), json!(true)], 0),
                    Domain::Choice { choices, base } => {
                        (choices.iter().map(|v| json!(v)).collect(), *base)
                    }
                    Domain::Continuous {
                        min,
                        max,
                        integer,
                        unit,
                        curve: Curve::Power { .. },
                        ..
                    } if mode.is_some() && matches!(p.kind.as_str(), "float" | "fader") => {
                        let delta = if *integer { 1. } else { (max - min) / 100. };
                        let display = if declared - delta > *min {
                            declared - delta
                        } else {
                            declared + delta
                        };
                        if display <= *min || display >= *max {
                            continue;
                        }
                        let (Ok(Some(raw)), Ok(Some(to))) = (
                            domain.validate(&json!(declared)),
                            domain.validate(&json!(display)),
                        ) else {
                            continue;
                        };
                        if raw as f32 != to as f32 {
                            probes.push(Probe {
                                gate: None,
                                index,
                                key,
                                unit: unit.to_string(),
                                declared,
                                display,
                                expected: raw as f32,
                                measured_start: None,
                                target: to as f32,
                                extended: Some(Extended {
                                    labels: vec![],
                                    mode,
                                    from: json!(declared),
                                    to: json!(display),
                                }),
                            });
                        }
                        continue;
                    }
                    _ => continue,
                };
                if let Some(choice) = Probe::choice(index, key, labels, mode, declared, base) {
                    probes.push(choice);
                }
            }
        }
        let modes: BTreeSet<_> = probes
            .iter()
            .filter(|p| p.extended.as_ref().unwrap().mode.is_none())
            .map(|p| p.key.clone())
            .collect();
        probes.retain(|p| {
            p.extended
                .as_ref()
                .unwrap()
                .mode
                .as_ref()
                .is_none_or(|key| modes.contains(key))
        });
        // Exercise mode switches before the settings they expose.
        probes.sort_by_key(|p| p.extended.as_ref().unwrap().mode.is_some());
        trial.probes = probes;
        Ok(trial)
    }

    /// Scene assignments for new switches must not turn a shared mode
    /// into an implicit per-scene dependency. Check hidden parameters too.
    pub(in crate::qc) fn standalone_switches(&self, id: u32) -> Result<Vec<Probe>> {
        let params = self.0.definitions.layout(id, &mut vec![])?;
        let mut gates = BTreeSet::new();
        for p in &params {
            for key in ["toggleOn", "toggleOff"] {
                if let Some(indices) = p.fields.get(key) {
                    for raw in indices.split(',') {
                        let Ok(index) = raw.parse::<usize>() else {
                            return Ok(vec![]);
                        };
                        gates.insert(index);
                    }
                }
            }
        }
        let mut trial = self.extended_trial(id)?;
        trial.probes.retain(|p| {
            !gates.contains(&p.index)
                && p.gate.is_none()
                && !params[p.index].fields.contains_key("linkedSceneMode")
                && p.extended.as_ref().is_some_and(|e| {
                    e.mode.is_none() && e.labels == [Value::Bool(false), Value::Bool(true)]
                })
        });
        Ok(trial.probes)
    }

    pub(in crate::qc) fn extended_candidates(&self) -> Vec<u32> {
        self.0
            .definitions
            .models
            .keys()
            .copied()
            .filter(|&id| self.extended_trial(id).is_ok_and(|t| !t.probes.is_empty()))
            .collect()
    }
}
