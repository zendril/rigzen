//! Scope for isolated scene trials derived from completed shared trials.
//! No shared-only receipt grants a scene address. Rebuild that scope on replay.
use super::*;
use crate::qc::source::repository::Parameter;

// Recognize only the complete reviewed pair of empty off-lists.
// The whole room section stays excluded from scene assignment.
pub(super) fn empty_room_levels(params: &[&Parameter]) -> Option<[usize; 2]> {
    let pair = RULES
        .cabinet
        .room_switches
        .iter()
        .find(|r| r.parameters == params.len())?
        .mic_only_scenes
        .as_ref()?;
    for (i, name) in pair.indices.into_iter().zip(pair.labels) {
        let level = params.get(i)?;
        if level.name != name
            || level.kind != pair.kind
            || level.replace.is_some()
            || level.default.as_deref() != Some(pair.default)
            || level.fields != pair.fields
        {
            return None;
        }
    }
    Some(pair.indices)
}

impl Catalog {
    /// A v11 trial pins both the exact channel indices and the measured
    /// level defaults. Never infer selectors, IR files or room settings
    /// from adjacent addresses. Confirm independence in both directions.
    pub(in crate::qc) fn cabinet_scene_probes(&self, trial: &mut Trial) -> Result<()> {
        let id = trial.id;
        ensure!(
            self.cabinet_verified(id) && trial.assets.is_empty(),
            "require a complete v11 cabinet trial without file selection"
        );
        let params = self.0.definitions.layout(id, &mut vec![])?;
        let mut linked = linked_scene_fields(&params)?;
        let empty = empty_room_levels(&params);
        for (row, param) in params.iter().enumerate() {
            ensure!(
                !param.fields.contains_key("toggleStep")
                    || param.fields.contains_key("toggleOn")
                    || param.fields.contains_key("toggleOff"),
                "missing QC cabinet dependency"
            );
            for key in ["toggleOn", "toggleOff"] {
                if let Some(list) = param.fields.get(key) {
                    if key == "toggleOff" && empty.is_some_and(|indices| indices.contains(&row)) {
                        continue;
                    }
                    for token in list.split(',') {
                        let index = token
                            .parse::<usize>()
                            .context("invalid QC cabinet dependency")?;
                        ensure!(
                            index < params.len() && token == index.to_string(),
                            "ambiguous QC cabinet dependency"
                        );
                        linked.insert(index);
                    }
                }
            }
        }
        let scope = self.session_controls(trial)?;
        let mut selected = vec![];
        for p in self.cabinet_trial(id)?.probes {
            let field = params[p.index];
            let mic = RULES.cabinet.mic_bypass_indices.contains(&p.index)
                || RULES.cabinet.mic_level_indices.contains(&p.index);
            if (empty.is_some() && !mic)
                || linked.contains(&p.index)
                || ["hidden", "dynamic", "toggleOn", "toggleOff", "toggleStep"]
                    .iter()
                    .any(|&k| field.fields.contains_key(k))
            {
                continue;
            }
            let scale = scope
                .numeric
                .get(&p.key)
                .context("unverified QC cabinet scene control")?;
            ensure!(
                p.gate.is_none()
                    && p.extended.as_ref().is_some_and(|e| e.mode.is_none())
                    && scale.index == p.index
                    && scale.verified_edit
                    && scale.extended == p.extended
                    && scale.observed.is_some()
                    && scale.observed.map(f32::to_bits) == p.measured_start.map(f32::to_bits)
                    && scale.observed != Some(p.target),
                "QC cabinet trial step differs for {id} {}",
                p.key
            );
            selected.push(p);
        }
        ensure!(!selected.is_empty(), "no independent v11 cabinet settings");
        trial.probes = selected;
        Ok(())
    }

    pub(in crate::qc) fn shared_scene_probes(&self, trial: &mut Trial) -> Result<()> {
        let id = trial.id;
        let spec = self.spec(id)?;
        ensure!(
            !matches!(spec.category, 13 | 27) && !matches!(id, 13000..=13008 | 27000),
            "routing and transport blocks need dedicated scene checks"
        );
        let params = self.0.definitions.layout(id, &mut vec![])?;
        let linked = linked_scene_fields(&params)?;
        if spec.assets.is_some() {
            ensure!(
                matches!(
                    (spec.category, id),
                    (14, 14000 | 14001) | (29, 29001..=29008)
                ) && trial.assets.is_empty(),
                "unsupported QC loader scene scope"
            );
            // Only static numeric addresses tested on this empty loader.
            // No file binding, name, path or linked selector assignment.
            self.measured_scene_probes(trial)?;
            ensure!(
                trial.probes.iter().all(|p| !linked.contains(&p.index)
                    && params[p.index].kind == "float"
                    && p.gate.is_none()
                    && p.extended.is_none()),
                "unexpected loader parameter dependency"
            );
            return Ok(());
        }
        ensure!(!matches!(spec.category, 14 | 29), "unrecognized QC loader");
        let mut parents = BTreeSet::new();
        for field in &params {
            for key in ["toggleOn", "toggleOff"] {
                if let Some(list) = field.fields.get(key) {
                    for token in list.split(',') {
                        parents.insert(
                            token
                                .parse::<usize>()
                                .context("invalid QC switch dependency")?,
                        );
                    }
                }
            }
        }
        let scope = self.session_controls(trial)?;
        let mut selected = vec![];
        for mut p in self.gated_trial(id)?.probes {
            let field = params[p.index];
            let Some(extra) = &p.extended else { continue };
            if p.gate.is_some()
                || extra.mode.is_some()
                || parents.contains(&p.index)
                || linked.contains(&p.index)
                || ["toggleOn", "toggleOff", "toggleStep"]
                    .iter()
                    .any(|&key| field.fields.contains_key(key))
            {
                continue;
            }
            // Generated boolean switches already have their own versioned
            // trial. A named two-way choice is not a boolean switch.
            let eligible = if spec.generated() {
                matches!(Domain::parse(field), Some(Domain::Choice { .. }))
                    && extra.labels.len() >= 2
                    && extra.labels.iter().all(Value::is_string)
            } else {
                !models::scene_switch(id, p.index)
                    && models::control(id, p.index)
                        .is_some_and(|c| c.build && c.condition.is_none() && c.switch_edit(false))
                    && extra.labels == [json!(false), json!(true)]
            };
            if !eligible {
                continue;
            }
            let measured = scope
                .numeric
                .get(&p.key)
                .with_context(|| format!("missing QC shared reversal for {id} {}", p.key))?;
            ensure!(
                measured.index == p.index
                    && measured.verified_edit
                    && measured.extended.as_ref() == Some(extra)
                    && measured.observed.map(f32::to_bits) == Some(p.expected.to_bits())
                    && p.target != p.expected,
                "QC shared trial step differs for {id} {}",
                p.key
            );
            p.measured_start = measured.observed;
            selected.push(p);
        }
        trial.probes = selected;
        Ok(())
    }
}

impl Scale {
    pub(in crate::qc) fn scene_choice(&self) -> bool {
        self.switch_trial
            && self.verified_edit
            && self.gate.is_none()
            && self.observed.map(f32::to_bits) == Some(self.declared.to_bits())
            && self.extended.as_ref().is_some_and(|d| {
                d.mode.is_none() && d.labels.len() >= 2 && d.labels.iter().all(Value::is_string)
            })
    }

    pub(in crate::qc) fn scene_mic_level(&self, id: u32) -> bool {
        matches!(id / 1000, 12 | 32)
            && RULES.cabinet.mic_level_indices.contains(&self.index)
            && self.switch_trial
            && self.verified_edit
            && self.gate.is_none()
            && self.unit == "dB"
            && self.observed.is_some()
            && self
                .extended
                .as_ref()
                .is_some_and(|e| e.mode.is_none() && e.labels.is_empty())
    }

    pub(in crate::qc) fn measured_scene_pair(&self) -> bool {
        self.switch_trial && self.verified_edit && self.measured_pair.is_some()
    }

    pub(in crate::qc) fn check_scene_step(&self, raw: f32) -> Result<()> {
        if let Some(choices) = &self.scene_choices {
            ensure!(
                choices.contains(&self.value(raw)),
                "untested QC scene choice"
            );
        }
        if self.measured_scene_pair() {
            ensure!(
                !self.value(raw).is_null(),
                "unmeasured hidden QC scene value"
            );
        }
        self.check_step(raw)
    }

    pub(in crate::qc) fn measured_scene_field(&self, id: u32) -> bool {
        (!models::scene_switch(id, self.index) && self.scene_switch(id))
            || self.measured_scene_pair()
            || self.scene_mic_level(id)
            || (id / 1000 == 29 && self.index == RULES.cabinet.ir_size.index && self.scene_choice())
    }
}
