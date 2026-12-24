//! A v6 shared reversal supplies an exact insertion check for a reviewed
//! two-position parent and every control it exposes. Only a separate v23
//! scene cycle may grant the parent, with its children pinned read-only.
use super::*;
use crate::qc::{profile::ParentSwitch, wire::catalog_compare};

type Pins = BTreeMap<usize, u32>;

impl SessionControls {
    pub(in crate::qc) fn preserved_children(&self, name: &str) -> Option<&BTreeMap<usize, u32>> {
        if name == "SYNC" && !self.sync_preserve.is_empty() {
            return Some(&self.sync_preserve);
        }
        self.parent_preserve
            .as_ref()
            .filter(|(key, _)| key == name)
            .map(|(_, pins)| pins)
    }
}

impl Catalog {
    fn parent_layout(&self, id: u32) -> Result<&ParentSwitch> {
        let rule = RULES
            .effects
            .parent_switches
            .get(&id)
            .context("no reviewed QC parent switch for this block")?;
        let index = &self.0.definitions;
        let model = index.models.get(&id).context("missing QC model")?;
        let params = index.layout(id, &mut vec![])?;
        ensure!(
            model.category == id / 1000
                && model.metadata == rule.metadata
                && model.parent.is_none()
                && model.plugin == rule.package.map(|x| x[0])
                && model.sku == rule.package.map(|x| x[1])
                && rule.count == params.len()
                && (1..=6).contains(&rule.controls.len()),
            "wrong QC parent switch layout or package"
        );
        let at = rule.index;
        let switch = params[at];
        ensure!(
            switch.name == rule.name
                && switch.kind == "switch"
                && switch.default.as_deref() == Some(rule.initial.as_str())
                && switch.fields.get("stepNames") == Some(&rule.steps)
                && !switch.fields.contains_key("hidden")
                && matches!(
                    Domain::parse(switch),
                    Some(Domain::Switch | Domain::Choice { .. })
                ),
            "unreviewed QC parent switch"
        );
        let linked = linked_scene_fields(&params)?;
        for (i, p) in params.iter().enumerate() {
            let child = rule.controls.get(&i);
            if i == at || child.is_some() {
                ensure!(
                    !linked.contains(&i)
                        && !p.fields.contains_key("toggleStep")
                        && p.replace.is_none()
                        && p.fields.get("dynamic").is_none_or(|v| v == "false"),
                    "linked or dynamic QC parent switch or child"
                );
            }
            if let Some((name, kind, on, off)) = child {
                ensure!(
                    i != at
                        && p.name == *name
                        && p.kind == *kind
                        && p.fields.get("toggleOn") == on.as_ref()
                        && p.fields.get("toggleOff") == off.as_ref()
                        && p.fields.get("hidden").map(String::as_str)
                            == rule.hidden_children.then_some("true"),
                    "changed QC switch dependency at {i}"
                );
            }
            for key in ["toggleOn", "toggleOff"] {
                if let Some(raw) = p.fields.get(key) {
                    for token in raw.split(',') {
                        let gate = token.parse::<usize>()?;
                        ensure!(
                            i != at
                                && gate < params.len()
                                && token == gate.to_string()
                                && !rule.controls.contains_key(&gate)
                                && (gate == at) == child.is_some()
                                && (gate != at || raw == token),
                            "unexpected or chained QC switch dependency"
                        );
                    }
                }
            }
        }
        Ok(rule)
    }

    // Keep v6 replay independent of the new profile. Unrecognized layouts
    // simply contribute no extra pins or scene eligibility.
    pub(in crate::qc) fn parent_starts(
        &self,
        trial: &Trial,
        passed: &BTreeSet<usize>,
        grid: &[u8],
    ) -> Option<(u32, Pins)> {
        let rule = self.parent_layout(trial.id).ok()?;
        let switch = trial.probes.iter().find(|p| p.index == rule.index)?;
        if !passed.contains(&rule.index) || switch.gate.is_some() || switch.second_gate.is_some() {
            return None;
        }
        let mut values = Pins::new();
        for &i in rule.controls.keys().chain([&rule.index]) {
            let table = catalog_compare::numeric_table(grid, 2, 0, trial.id, i, false).ok()?;
            table.require_shared(grid).ok()?;
            values.insert(i, table.values[0].to_bits());
        }
        (values[&rule.index] == switch.expected.to_bits()).then_some((trial.id, values))
    }

    pub(in crate::qc) fn record_parent_starts(
        &mut self,
        approval: &str,
        starts: BTreeMap<u32, Pins>,
    ) {
        for (id, pins) in starts {
            self.6
                .parent_starts
                .entry(id)
                .or_insert_with(|| (approval.into(), pins));
        }
    }

    pub(in crate::qc) fn parent_switch_probes(
        &self,
        id: u32,
    ) -> Result<(Vec<verification::Probe>, String)> {
        let rule = self.parent_layout(id)?;
        let (approval, values) = self
            .6
            .parent_starts
            .get(&id)
            .context("need a complete v6 parent switch reversal on this QC")?;
        let mut parent = self
            .gated_trial(id)?
            .probes
            .into_iter()
            .find(|p| p.index == rule.index)
            .context("missing QC parent switch")?;
        let scope = self.session_controls(&self.trial(id)?)?;
        let scale = scope
            .numeric
            .get(&parent.key)
            .context("missing verified QC switch setting")?;
        ensure!(
            parent.gate.is_none()
                && parent.second_gate.is_none()
                && parent
                    .extended
                    .as_ref()
                    .is_some_and(|e| e.mode.is_none() && e.labels.len() == 2)
                && matches!((parent.expected, parent.target), (0., 1.) | (1., 0.))
                && scale.verified_edit
                && scale.index == rule.index
                && scale.extended == parent.extended
                && scale.observed.map(f32::to_bits) == Some(parent.expected.to_bits())
                && values.get(&rule.index) == Some(&parent.expected.to_bits())
                && values.len() == rule.controls.len() + 1,
            "inconsistent parent reversal"
        );
        parent.measured_start = Some(parent.expected);
        let mut probes = vec![parent];
        for (&index, (key, ..)) in &rule.controls {
            let bits = *values.get(&index).context("missing measured QC child")?;
            let raw = f32::from_bits(bits);
            ensure!(
                scope
                    .numeric
                    .values()
                    .filter(|s| s.index == index)
                    .all(|s| s.observed.map(f32::to_bits) == Some(bits)),
                "conflicting QC shared child value"
            );
            probes.push(verification::Probe {
                index,
                key: key.clone(),
                unit: "normalized".into(),
                declared: raw.into(),
                expected: raw,
                display: raw.into(),
                target: raw,
                measured_start: Some(raw),
                extended: None,
                gate: None,
                second_gate: None,
            });
        }
        Ok((probes, approval.clone()))
    }

    pub(in crate::qc) fn record_parent_scene(
        &mut self,
        digest: &str,
        device: &str,
        trial: &Trial,
    ) -> Result<()> {
        let at = self.parent_layout(trial.id)?.index;
        let parent = &trial.probes[0];
        ensure!(at == parent.index, "wrong QC parent assignment");
        self.record_scene_trial(digest, device, trial.id, at)?;
        self.6.parent_scenes.insert(trial.id, parent.key.clone());
        Ok(())
    }

    /// A scene receipt alone does not prove a mode switch preserved its dependents.
    pub(in crate::qc) fn scene_parent_verified(&self, id: u32, index: usize, key: &str) -> bool {
        self.parent_layout(id)
            .is_ok_and(|rule| rule.index == index && rule.name == key)
            && matches!(self.parent_preserved(id), Ok(Some((name, _))) if name == key)
    }

    pub(super) fn parent_preserved(&self, id: u32) -> Result<Option<(String, Pins)>> {
        let Some(key) = self.6.parent_scenes.get(&id) else {
            return Ok(None);
        };
        let rule = self.parent_layout(id)?;
        let mut pins = self
            .6
            .parent_starts
            .get(&id)
            .context("missing v23 parent switch prerequisites")?
            .1
            .clone();
        pins.remove(&rule.index);
        ensure!(
            pins.keys().eq(rule.controls.keys()),
            "missing QC child readback scope"
        );
        Ok(Some((key.clone(), pins)))
    }
}
