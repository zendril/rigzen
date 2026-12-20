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

    /// Only propose fixed-mode numeric or static choice controls. The selected
    /// mode must be the sole parent and the child cannot itself affect a mode.
    pub(in crate::qc) fn dependent_scene_probes(
        &self,
        id: u32,
    ) -> Result<(Vec<verification::Probe>, String)> {
        let scope = self.session_controls(&self.trial(id)?)?;
        let params = self.0.definitions.layout(id, &mut vec![])?;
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
            let Some(approval) = self.8.get(&(id, gate.index, p.index)) else {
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
                || [gate.index, p.index]
                    .iter()
                    .any(|&i| params[i].fields.contains_key("linkedSceneMode"))
                || !scale.active_dependent(parent)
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
            let binding = (gate.index, approval);
            ensure!(
                proof.is_none_or(|old| old == binding),
                "use only one verified shared parent per QC model"
            );
            proof = Some(binding);
            p.measured_start = Some(observed);
            probes.push(p);
        }
        let (_,approval) = proof.with_context(|| format!("need a matching completed v6 shared trial on this QC with an active dependent setting for {id}"))?;
        Ok((probes, approval.clone()))
    }
}

impl Scale {
    fn active_dependent(&self, parent: &Self) -> bool {
        let Some(gate) = &self.gate else { return false };
        self.verified_edit
            && parent.verified_edit
            && parent.index == gate.index
            && self.index != parent.index
            && parent.gate.is_none()
            && gate.initial.to_bits() == gate.required.to_bits()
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
                        || (e.labels.len() >= 2 && e.labels.iter().all(Value::is_string)))
            })
    }

    pub(in crate::qc) fn scene_dependent(&self, scope: &SessionControls) -> bool {
        self.switch_trial
            && self
                .gate
                .as_ref()
                .and_then(|g| scope.numeric.get(&g.key))
                .is_some_and(|parent| self.active_dependent(parent))
    }
}
