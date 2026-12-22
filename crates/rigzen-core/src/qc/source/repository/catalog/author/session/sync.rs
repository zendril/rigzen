//! A reversible SYNC switch on a generated delay or modulation block.
//! Neither child is assigned or edited by this trial. Their exact values
//! and shared scope must survive both switch positions and every readback.
use super::*;

fn subdivision(label: &str) -> bool {
    let plain = label.strip_suffix(['D', 'T']).unwrap_or(label);
    matches!(
        plain,
        "1/1" | "1/2" | "1/4" | "1/8" | "1/16" | "1/32" | "1/64"
    )
}

impl Catalog {
    // Return the one editable switch first, then the two read-only checks.
    pub(in crate::qc) fn sync_scene_probes(
        &self,
        id: u32,
    ) -> Result<(Vec<verification::Probe>, String)> {
        let spec = self.spec(id)?;
        ensure!(
            spec.generated()
                && matches!(spec.category, 6 | 7)
                && spec.category == id / 1000
                && spec.assets.is_none()
                && spec.coupled.is_empty()
                && self.0.definitions.models[&id].metadata.is_empty(),
            "expected an ordinary generated QC delay or modulation block"
        );
        let params = self.0.definitions.layout(id, &mut vec![])?;
        let mut switches = self
            .gated_trial(id)?
            .probes
            .into_iter()
            .filter(|p| p.key == "SYNC");
        let mut sync = switches
            .next()
            .context("missing independent QC SYNC switch")?;
        let at = sync.index;
        let field = params[at];
        ensure!(
            switches.next().is_none()
                && params.iter().filter(|f| f.name == "SYNC").count() == 1
                && field.name == "SYNC"
                && field.kind == "switch"
                && field.fields.get("stepNames").map(String::as_str) == Some("Off,On")
                && matches!(Domain::parse(field), Some(Domain::Switch))
                && sync.gate.is_none()
                && sync.second_gate.is_none()
                && matches!((sync.expected, sync.target), (0., 1.) | (1., 0.)),
            "expected a single static Off/On QC SYNC switch"
        );
        // Both children must have passed in opposite modes in the same
        // completed shared trial, including exact return to the clean blank.
        let (mut active, approval) = self.scene_dependents(id, false, Some(at))?;
        let (mut activated, other) = self.scene_dependents(id, true, Some(at))?;
        active.append(&mut activated);
        ensure!(
            approval == other && active.len() == 2,
            "need one complete v6 SYNC pair on {id}"
        );
        let mut expected = BTreeSet::new();
        for p in &active {
            let gate = p.gate.as_ref().context("missing QC SYNC prerequisite")?;
            let child = params[p.index];
            let on = gate.required == 1.;
            let unit = child.fields.get("units").map(String::as_str);
            let recognized = if on {
                child.kind == "rotarySwitch"
                    && child.name == "SYNC NOTE"
                    && matches!(Domain::parse(child), Some(Domain::Choice { choices, .. })
                       if choices.iter().all(|label| subdivision(label)))
            } else {
                child.kind == "float"
                    && matches!(
                        (child.name.as_str(), unit),
                        ("DELAY TIME", Some("ms")) | ("RATE" | "SPEED", Some("Hz" | "%"))
                    )
                    && matches!(Domain::parse(child), Some(Domain::Continuous { .. }))
            };
            ensure!(
                recognized
                    && p.second_gate.is_none()
                    && p.measured_start.is_some()
                    && gate.key == sync.key
                    && gate.index == at
                    && gate.initial.to_bits() == sync.expected.to_bits()
                    && matches!(gate.required, 0. | 1.)
                    && expected.insert((p.index, if on { "toggleOn" } else { "toggleOff" })),
                "unverified QC SYNC dependency on {id}"
            );
        }
        // Include hidden and unexposed declarations. Reject other children,
        // chains, reverse links and even a second switch on a known child.
        for (i, param) in params.iter().enumerate() {
            for attr in ["toggleOn", "toggleOff"] {
                let Some(list) = param.fields.get(attr) else {
                    continue;
                };
                for token in list.split(',') {
                    let parent = token
                        .parse::<usize>()
                        .context("invalid QC mode dependency")?;
                    ensure!(
                        i != at
                            && (!active.iter().any(|p| p.index == i) || parent == at)
                            && parent < params.len()
                            && token == parent.to_string()
                            && !active.iter().any(|p| p.index == parent)
                            && (parent != at
                                || list == &at.to_string() && expected.remove(&(i, attr))),
                        "linked or compound QC SYNC control on {id}"
                    );
                }
            }
        }
        ensure!(expected.is_empty(), "missing raw QC SYNC declarations");
        sync.measured_start = Some(sync.expected);
        active.insert(0, sync);
        Ok((active, approval))
    }

    pub(in crate::qc) fn record_sync_scene(
        &mut self,
        digest: &str,
        device: &str,
        trial: &Trial,
    ) -> Result<()> {
        let [switch, first, second] = trial.probes.as_slice() else {
            anyhow::bail!("expected one tested QC SYNC and two preserved settings")
        };
        self.record_scene_trial(digest, device, trial.id, switch.index)?;
        self.6
            .sync_children
            .insert(trial.id, [first.key.clone(), second.key.clone()]);
        Ok(())
    }
}
