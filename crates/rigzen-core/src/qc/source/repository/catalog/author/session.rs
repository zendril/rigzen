//! Narrow shared controls available to a new catalog tone on a verified
//! blank. A declaration or an isolated probe cannot mint a write permit.
use super::super::domain::Curve;
use super::*;
mod dependent;
mod hidden;
mod measured;
mod parent;
mod polarity;
mod shared;
mod sync;
mod sync_group;

#[derive(Serialize, PartialEq)]
pub(in crate::qc) struct Scale {
    pub index: usize,
    pub unit: String,
    pub observed: Option<f32>,
    pub declared: f32,
    pub verified_edit: bool,
    #[serde(skip)]
    switch_trial: bool,
    // Preserve the original serialized key for existing session approvals.
    #[serde(rename = "effect_pair", skip_serializing_if = "Option::is_none")]
    measured_pair: Option<[f32; 2]>,
    // A measured scene pair never narrows the independent shared menu.
    #[serde(skip_serializing_if = "Option::is_none")]
    scene_choices: Option<[Value; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    extended: Option<extended::Extended>,
    // Derived from the pinned trial. Keep both shared prerequisites.
    #[serde(skip)]
    gate: Option<verification::Gate>,
    #[serde(skip)]
    second_gate: Option<verification::Gate>,
    min: f64,
    max: f64,
    integer: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    increment: Option<f64>,
    skew: f64,
}

impl Scale {
    /// Only a direct numeric field that passed its own same-unit trial.
    /// Hidden, mode-dependent and inferred controls remain opaque.
    pub(in crate::qc) fn measured_numeric(&self) -> bool {
        self.verified_edit
            && self.observed.is_some()
            && self.extended.is_none()
            && self.gate.is_none()
            && self.second_gate.is_none()
    }

    pub(super) fn withheld(&self, id: u32, pending: bool) -> bool {
        self.pending_band_gain(id) || (pending && self.extended.is_none())
    }

    pub(super) fn pending_band_gain(&self, id: u32) -> bool {
        eq::band_gain(id, self.index) && self.observed.is_some() && !self.verified_edit
    }

    /// A shared switch trial and a registered or measured scene address
    /// are both required. A two-position selector is insufficient.
    pub(in crate::qc) fn scene_switch(&self, id: u32) -> bool {
        self.verified_edit
            && self.gate.is_none()
            && self.observed.is_some_and(|v| {
                v.to_bits() == self.declared.to_bits()
                    && (v.to_bits() == 0 || v.to_bits() == 1f32.to_bits())
            })
            && self.extended.as_ref().is_some_and(|e| {
                e.mode.is_none() && e.labels == [Value::Bool(false), Value::Bool(true)]
            })
            && (models::scene_switch(id, self.index) || self.switch_trial)
    }

    pub(in crate::qc) fn scene_switch_value(&self, id: u32, value: &Value) -> Result<f32> {
        ensure!(
            !self.measured_scene_pair() && (self.scene_switch(id) || self.scene_choice()),
            "unverified QC scene switch or choice"
        );
        let raw = self
            .extended
            .as_ref()
            .context("missing QC switch domain")?
            .encode(value)?;
        self.check_scene_step(raw)?;
        Ok(raw)
    }

    pub(in crate::qc) fn modes(&self) -> impl Iterator<Item = (&str, f32, f32)> {
        self.gate
            .iter()
            .chain(&self.second_gate)
            .map(|g| (g.key.as_str(), g.initial, g.required))
    }

    pub(in crate::qc) fn check_step(&self, raw: f32) -> Result<()> {
        if let Some(extra) = &self.extended
            && !extra.labels.is_empty()
        {
            ensure!(
                !raw.is_sign_negative() && extra.decode(raw).is_some(),
                "QC switch or choice is between supported positions"
            );
        }
        Ok(())
    }

    pub(in crate::qc) fn value(&self, value: f32) -> Value {
        if let (Some([start, test]), Some(pair)) = (self.measured_pair, &self.extended) {
            return if value.to_bits() == start.to_bits() {
                pair.from.clone()
            } else if value.to_bits() == test.to_bits() {
                pair.to.clone()
            } else {
                Value::Null
            };
        }
        if let Some(extra) = &self.extended
            && !extra.labels.is_empty()
        {
            return extra.decode(value).unwrap_or(Value::Null);
        }
        json!(self.display(value))
    }

    /// Pick the same small display step as an isolated trial, relative to
    /// the measured value. Reject an undecodable starting position.
    pub(in crate::qc) fn measured_step(&self, raw: f32) -> Result<Value> {
        ensure!(
            self.extended.is_none(),
            "expected ordinary numeric QC control"
        );
        let from = self
            .display(raw)
            .context("unrepresentable measured QC position")?;
        let step = if let Some(increment) = self.increment {
            increment
        } else if self.integer {
            1.
        } else {
            (self.max - self.min) / 100.
        };
        let to = if from - step > self.min {
            from - step
        } else {
            from + step
        };
        ensure!(to > self.min && to < self.max, "no interior QC test value");
        Ok(json!(to))
    }

    /// A suggested manual adjustment must encode back to the same f32.
    /// Display rounding is never a change detector.
    pub(in crate::qc) fn display(&self, value: f32) -> Option<f64> {
        let x = self.min + f64::from(value).powf(1. / self.skew) * (self.max - self.min);
        let accepts = |n: f64| {
            (self.min..=self.max).contains(&n)
                && (!self.integer || n.fract() == 0.)
                && self
                    .increment
                    .is_none_or(|step| super::super::domain::on_step(n, step))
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
    #[serde(skip)]
    pub sync_children: Option<[String; 2]>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub sync_preserve: BTreeMap<usize, u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_preserve: Option<(String, BTreeMap<usize, u32>)>,
    // Preserve v23 session fingerprints when the second trial is absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alternate_preserve: Option<(String, BTreeMap<usize, u32>)>,
    pub bypass: bool,
    #[serde(skip)]
    pub inserted_bypassed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub generated_scene_bypass: Option<usize>,
    pub requires_trial: bool,
}

impl Catalog {
    // Measuring defaults during a menu trial keeps the ordinary keys in
    // numeric coverage. It does not authorize an ordinary working edit.
    fn needs_looper_numeric_trial(&self, id: u32) -> bool {
        id == looper::ID
            && self.1.get(&id).is_some_and(|m| {
                !m.settings.is_empty()
                    && m.settings.keys().all(|key| self.looper_menu_verified(key))
            })
    }

    pub(in crate::qc) fn bind_session_values(
        &self,
        all: &mut Trial,
        scope: &SessionControls,
        values: &BTreeMap<String, Value>,
    ) -> Result<()> {
        let id = all.id;
        all.hidden_room = self.room_verified(id);
        for key in values.keys() {
            ensure!(
                scope.numeric.contains_key(key),
                "unsupported catalog session control {id} {key}. {}",
                self.unsupported_control(id, key)
            );
        }
        let ordinary: BTreeMap<_, _> = values
            .iter()
            .filter(|(k, _)| scope.numeric[*k].extended.is_none())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        ensure!(
            ordinary.is_empty() || !self.needs_looper_numeric_trial(id),
            "Looper X numeric controls require separate numeric model trial evidence"
        );
        let requested = self.requested_trial(id, &ordinary, None)?;
        // Keep every eligible observed field for three-way comparison,
        // including settings not yet overridden by the definition.
        all.probes.retain(|p| scope.numeric.contains_key(&p.key));
        for p in &mut all.probes {
            p.measured_start = scope.numeric[&p.key].observed;
            if let Some(setting) = requested.probes.iter().find(|q| q.index == p.index) {
                p.target = setting.target;
                p.display = setting.display;
            }
        }
        if self.effects_verified(id) {
            for mut p in self.effect_probes(id)? {
                let scale = scope
                    .numeric
                    .get(&p.key)
                    .context("missing hidden QC setting scope")?;
                ensure!(
                    scale.measured_pair == Some([p.expected, p.target]),
                    "changed hidden QC setting scope"
                );
                if let Some(value) = values.get(&p.key)
                    && p.effect_default(value)?
                {
                    p.target = p.expected;
                    p.display = p.declared;
                }
                all.probes.push(p);
            }
        }
        if scope.numeric.values().any(|s| s.extended.is_some()) {
            let params = self.0.definitions.layout(id, &mut vec![])?;
            let rooms = self.spec(id)?.room;
            for mut p in self.session_extras(id, false)?.probes {
                let Some(scale) = scope.numeric.get(&p.key) else {
                    continue;
                };
                let extra = scale
                    .extended
                    .as_ref()
                    .context("duplicate extended QC control")?;
                p.measured_start = scale.observed;
                if let Some(value) = values.get(&p.key) {
                    if let Some(room) = rooms
                        .iter()
                        .find(|r| r.field.index == p.index && r.field.key == p.key)
                    {
                        room.accepts(value)?;
                        if value == &extra.from
                            || value
                                .as_f64()
                                .is_some_and(|n| Some(n) == extra.from.as_f64())
                        {
                            p.target = p.expected;
                            p.display = p.declared;
                        }
                        all.probes.push(p);
                        continue;
                    }
                    let domain = if let Some(d) = self.cabinet_domain(id, p.index, &p.key) {
                        if matches!(d, Domain::Continuous { .. }) {
                            cabinet::working_db(value)?;
                        }
                        Some(d)
                    } else if mic_bypass::KEYS.contains(&p.key.as_str())
                        && models::model(id).is_some_and(|m| m.tone_mic_menu)
                    {
                        // session_extras already checked both physical switches.
                        Some(Domain::Switch)
                    } else if id == looper::ID {
                        coupled::domain(27, p.index, params[p.index])
                    } else {
                        Domain::parse(params[p.index])
                    };
                    let position = domain.context("missing extended domain")?.validate(value)?;
                    if let Some(raw) = position {
                        p.target = raw as f32;
                        p.display = value.as_f64().context("expected QC number")?;
                    } else {
                        p.target = extra.encode(value)?;
                    }
                }
                all.probes.push(p);
            }
        }
        Ok(())
    }

    pub(in crate::qc) fn has_model_trials(&self) -> bool {
        !self.1.is_empty()
    }

    // A switch trial observes defaults but exercises no numeric key.
    // Keep the defaults for probe selection without promoting those keys.
    pub(super) fn bypass_without_numeric(&self, trial: &Trial) -> bool {
        self.1.get(&trial.id).is_some_and(|m| {
            (m.bypass
                || self.effects_verified(trial.id)
                || ((self.cabinet_verified(trial.id) || self.room_verified(trial.id))
                    && models::model(trial.id).is_none()))
                && !trial.probes.is_empty()
                && !trial.probes.iter().any(|p| m.settings.contains_key(&p.key))
        })
    }

    pub(in crate::qc) fn session_controls(&self, trial: &Trial) -> Result<SessionControls> {
        let mut controls = self.numeric_candidates(trial)?;
        // Pre-calibration journals can reveal neutral band defaults, but
        // only an exact shared edit and reversal grants working access.
        let pending = self.bypass_without_numeric(trial);
        controls
            .numeric
            .retain(|_, s| !s.withheld(trial.id, pending));
        if let Some(children) = &controls.sync_children {
            ensure!(
                controls
                    .numeric
                    .get("SYNC")
                    .is_some_and(|s| s.scene_switch(trial.id))
                    && children.iter().all(|key| controls
                        .numeric
                        .get(key)
                        .is_some_and(|s| s.verified_edit
                            && s.observed.is_some()
                            && s.modes().any(|(mode, _, _)| mode == "SYNC"))),
                "missing QC shared proof for scene SYNC"
            );
        }
        Ok(controls)
    }

    pub(in crate::qc) fn numeric_candidates(&self, trial: &Trial) -> Result<SessionControls> {
        let id = trial.id;
        let spec = self.spec(id)?;
        let generated = spec.generated();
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
                increment,
                curve: Curve::Power { skew },
                ..
            }) = eq::numeric_domain(id, p.index, params[p.index])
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
                extended: None,
                gate: None,
                second_gate: None,
                switch_trial: false,
                measured_pair: None,
                scene_choices: None,
                index: p.index,
                unit: p.unit.clone(),
                observed,
                declared: p.expected,
                verified_edit: evidence.is_some_and(|m| m.settings.contains_key(&p.key)),
                min,
                max,
                integer,
                increment,
                skew,
            };
            ensure!(
                numeric.insert(p.key.clone(), scale).is_none(),
                "duplicate QC setting name"
            );
        }
        if let Some(evidence) = evidence {
            for p in self.session_extras(id, true)?.probes {
                let Some(receipt) = evidence.settings.get(&p.key) else {
                    continue;
                };
                let extra = p.extended.context("missing QC test domain")?;
                if extra
                    .mode
                    .as_ref()
                    .is_some_and(|k| !numeric.contains_key(k))
                {
                    continue;
                }
                if let Some(gate) = &p.second_gate {
                    ensure!(
                        numeric.contains_key(&gate.key) && self.two_switch_verified(id, p.index),
                        "missing QC second prerequisite reversal"
                    );
                }
                let observed = receipt["insertion_normalized"]
                    .as_f64()
                    .context("missing extended default")? as f32;
                ensure!(
                    receipt["index"] == p.index
                        && (id != looper::ID || receipt["verified_menu"] == json!(extra.labels))
                        && receipt["tested_display"] == extra.to
                        && receipt["tested_normalized"]
                            .as_f64()
                            .is_some_and(|v| v as f32 == p.target)
                        && (extra.labels.is_empty()
                            || extra.decode(observed).as_ref() == Some(&extra.from)),
                    "wrong extended QC test"
                );
                let domain = self
                    .cabinet_domain(id, p.index, &p.key)
                    .or_else(|| Domain::parse(params[p.index]));
                let room = spec
                    .room
                    .iter()
                    .find(|r| r.field.index == p.index && r.field.key == p.key);
                let (min, max, integer, skew) =
                    match room.map(|r| &r.field.domain).or(domain.as_ref()) {
                        Some(Domain::Continuous {
                            min,
                            max,
                            integer,
                            curve: Curve::Power { skew },
                            ..
                        }) => (*min, *max, *integer, *skew),
                        _ => (0., 1., false, 1.),
                    };
                let scale = Scale {
                    index: p.index,
                    unit: p.unit,
                    observed: Some(observed),
                    declared: p.expected,
                    verified_edit: true,
                    min,
                    max,
                    integer,
                    increment: None,
                    skew,
                    measured_pair: (room.is_some() && spec.hidden_scenes)
                        .then_some([p.expected, p.target]),
                    scene_choices: self.scene_choices(id, p.index),
                    switch_trial: self.scene_trial(id, p.index)
                        && p.gate.as_ref().is_none_or(|gate| {
                            if p.second_gate.is_some() {
                                return self.two_switch_verified(id, p.index);
                            }
                            let pairs = if gate.initial.to_bits() == gate.required.to_bits() {
                                &self.8
                            } else {
                                &self.6.activated_pairs
                            };
                            pairs.contains_key(&(id, gate.index, p.index))
                        }),
                    extended: Some(extra),
                    gate: p.gate,
                    second_gate: p.second_gate,
                };
                ensure!(
                    numeric.insert(p.key, scale).is_none(),
                    "duplicate QC setting name"
                );
            }
        }
        if self.effects_verified(id) {
            let proof = evidence.context("missing hidden QC evidence")?;
            for p in self.effect_probes(id)? {
                let record = proof
                    .settings
                    .get(&p.key)
                    .context("missing hidden QC setting proof")?;
                ensure!(
                    record["index"] == p.index
                        && record["tested_display"] == p.tested_value()
                        && record["insertion_normalized"].as_f64().map(|v| v as f32)
                            == Some(p.expected)
                        && record["tested_normalized"].as_f64().map(|v| v as f32) == Some(p.target),
                    "inconsistent hidden QC control proof"
                );
                let scale = Scale {
                    index: p.index,
                    unit: p.unit,
                    observed: Some(p.expected),
                    declared: p.expected,
                    verified_edit: true,
                    switch_trial: spec.hidden_scenes,
                    measured_pair: Some([p.expected, p.target]),
                    scene_choices: None,
                    extended: p.extended,
                    gate: None,
                    second_gate: None,
                    min: 0.,
                    max: 1.,
                    integer: false,
                    increment: None,
                    skew: 1.,
                };
                ensure!(
                    numeric.insert(p.key, scale).is_none(),
                    "duplicate hidden QC control"
                );
            }
        }
        let bypass = id != 27000
            && (models::bypass(id).is_some() || evidence.map_or(trial.bypass_test, |m| m.bypass));
        Ok(SessionControls {
            sync_children: self.6.sync_children.get(&id).cloned(),
            sync_preserve: self.sync_preserved(id)?,
            parent_preserve: self.parent_preserved(id, false)?,
            alternate_preserve: self.parent_preserved(id, true)?,
            numeric,
            bypass,
            inserted_bypassed: self
                .6
                .initial_bypass
                .get(&id)
                .is_some_and(|states| states.contains(&true)),
            generated_scene_bypass: self
                .scene_bypass_index(id)
                .filter(|_| models::bypass(id).is_none()),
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
        let keys: Vec<_> = controls
            .numeric
            .iter()
            .filter_map(|(k, s)| s.extended.is_none().then_some(k))
            .collect();
        let extra: Vec<_> = controls
            .numeric
            .iter()
            .filter_map(|(k, s)| s.extended.is_some().then_some(k))
            .collect();
        let mut tests = self.session_extras(id, false)?;
        if self.effects_verified(id) {
            tests.probes.extend(self.effect_probes(id)?);
        }
        let needs_library = self.spec(id)?.assets.is_some() && self.library().is_none();
        let scene_bypass = controls.bypass && self.scene_bypass_index(id).is_some();
        let scene_switches: Vec<_> = controls
            .numeric
            .iter()
            .filter_map(|(key, scale)| scale.scene_switch(id).then_some(key))
            .collect();
        let scene_choices: Vec<_> = controls
            .numeric
            .iter()
            .filter_map(|(key, scale)| scale.scene_choice().then_some(key))
            .collect();
        let dependent: Vec<_> = controls
            .numeric
            .iter()
            .filter_map(|(key, scale)| scale.scene_dependent(&controls).then_some(key))
            .collect();
        let scene_keys: Vec<_> = controls
            .numeric
            .iter()
            .filter_map(|(key, scale)| {
                (models::control(id, scale.index)
                    .is_some_and(|c| c.build && c.condition.is_none() && c.range().is_some())
                    || (scale.measured_scene_pair() && !scale.scene_choice())
                    || scale.scene_mic_level(id)
                    || (scale.extended.is_none()
                        && scale.verified_edit
                        && self.scene_trial(id, scale.index)))
                .then_some(key)
            })
            .collect();
        let mut info = json!({
            "eligible":!controls.requires_trial && !needs_library && self.0.firmware_source != super::super::Origin::Declared,
            "requires_model_trial":controls.requires_trial, "requires_library":needs_library,
            "shared_numeric":keys.len(), "shared_bypass":controls.bypass,
            "shared_extended":extra.len(), "extended_candidates":if id == looper::ID { 0 } else { tests.probes.len() },
            "scenes":scene_bypass || !scene_keys.is_empty() || !scene_switches.is_empty() || !scene_choices.is_empty() || !dependent.is_empty(), "scene_bypass":scene_bypass,
            "scene_switches":scene_switches.len(), "scene_choices":scene_choices.len(),
            "scene_dependent":dependent.len(),
            "scene_numeric":scene_keys.len(),
            "requires_fresh_insertion":true, "working_only":true
        });
        if self.needs_looper_numeric_trial(id) || self.bypass_without_numeric(&trial) {
            info["requires_numeric_trial"] = true.into();
        }
        if detail {
            info["numeric_keys"] = json!(keys);
            let pending: Vec<_> = trial
                .probes
                .iter()
                .filter(|p| eq::band_gain(id, p.index) && !controls.numeric.contains_key(&p.key))
                .map(|p| &p.key)
                .collect();
            if !pending.is_empty() {
                info["pending_band_gain_keys"] = json!(pending);
            }
            info["extended_keys"] = json!(extra);
            info["extended_trials"] = json!(
                tests
                    .probes
                    .iter()
                    .map(|p| json!({
                        "key":p.key,"value":p.tested_value(),"unit":p.unit,
                        "verified_edit":controls.numeric.contains_key(&p.key)
                    }))
                    .collect::<Vec<_>>()
            );
            info["scene_numeric_keys"] = json!(scene_keys);
            info["scene_switch_keys"] = json!(scene_switches);
            if let Some(children) = &controls.sync_children {
                info["scene_sync"] = json!({"control":"SYNC","keep_shared_at_insertion":children});
            }
            if !controls.sync_preserve.is_empty() {
                let params = self.0.definitions.layout(id, &mut vec![])?;
                info["scene_sync"] = json!({"control":"SYNC","keep_shared_at_insertion":controls.sync_preserve.keys().map(|&i|&params[i].name).collect::<Vec<_>>(),"child_edits":false});
            }
            if controls.parents().next().is_some() {
                let params = self.0.definitions.layout(id, &mut vec![])?;
                let parents: Vec<_> = controls.parents().map(|(key, children)| json!({"control":key,
                    "keep_shared_at_insertion":children.keys().map(|&i| &params[i].name).collect::<Vec<_>>(),
                    "child_edits":false})).collect();
                info["scene_parent_switch"] = parents[0].clone();
                if parents.len() > 1 {
                    info["scene_parent_switches"] = json!(parents);
                }
            }
            info["scene_choice_keys"] = json!(scene_choices);
            info["scene_dependent_keys"] = json!(dependent);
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
        ensure!(
            self.6
                .initial_bypass
                .get(&id)
                .is_none_or(|states| states.len() == 1),
            "QC model {id} has inconsistent insertion bypass states"
        );
        Ok(
            json!({"control":"bypass","value":!controls.inserted_bypassed,"unit":null,
            "required_assets":assets,"verified_edit":tested,"observed_default":tested}),
        )
    }
}
