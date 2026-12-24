//! A v6 shared reversal supplies an exact insertion check for a reviewed
//! parent and every control it exposes. Only a separate v23 or v26
//! scene cycle may grant that address, with companions read-only.
use super::super::super::ParentScene;
use super::*;
use crate::qc::{profile::ParentSwitch, wire::catalog_compare};

type Pins = BTreeMap<usize, u32>;

impl verification::Probe {
    pub(in crate::qc) fn parent_choices(&self) -> Option<[Value; 2]> {
        let menu = self.extended.as_ref()?;
        (menu.labels.len() > 2).then(|| [menu.from.clone(), menu.to.clone()])
    }
}

impl SessionControls {
    pub(in crate::qc) fn parents(&self) -> impl Iterator<Item = &(String, Pins)> {
        self.parent_preserve.iter().chain(&self.alternate_preserve)
    }

    pub(in crate::qc) fn preserved_children(&self, name: &str) -> Option<&BTreeMap<usize, u32>> {
        if name == "SYNC" && !self.sync_preserve.is_empty() {
            return Some(&self.sync_preserve);
        }
        self.parents()
            .find(|(key, _)| key == name)
            .map(|(_, pins)| pins)
    }
}

impl Catalog {
    fn parent_rule(id: u32, alternate: bool) -> Option<&'static ParentSwitch> {
        if alternate {
            RULES.effects.alternate_parents.get(&id)
        } else {
            RULES.effects.parent_switches.get(&id)
        }
    }

    fn parent_layout(&self, id: u32, alternate: bool) -> Result<&ParentSwitch> {
        let rule = Self::parent_rule(id, alternate)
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
                && (1..=if alternate { 7 } else { 6 }).contains(&rule.controls.len()),
            "wrong QC parent switch layout or package"
        );
        let at = rule.index;
        let switch = params[at];
        if let Some(nested) = &rule.nested {
            let gate = params[nested.index];
            ensure!(
                !alternate
                    && rule.fixed_sync.is_none()
                    && rule.selector.is_none()
                    && rule.controls.contains_key(&nested.index)
                    && gate.default.as_deref() == Some(nested.initial.as_str())
                    && gate.fields.get("stepNames") == Some(&nested.steps)
                    && matches!(Domain::parse(gate), Some(Domain::Choice { base: 0, .. })),
                "unreviewed QC nested selector"
            );
        }
        if let Some(i) = rule.fixed_sync {
            let sync = params[i];
            ensure!(
                alternate
                    && i != at
                    && rule.controls.contains_key(&i)
                    && sync.name == "SYNC"
                    && sync.kind == "switch"
                    && sync.default.as_deref() == Some("1")
                    && sync.fields.get("stepNames").map(String::as_str) == Some("Off,On")
                    && matches!(Domain::parse(sync), Some(Domain::Switch)),
                "unexpected shared SYNC companion"
            );
        }
        let domain = Domain::parse(switch);
        let recognized = if let Some(selector) = &rule.selector {
            alternate
                && rule.fixed_sync.is_none()
                && selector.kind == switch.kind
                && selector.child_steps.keys().eq(rule.controls.keys())
                && matches!(domain,Some(Domain::Choice { choices, base: 0 }) if choices.len() > 2)
        } else {
            switch.kind == "switch"
                && matches!(domain, Some(Domain::Switch | Domain::Choice { .. }))
        };
        ensure!(
            recognized
                && switch.name == rule.name
                && switch.default.as_deref() == Some(rule.initial.as_str())
                && switch.fields.get("stepNames") == Some(&rule.steps)
                && !switch.fields.contains_key("hidden"),
            "unreviewed QC parent switch"
        );
        let linked = linked_scene_fields(&params)?;
        for (i, p) in params.iter().enumerate() {
            let child = rule.controls.get(&i);
            let nested_step = rule.nested.as_ref().and_then(|n| n.child_steps.get(&i));
            if i == at || child.is_some() {
                ensure!(
                    !linked.contains(&i)
                        && p.fields.get("toggleStep")
                            == rule
                                .selector
                                .as_ref()
                                .and_then(|s| s.child_steps.get(&i))
                                .or(nested_step)
                        && p.replace.is_none()
                        && ((!alternate && rule.nested.is_none())
                            || params.iter().filter(|f| f.name == p.name).count() == 1)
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
                        // Secondary gates are read-only. Only the listed
                        // descendants may reference the nested selector.
                        let fixed = Some(gate) == rule.fixed_sync;
                        let nested = nested_step.is_some()
                            && rule.nested.as_ref().is_some_and(|n| n.index == gate);
                        ensure!(
                            i != at
                                && Some(i) != rule.fixed_sync
                                && gate < params.len()
                                && token == gate.to_string()
                                && (fixed || nested || !rule.controls.contains_key(&gate))
                                && (gate == at || fixed || nested) == child.is_some()
                                && (rule.fixed_sync.is_some() || gate != at || raw == token),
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
    ) -> impl Iterator<Item = ((u32, usize), Pins)> {
        [false, true].into_iter().filter_map(move |alternate| {
            let rule = self.parent_layout(trial.id, alternate).ok()?;
            let mut values = Pins::new();
            for &i in rule.controls.keys().chain([&rule.index]) {
                let table = catalog_compare::numeric_table(grid, 2, 0, trial.id, i, false).ok()?;
                table.require_shared(grid).ok()?;
                values.insert(i, table.values[0].to_bits());
            }
            // A companion SYNC must also have been changed and restored
            // independently in this same complete v6 run.
            for i in std::iter::once(rule.index).chain(rule.fixed_sync) {
                let p = trial.probes.iter().find(|p| p.index == i)?;
                if !passed.contains(&i)
                    || p.gate.is_some()
                    || p.second_gate.is_some()
                    || values[&i] != p.expected.to_bits()
                {
                    return None;
                }
            }
            if let Some(nested) = &rule.nested {
                // Require the two direct children to have been tested
                // while temporarily unlinked in this very same v6 run.
                // The scene trial never writes any descendant.
                for &i in rule
                    .controls
                    .keys()
                    .filter(|i| !nested.child_steps.contains_key(i))
                {
                    let p = trial.probes.iter().find(|p| p.index == i)?;
                    let gate = p.gate.as_ref()?;
                    if !passed.contains(&i)
                        || p.second_gate.is_some()
                        || gate.index != rule.index
                        || gate.key != rule.name
                        || gate.initial.to_bits() != values[&rule.index]
                        || gate.required.to_bits() == gate.initial.to_bits()
                        || p.expected.to_bits() != values[&i]
                    {
                        return None;
                    }
                }
            }
            Some(((trial.id, rule.index), values))
        })
    }

    pub(in crate::qc) fn record_parent_starts(
        &mut self,
        approval: &str,
        starts: BTreeMap<(u32, usize), Pins>,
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
        alternate: bool,
    ) -> Result<(Vec<verification::Probe>, String)> {
        let rule = self.parent_layout(id, alternate)?;
        let (approval, values) = self
            .6
            .parent_starts
            .get(&(id, rule.index))
            .context("need a complete v6 parent switch reversal on this QC")?;
        let mut parent = self
            .gated_trial(id)?
            .probes
            .into_iter()
            .find(|p| p.index == rule.index)
            .context("missing QC parent switch")?;
        let scope = self.session_controls(&self.trial(id)?)?;
        if let Some(i) = rule.fixed_sync {
            ensure!(
                scope.numeric.get("SYNC").is_some_and(|s| s.index == i
                    && s.verified_edit
                    && s.observed.map(f32::to_bits) == Some(1f32.to_bits()))
                    && values.get(&i) == Some(&1f32.to_bits()),
                "missing the shared SYNC reversal at its insertion value"
            );
        }
        let scale = scope
            .numeric
            .get(&parent.key)
            .context("missing verified QC switch setting")?;
        let extra = parent
            .extended
            .as_ref()
            .context("missing QC switch domain")?;
        let step = if rule.selector.is_some() {
            extra.labels.len() > 2
                && extra.labels.iter().all(Value::is_string)
                && extra.from != extra.to
                && extra.decode(parent.expected).as_ref() == Some(&extra.from)
                && extra.decode(parent.target).as_ref() == Some(&extra.to)
        } else {
            extra.labels.len() == 2
                && matches!((parent.expected, parent.target), (0., 1.) | (1., 0.))
        };
        ensure!(
            parent.gate.is_none()
                && parent.second_gate.is_none()
                && extra.mode.is_none()
                && step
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
        let parent = &trial.probes[0];
        let alternate = Self::parent_rule(trial.id, true).is_some_and(|r| r.index == parent.index);
        let rule = self.parent_layout(trial.id, alternate)?;
        let at = rule.index;
        // The checked declaration may name several parameters alike.
        // Use the generated key at this exact address, never the raw label.
        ensure!(
            at == parent.index
                && self
                    .gated_trial(trial.id)?
                    .probes
                    .iter()
                    .any(|p| p.index == at && p.key == parent.key),
            "wrong QC parent assignment"
        );
        let choices = parent.parent_choices();
        ensure!(
            choices.is_some() == rule.selector.is_some(),
            "wrong QC scene selector domain"
        );
        self.record_scene_trial(digest, device, trial.id, at)?;
        self.6.parent_scenes.insert(
            (trial.id, at),
            ParentScene {
                key: parent.key.clone(),
                choices,
            },
        );
        Ok(())
    }

    /// A scene receipt alone does not prove a mode switch preserved its dependents.
    pub(in crate::qc) fn scene_parent_verified(&self, id: u32, index: usize, key: &str) -> bool {
        [false, true].into_iter().any(|alternate| {
            Self::parent_rule(id, alternate).is_some_and(|r| r.index == index)
                && matches!(self.parent_preserved(id, alternate), Ok(Some((name, _))) if name == key)
        })
    }

    pub(super) fn parent_preserved(
        &self,
        id: u32,
        alternate: bool,
    ) -> Result<Option<(String, Pins)>> {
        let Some(rule) = Self::parent_rule(id, alternate) else {
            return Ok(None);
        };
        let Some(receipt) = self.6.parent_scenes.get(&(id, rule.index)) else {
            return Ok(None);
        };
        let rule = self.parent_layout(id, alternate)?;
        let mut pins = self
            .6
            .parent_starts
            .get(&(id, rule.index))
            .context("missing parent switch prerequisites")?
            .1
            .clone();
        pins.remove(&rule.index);
        ensure!(
            pins.keys().eq(rule.controls.keys()),
            "missing QC child readback scope"
        );
        Ok(Some((receipt.key.clone(), pins)))
    }
}
