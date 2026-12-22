//! A child behind two binary prerequisites requires both parent reversals
//! from the same complete v6 run and a separate, fully reversible v15 trial.
use super::{
    verification::{Gate, Probe},
    *,
};
use crate::qc::wire::catalog_compare;

impl Catalog {
    fn two_switch_children(&self, trial: &Trial) -> Result<Vec<Probe>> {
        let id = trial.id;
        // Use the original declaration, including after the current
        // working scope has already gained this child.
        let spec = fields(&self.0.definitions, id).map_err(|reason| {
            anyhow::anyhow!("unsupported QC two-switch layout for {id}: {reason}")
        })?;
        let Some(fields) = spec.fields else {
            return Ok(vec![]);
        };
        if matches!(spec.category, 13 | 14 | 27 | 29)
            || spec.assets.is_some()
            || !fields
                .iter()
                .any(|f| f.draft_only == Some("multiple_switches"))
        {
            return Ok(vec![]);
        }
        let params = self.0.definitions.layout(id, &mut vec![])?;
        // Reject a linked or nested control, including hidden dependents.
        let Ok(linked) = linked_scene_fields(&params) else {
            return Ok(vec![]);
        };
        let mut parents = BTreeSet::new();
        for param in &params {
            for field in ["toggleOn", "toggleOff"] {
                if let Some(list) = param.fields.get(field) {
                    for token in list.split(',') {
                        let Ok(i) = token.parse::<usize>() else {
                            return Ok(vec![]);
                        };
                        if i >= params.len() || token != i.to_string() {
                            return Ok(vec![]);
                        };
                        parents.insert(i);
                    }
                }
            }
        }
        let gate = |req: &Requirement| -> Option<Gate> {
            let p = trial.probes.iter().find(|p| p.key == req.control)?;
            let desc = p.extended.as_ref()?;
            if !parents.contains(&p.index)
                || p.gate.is_some()
                || p.second_gate.is_some()
                || params[p.index].kind != "switch"
                || linked.contains(&p.index)
                || desc.mode.is_some()
                || desc.labels.len() != 2
            {
                return None;
            }
            let required = desc.encode(&req.value).ok()?;
            (required == p.expected || required == p.target).then(|| Gate {
                key: req.control.clone(),
                index: p.index,
                initial: p.expected,
                required,
            })
        };
        Ok(fields
            .iter()
            .filter_map(|f| {
                let [one, two] = f.requires_all.as_slice() else {
                    return None;
                };
                let param = params[f.index];
                if f.draft_only != Some("multiple_switches")
                    || parents.contains(&f.index)
                    || linked.contains(&f.index)
                    || Self::coupled_settings(id, f.index).is_some()
                    || !matches!(
                        param.kind.as_str(),
                        "float" | "fader" | "rotarySwitch" | "comboBox"
                    )
                {
                    return None;
                }
                let (first, second) = (gate(one)?, gate(two)?);
                if first.index == second.index {
                    return None;
                }
                let domain = Domain::parse(param)?;
                if !matches!(domain, Domain::Choice { .. } | Domain::Continuous { .. }) {
                    return None;
                }
                let mut child = Probe::extended_parameter(
                    f.index,
                    f.key.clone(),
                    Some(first.key.clone()),
                    param,
                    &domain,
                )?;
                child.gate = Some(first);
                child.second_gate = Some(second);
                Some(child)
            })
            .collect())
    }

    pub(super) fn two_switch_verified(&self, id: u32, index: usize) -> bool {
        self.6.two_switch_reversals.contains_key(&(id, index))
            && self
                .6
                .two_switch_starts
                .get(&(id, index))
                .is_some_and(|(_, v)| v.len() == 1)
    }

    pub(super) fn extend_two_switch_session(&self, t: &mut Trial) -> Result<()> {
        if self
            .6
            .two_switch_reversals
            .keys()
            .any(|&(id, _)| id == t.id)
        {
            let extra = self.two_switch_children(t)?;
            t.probes.extend(
                extra
                    .into_iter()
                    .filter(|p| self.two_switch_verified(t.id, p.index)),
            );
        }
        Ok(())
    }

    pub(in crate::qc) fn two_switch_starts(
        &self,
        trial: &Trial,
        passed: &BTreeSet<usize>,
        grid: &[u8],
    ) -> Result<Vec<(u32, usize, u32)>> {
        let id = trial.id;
        let read = |i| -> Option<f32> {
            let table = catalog_compare::numeric_table(grid, 2, 0, id, i, false).ok()?;
            table.require_shared(grid).ok()?;
            Some(table.values[0])
        };
        Ok(self
            .two_switch_children(trial)?
            .into_iter()
            .filter_map(|p| {
                for parent in [p.gate.as_ref()?, p.second_gate.as_ref()?] {
                    if !passed.contains(&parent.index)
                        || read(parent.index)?.to_bits() != parent.initial.to_bits()
                    {
                        return None;
                    }
                }
                Some((id, p.index, read(p.index)?.to_bits()))
            })
            .collect())
    }

    pub(in crate::qc) fn record_two_switch_starts(
        &mut self,
        approval: &str,
        rows: Vec<(u32, usize, u32)>,
    ) {
        for (id, index, bits) in rows {
            self.6
                .two_switch_starts
                .entry((id, index))
                .or_insert_with(|| (approval.into(), BTreeSet::new()))
                .1
                .insert(bits);
        }
    }

    pub(in crate::qc) fn two_switch_trial(
        &self,
        id: u32,
        key: &str,
        scene: bool,
    ) -> Result<(Trial, &str, Option<&str>)> {
        let mut t = self.gated_trial(id)?;
        let mut p = self
            .two_switch_children(&t)?
            .into_iter()
            .find(|p| p.key == key)
            .context(
                "choose an eligible control with exactly two independent binary prerequisites",
            )?;
        let proof = (id, p.index);
        let (v6, starts) = self.6.two_switch_starts.get(&proof).context(
            "require a complete v6 run with both verified switches and shared child readback",
        )?;
        ensure!(
            starts.len() == 1,
            "conflicting QC two-switch insertion values"
        );
        let raw = f32::from_bits(*starts.first().context("missing insertion")?);
        ensure!(
            p.matches_insertion(raw) && raw != p.target,
            "QC two-switch insertion differs from its declaration or trial step"
        );
        p.measured_start = Some(raw);
        let v15 = if scene {
            Some(
                self.6
                    .two_switch_reversals
                    .get(&proof)
                    .context("require a complete v15 shared reversal of this two-switch child")?
                    .as_str(),
            )
        } else {
            None
        };
        t.probes = vec![p];
        Ok((t, v6.as_str(), v15))
    }

    pub(in crate::qc) fn record_two_switch_reversal(
        &mut self,
        id: u32,
        index: usize,
        approval: &str,
    ) {
        self.6
            .two_switch_reversals
            .entry((id, index))
            .or_insert_with(|| approval.into());
    }
}

#[test]
fn hidden_scene_links_protect_both_prerequisites_and_children() -> Result<()> {
    use crate::qc::source::repository::{Measurement, tests::synthetic_repo};
    for (target, dual, single) in [
        ("0", false, true),
        ("1", false, false),
        ("2", false, true),
        ("3", true, false),
        ("2,3", false, false),
    ] {
        let xml = format!(
            r#"<?xml version="1.0" ?><Models><Category id="6" name="Test"><Model id="37" name="Synthetic">
            <Parameter defaultValue="1" max="1" min="0" name="Sync" stepNames="Off,On" steps="2" type="switch"/>
            <Parameter defaultValue="0" max="1" min="0" name="Mode" stepNames="Single,Dual" steps="2" type="switch"/>
            <Parameter defaultValue="600" max="1100" min="100" name="Time" toggleOff="0" toggleOn="1" type="float" units="ms"/>
            <Parameter defaultValue="50" max="100" min="0" name="Mix" toggleOn="1" type="float" units="%"/>
            <Parameter hidden="true" linkedSceneMode="{target}" name="Hidden" type="string"/>
            </Model></Category></Models>"#
        );
        let xml = xml.lines().map(str::trim).collect::<String>();
        let mut book = Catalog::from_target(&synthetic_repo(&xml))?;
        let trial = book.gated_trial(37)?;
        assert_eq!(
            !book.two_switch_children(&trial)?.is_empty(),
            dual,
            "link {target}"
        );
        let mut row = Measurement::default();
        for p in trial.probes {
            row.settings.insert(
                p.key.clone(),
                json!({
                    "index":p.index,"insertion_normalized":p.expected,
                    "tested_display":p.tested_value(),"tested_normalized":p.target
                }),
            );
        }
        book.add_observations(
            &book.target_sha()?,
            &crate::digest(b"synthetic"),
            [(37, row)].into(),
        )?;
        book.record_activated_pairs("synthetic", vec![(37, 1, 3)]);
        assert_eq!(
            book.activated_scene_probes(37).is_ok(),
            single,
            "link {target}"
        );
    }
    Ok(())
}
