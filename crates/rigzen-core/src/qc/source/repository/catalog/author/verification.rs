//! Candidate selection for isolated hardware measurements. Use only the
//! effective declaration of the model returned by this unit. No raw target,
//! parameter index, arbitrary value or encoder can be supplied by the caller.
use super::super::domain::Curve;
use super::*;

#[derive(Clone, PartialEq, Serialize)]
pub(in crate::qc) struct Gate {
    pub index: usize,
    pub key: String,
    pub initial: f32,
    pub required: f32,
}

#[derive(Serialize)]
pub(crate) struct Probe {
    pub index: usize,
    pub key: String,
    pub unit: String,
    pub declared: f64,
    pub expected: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measured_start: Option<f32>,
    pub display: f64,
    pub target: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) extended: Option<super::extended::Extended>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::qc) gate: Option<Gate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::qc) second_gate: Option<Gate>,
}
#[derive(Serialize)]
pub(crate) struct Trial {
    pub id: u32,
    pub name: String,
    pub count: usize,
    pub plugin: bool,
    pub probes: Vec<Probe>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub bypass_test: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(in crate::qc) hidden_room: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bypass: Option<bool>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(in crate::qc) assets: Vec<crate::qc::assets::Selection>,
}

impl Trial {
    // The assignment address follows the complete native parameter list,
    // including its extra trailer. The trailer itself is never a control.
    // Registered blocks use only their independently reviewed scene address.
    pub(crate) fn bypass_index(&self) -> Result<usize> {
        ensure!(
            models::model(self.id).is_none() && (1..127).contains(&self.count),
            "unsupported QC scene bypass address"
        );
        Ok(self.count + 1)
    }

    /// For an otherwise registered block, admit the adjacent address
    /// only via the two separately checked catalog trials. This does not
    /// change the registry's standalone or existing-preset permissions.
    pub(in crate::qc) fn measured_bypass_index(&self) -> Result<usize> {
        let Some(model) = models::model(self.id) else {
            return self.bypass_index();
        };
        ensure!(
            model.bypass_index.is_none()
                && model.role == Role::Cell
                && model.readback.as_ref().is_some_and(|r| r.insert)
                && (1..127).contains(&self.count)
                && models::fields(self.id).is_some_and(|fields| fields.len() == self.count),
            "unexpected registered QC bypass layout"
        );
        Ok(self.count + 1)
    }
}

impl Catalog {
    /// Bind exact musical values only for the same shared, continuous fields
    /// eligible for isolated probes. Never accept raw positions from YAML.
    pub(crate) fn requested_trial(
        &self,
        id: u32,
        settings: &BTreeMap<String, Value>,
        bypass: Option<bool>,
    ) -> Result<Trial> {
        let mut trial = self.trial(id)?;
        ensure!(
            bypass.is_none()
                || trial.bypass_test
                || (id != 27000 && self.1.get(&id).is_some_and(|m| m.bypass)),
            "shared bypass needs a verified reversal for numeric models"
        );
        ensure!(
            settings.is_empty() || !self.bypass_without_numeric(&trial),
            "QC model {id} requires numeric trial evidence beyond a bypass trial"
        );
        trial.bypass = bypass;
        trial.bypass_test = false;
        trial.probes.retain(|p| settings.contains_key(&p.key));
        ensure!(
            trial.probes.len() == settings.len(),
            "QC model {id} needs a setting outside the isolated numeric test scope"
        );
        let params = self.0.definitions.layout(id, &mut vec![])?;
        for p in &mut trial.probes {
            p.measured_start = self
                .1
                .get(&id)
                .and_then(|m| m.defaults.get(&p.key))
                .and_then(|d| d["insertion_normalized"].as_f64())
                .map(|n| n as f32);
            let value = &settings[&p.key];
            let domain = eq::numeric_domain(id, p.index, params[p.index])
                .context("missing QC control domain")?;
            p.display = value
                .as_f64()
                .context("expected a shared numeric QC value")?;
            p.target = domain
                .validate(value)?
                .context("expected a continuous QC position")? as f32;
            if let Some(range) = models::control(id, p.index).and_then(|c| c.range()) {
                let reviewed = range
                    .normalize(p.display)
                    .context("invalid registered setting")? as f32;
                ensure!(
                    p.target.to_bits() == reviewed.to_bits(),
                    "QC setting conflicts with registry"
                );
            }
        }
        Ok(trial)
    }

    pub(crate) fn native_parameter_count(&self, id: u32) -> Result<usize> {
        ensure!(self.0.firmware == COROS, "unsupported QC catalog firmware");
        Ok(self.0.definitions.layout(id, &mut vec![])?.len() + 1)
    }

    pub(in crate::qc) fn bind_assets(&self, trial: &mut Trial, names: &[String]) -> Result<usize> {
        if names.is_empty() {
            return Ok(0);
        }
        let library = self
            .library()
            .context("supply --library from qc-catalog assets to verify file selectors")?;
        let params = self.0.definitions.layout(trial.id, &mut vec![])?;
        trial.assets = library.resolve(trial.id, names)?;
        for f in trial.assets.iter().flat_map(|a| a.fields()) {
            let p = params.get(f.index).context("missing QC asset selector")?;
            ensure!(
                p.kind == "string"
                    && matches!(
                        (trial.id, f.index, p.name.as_str()),
                        (14000 | 14001, 5, "file_name")
                            | (29001..=29008, 2 | 10, "IR PATH")
                            | (29001..=29008, 22 | 23, "IR NAME")
                    ),
                "unknown QC loader layout"
            );
        }
        Ok(trial.assets.len())
    }

    // A registered block without a scene address can still exercise the
    // shared grid flag. Require a reviewed insertion and a shared readback
    // on an address that is also eligible for this catalog's numeric trial.
    pub(crate) fn ordinary_bypass_trial(&self, id: u32) -> Result<Trial> {
        let spec = self.spec(id)?;
        let mut trial = self.trial_for_schema(id, 4)?;
        let reviewed = models::model(id)
            .filter(|m| m.bypass_index.is_none())
            .and_then(|m| m.readback.as_ref())
            .is_some_and(|r| r.insert && trial.probes.iter().any(|p| r.shared.contains(&p.index)));
        ensure!(
            (spec.generated() || reviewed)
                && spec.assets.is_none()
                && !matches!(spec.category, 13 | 14 | 27 | 29)
                && !matches!(id, 13000..=13008 | 14000 | 14001 | 27000 | 29001..=29008)
                && !trial.probes.is_empty(),
            "choose an ordinary numeric QC model eligible for shared bypass verification"
        );
        trial.probes.clear();
        trial.bypass_test = true;
        Ok(trial)
    }

    pub(crate) fn trial(&self, id: u32) -> Result<Trial> {
        self.trial_for_schema(id, 8)
    }

    pub(crate) fn trial_for_schema(&self, id: u32, version: u8) -> Result<Trial> {
        if version == 6 {
            return self.gated_trial(id);
        }
        if version == 5 {
            return self.extended_trial(id);
        }
        ensure!(matches!(version, 1..=4 | 8), "unsupported QC trial version");
        let spec = self.spec(id)?;
        let special = version >= 3
            && matches!(
                (spec.category, id),
                (13, 13000..=13008) | (14, 14000 | 14001) | (27, 27000) | (29, 29001..=29008)
            );
        ensure!(
            spec.role == Role::Cell
                && (special || RULES.ordinary_categories.contains(&spec.category)),
            "model {id} requires external routing, a transport or an asset"
        );
        let index = &self.0.definitions;
        let params = index.layout(id, &mut vec![])?;
        ensure!(
            (1..128).contains(&params.len()),
            "unsupported parameter count"
        );
        let mut probes = vec![];
        for (i, p) in params.iter().enumerate() {
            if Self::coupled_settings(id, i).is_some() {
                continue;
            }
            // v3 is retained only to validate archived trials. Looper X
            // ignored bypass. Use continuous level and threshold controls
            // only. No transport, recording mode, routing or clock.
            if spec.category == 27
                && !matches!(
                    (version, i, p.name.as_str()),
                    (3, 10, "HIGH PASS")
                        | (3, 11, "LOW PASS")
                        | (4 | 8, 8, "PLAYBACK LEVEL")
                        | (4 | 8, 9, "OVERDUB LEVEL")
                        | (4 | 8, 12, "THRESHOLD")
                )
            {
                continue;
            }
            if !matches!(p.kind.as_str(), "float" | "fader")
                || ["toggleOn", "toggleOff", "toggleStep"]
                    .iter()
                    .any(|&k| p.fields.contains_key(k))
            {
                continue;
            }
            // Preserve the original addresses and order of v1–v4 receipts.
            if version < 8 && eq::band_gain(id, i) {
                continue;
            }
            let Some(domain) = eq::numeric_domain(id, i, p) else {
                continue;
            };
            let Domain::Continuous {
                min,
                max,
                integer,
                unit,
                increment,
                curve: Curve::Power { .. },
                ..
            } = domain
            else {
                continue;
            };
            let key = if let Some(fields) = &spec.fields {
                let Some(f) = fields.iter().find(|f| {
                    f.index == i
                        && f.requires.is_none()
                        && f.requires_all.is_empty()
                        && f.draft_only.is_none()
                }) else {
                    continue;
                };
                f.key.clone()
            } else {
                let Some(c) = models::control(id, i) else {
                    continue;
                };
                // A new insertion on a disconnected test grid is a build.
                // v1 also required general shared editing, a separate scope
                // still required by qc-edit on an existing user preset.
                if !c.build
                    || c.condition.is_some()
                    || c.range().is_none()
                    || (version == 1 && !c.live(false))
                {
                    continue;
                }
                crate::qc::source::author::setting_key(id, i)
            };
            let Some(declared) = p
                .default
                .as_deref()
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|v| v.is_finite())
            else {
                continue;
            };
            let Ok(Some(origin)) = domain.validate(&json!(declared)) else {
                continue;
            };
            // A small reversible adjustment. Prefer reducing the display
            // setting, including levels. Do not drive either endpoint.
            let delta = increment.unwrap_or(if integer { 1.0 } else { (max - min) / 100. });
            let display = if declared - delta > min {
                declared - delta
            } else {
                declared + delta
            };
            if !display.is_finite() || display <= min || display >= max {
                continue;
            }
            let Ok(Some(to)) = domain.validate(&json!(display)) else {
                continue;
            };
            let (expected, target) = (origin as f32, to as f32);
            if version >= 2
                && let Some(range) = models::control(id, i).and_then(|c| c.range())
            {
                // Both encoders must agree exactly, including the small
                // adjustment and the original normalized declaration.
                let reviewed = |v| range.normalize(v).map(|x| (x as f32).to_bits());
                if reviewed(declared) != Some(expected.to_bits())
                    || reviewed(display) != Some(target.to_bits())
                {
                    continue;
                }
            }
            if expected == target || !(0.0..1.).contains(&target) || target == 0. {
                continue;
            }
            probes.push(Probe {
                extended: None,
                gate: None,
                second_gate: None,
                index: i,
                key,
                unit: unit.to_owned(),
                declared,
                expected,
                measured_start: None,
                display,
                target,
            });
        }
        Ok(Trial {
            assets: vec![],
            hidden_room: false,
            id,
            name: spec.name.to_owned(),
            count: params.len(),
            plugin: !spec.plugins.is_empty(),
            bypass_test: version >= 2
                && spec.generated()
                && probes.is_empty()
                && (version < 4 || id != 27000),
            bypass: None,
            probes,
        })
    }

    pub(crate) fn grid_candidates(&self) -> Vec<u32> {
        self.0
            .definitions
            .models
            .keys()
            .copied()
            .filter(|&id| self.trial_for_schema(id, 2).is_ok())
            .collect()
    }
}
