//! Scene controls gated by one shared, fixed mode. Keep provenance outside
//! portable declarations and recheck both indices before deriving a trial.
use super::*;

impl Catalog {
    pub(in crate::qc) fn record_active_pairs(
        &mut self,
        approval: &str,
        pairs: Vec<(u32, usize, usize)>,
    ) {
        for pair in pairs {
            self.8.entry(pair).or_insert_with(|| approval.to_owned());
        }
    }

    pub(in crate::qc) fn record_activated_pairs(
        &mut self,
        approval: &str,
        pairs: Vec<(u32, usize, usize)>,
    ) {
        for pair in pairs {
            self.6
                .activated_pairs
                .entry(pair)
                .or_insert_with(|| approval.to_owned());
        }
    }

    /// Only propose fixed-mode numeric or static choice controls. The selected
    /// mode must be the sole parent and the child cannot itself affect a mode.
    pub(in crate::qc) fn dependent_scene_probes(
        &self,
        id: u32,
    ) -> Result<(Vec<verification::Probe>, String)> {
        self.scene_dependents(id, false, None)
    }

    pub(in crate::qc) fn activated_scene_probes(
        &self,
        id: u32,
    ) -> Result<(Vec<verification::Probe>, String)> {
        self.scene_dependents(id, true, None)
    }

    /// A v24 trial covers numeric or choice children under two fixed parents,
    /// or a reviewed set of on/off switches under one fixed parent. Keep
    /// all older dependent approvals byte-for-byte reproducible.
    pub(in crate::qc) fn fixed_parent_probes(
        &self,
        id: u32,
    ) -> Result<(Vec<verification::Probe>, String)> {
        let rule = RULES
            .effects
            .fixed_parents
            .get(&id)
            .context("no reviewed fixed QC parents for this block")?;
        let index = &self.0.definitions;
        let model = index.models.get(&id).context("missing QC model")?;
        let params = index.layout(id, &mut vec![])?;
        ensure!(
            model.category == id / 1000
                && model.metadata.is_empty()
                && model.parent.is_none()
                && model.plugin == rule.package.map(|p| p[0])
                && model.sku == rule.package.map(|p| p[1])
                && params.len() == rule.count
                && matches!(rule.parents.len(), 1 | 2),
            "wrong QC fixed-parent layout or package"
        );
        let mut proof = None;
        let mut probes = Vec::new();
        let switches = rule.parents.len() == 1;
        for (&at, parent) in &rule.parents {
            let switch = params[at];
            let (on, off) = if parent.initial {
                ("toggleOn", "toggleOff")
            } else {
                ("toggleOff", "toggleOn")
            };
            ensure!(
                switch.name == parent.name
                    && switch.kind == "switch"
                    && switch.fields.get("stepNames") == Some(&parent.steps)
                    && switch.default.as_deref() == Some(if parent.initial { "1" } else { "0" })
                    && !switch.fields.contains_key("toggleOn")
                    && !switch.fields.contains_key("toggleOff"),
                "wrong fixed QC parent switch"
            );
            for i in parent.controls.keys().copied().chain([at]) {
                let p = params[i];
                ensure!(
                    p.replace.is_none()
                        && !p.fields.contains_key("hidden")
                        && !p.fields.contains_key("toggleStep")
                        && p.fields.get("dynamic").is_none_or(|s| s == "false"),
                    "hidden or dynamic QC fixed-parent control"
                );
            }
            let (children, approval) = if switches {
                self.dependent_probes(id, false, Some(at), true)?
            } else {
                self.scene_dependents(id, false, Some(at))?
            };
            ensure!(
                proof.as_ref().is_none_or(|old| old == &approval)
                    && children.len() == parent.controls.len(),
                "need all QC shared parents and every reviewed active child in the same complete v6 trial"
            );
            for p in &children {
                let child = params[p.index];
                let gate = p.gate.as_ref().context("missing QC fixed parent")?;
                ensure!(
                    parent.controls.get(&p.index) == Some(&p.key)
                        && (if switches {
                            child.kind == "switch"
                                && child.fields.get("stepNames").is_some_and(|v| v == "Off,On")
                                && matches!((p.expected, p.target), (0., 1.) | (1., 0.))
                        } else {
                            matches!(child.kind.as_str(), "float" | "rotarySwitch")
                        })
                        && child.fields.get(on) == Some(&at.to_string())
                        && !child.fields.contains_key(off)
                        && p.second_gate.is_none()
                        && gate.index == at
                        && gate.key == parent.name
                        && gate.initial.to_bits() == f32::from(u8::from(parent.initial)).to_bits(),
                    "changed QC fixed-parent relationship"
                );
            }
            proof = Some(approval);
            probes.extend(children);
        }
        Ok((
            probes,
            proof.context("missing QC fixed-parent verification")?,
        ))
    }

    pub(super) fn scene_dependents(
        &self,
        id: u32,
        activate: bool,
        only_parent: Option<usize>,
    ) -> Result<(Vec<verification::Probe>, String)> {
        self.dependent_probes(id, activate, only_parent, false)
    }

    fn dependent_probes(
        &self,
        id: u32,
        activate: bool,
        only_parent: Option<usize>,
        switches: bool,
    ) -> Result<(Vec<verification::Probe>, String)> {
        let scope = self.session_controls(&self.trial(id)?)?;
        let params = self.0.definitions.layout(id, &mut vec![])?;
        let linked = linked_scene_fields(&params)?;
        let mut parents = BTreeSet::new();
        for param in &params {
            for field in ["toggleOn", "toggleOff"] {
                if let Some(list) = param.fields.get(field) {
                    for raw in list.split(',') {
                        parents.insert(raw.parse::<usize>().context("invalid QC dependency list")?);
                    }
                }
            }
        }
        let mut proof = None;
        let mut probes = Vec::new();
        for mut p in self.gated_trial(id)?.probes {
            let Some(gate) = &p.gate else { continue };
            if only_parent.is_some_and(|index| index != gate.index) {
                continue;
            }
            let proofs = if activate {
                &self.6.activated_pairs
            } else {
                &self.8
            };
            let Some(approval) = proofs.get(&(id, gate.index, p.index)) else {
                continue;
            };
            let Some(scale) = scope.numeric.get(&p.key) else {
                continue;
            };
            let Some(parent) = scope.numeric.get(&gate.key) else {
                continue;
            };
            if parents.contains(&p.index)
                || !parents.contains(&gate.index)
                || linked.contains(&gate.index)
                || linked.contains(&p.index)
                || (!activate && scale.binary_child() != switches)
                || !scale.verified_dependent(parent, activate)
            {
                continue;
            }
            let observed = scale
                .observed
                .context("missing QC dependent insertion value")?;
            ensure!(
                scale.index == p.index
                    && scale.gate.as_ref() == Some(gate)
                    && p.matches_insertion(observed)
                    && observed != p.target,
                "QC dependent control differs from the shared trial"
            );
            // Legacy active trials remain limited to one parent. New
            // trials reverse one activation before touching the next pair.
            let binding = ((!activate).then_some(gate.index), approval);
            ensure!(
                proof.is_none_or(|old| old == binding),
                "use only one verified shared parent per QC model"
            );
            proof = Some(binding);
            p.measured_start = Some(observed);
            probes.push(p);
        }
        let (_,approval) = proof.with_context(|| format!("need a matching completed v6 shared trial on this QC with an {} dependent setting for {id}", if activate {"inactive"} else {"active"}))?;
        Ok((probes, approval.clone()))
    }
}

impl Scale {
    fn binary_child(&self) -> bool {
        self.extended
            .as_ref()
            .is_some_and(|e| e.labels == [json!(false), json!(true)])
    }

    fn verified_dependent(&self, parent: &Self, activate: bool) -> bool {
        let Some(gate) = &self.gate else { return false };
        self.verified_edit
            && parent.verified_edit
            && parent.index == gate.index
            && self.index != parent.index
            && parent.gate.is_none()
            && (gate.initial.to_bits() != gate.required.to_bits()) == activate
            && parent.observed.map(f32::to_bits) == Some(gate.initial.to_bits())
            && parent.declared.to_bits() == gate.initial.to_bits()
            && parent
                .extended
                .as_ref()
                .is_some_and(|e| e.mode.is_none() && e.labels.len() == 2)
            && self.observed.is_some()
            && self.extended.as_ref().is_some_and(|e| {
                e.mode.as_ref() == Some(&gate.key)
                    && (e.labels.is_empty()
                        || (e.labels.len() >= 2 && e.labels.iter().all(Value::is_string))
                        || self.binary_child())
            })
    }

    pub(in crate::qc) fn needs_activation(&self) -> bool {
        self.gate
            .as_ref()
            .is_some_and(|gate| gate.initial.to_bits() != gate.required.to_bits())
    }

    pub(in crate::qc) fn scene_dependent(&self, scope: &SessionControls) -> bool {
        self.switch_trial
            && self
                .gate
                .as_ref()
                .and_then(|g| scope.numeric.get(&g.key))
                .is_some_and(|parent| self.verified_dependent(parent, self.needs_activation()))
            && self.second_gate.as_ref().is_none_or(|other| {
                scope.numeric.get(&other.key).is_some_and(|s| {
                    s.index == other.index
                        && s.verified_edit
                        && s.gate.is_none()
                        && s.observed.map(f32::to_bits) == Some(other.initial.to_bits())
                        && s.declared.to_bits() == other.initial.to_bits()
                        && s.extended
                            .as_ref()
                            .is_some_and(|e| e.mode.is_none() && e.labels.len() == 2)
                })
            })
    }
}
