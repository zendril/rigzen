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

    pub(super) fn scene_dependents(
        &self,
        id: u32,
        activate: bool,
        only_parent: Option<usize>,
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
                        || (activate && e.labels == [json!(false), json!(true)]))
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
