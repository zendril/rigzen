//! An isolated SYNC assignment for reviewed multi-channel layouts.
//! Require a complete v6 shared SYNC reversal. Keep each named companion
//! at its own observed shared value, including hidden and read-only fields.
use super::*;
use crate::qc::wire::catalog_compare;

impl Catalog {
    fn sync_layout(&self, id: u32) -> Result<&crate::qc::profile::SyncGroup> {
        let rule = RULES
            .effects
            .sync_groups
            .get(&id)
            .context("no reviewed SYNC group on this block")?;
        let index = &self.0.definitions;
        let model = index.models.get(&id).context("missing QC SYNC block")?;
        let mut parents = vec![];
        let params = index.layout(id, &mut parents)?;
        ensure!(
            matches!(id / 1000, 6 | 7)
                && model.category == id / 1000
                && model.metadata == rule.metadata
                && parents == rule.parent.as_slice()
                && model.plugin.zip(model.sku).map(|(p, s)| [p, s]) == rule.package
                && rule.count == params.len()
                && params.iter().filter(|p| p.name == "SYNC").count() == 1,
            "unrecognized QC SYNC layout or plugin"
        );
        let switch = params[rule.index];
        ensure!(
            switch.name == "SYNC"
                && switch.kind == "switch"
                && switch
                    .fields
                    .get("stepNames")
                    .is_some_and(|s| s == "Off,On")
                && matches!(Domain::parse(switch), Some(Domain::Switch)),
            "unreviewed SYNC switch"
        );
        let linked = linked_scene_fields(&params)?;
        ensure!(
            !linked.contains(&rule.index),
            "linked SYNC scene assignment"
        );
        for (i, p) in params.iter().enumerate() {
            if let Some((name, kind, on, off)) = rule.controls.get(&i) {
                ensure!(
                    i != rule.index
                        && p.name == *name
                        && p.kind == *kind
                        && p.fields.get("toggleOn") == on.as_ref()
                        && p.fields.get("toggleOff") == off.as_ref()
                        && !p.fields.contains_key("toggleStep")
                        && !linked.contains(&i)
                        && p.fields.get("dynamic").is_none_or(|v| v == "false"),
                    "changed QC SYNC dependency at {i}"
                );
            }
            for attr in ["toggleOn", "toggleOff"] {
                if let Some(list) = p.fields.get(attr) {
                    for token in list.split(',') {
                        let n = token.parse::<usize>()?;
                        ensure!(
                            i != rule.index
                                && n < params.len()
                                && token == n.to_string()
                                && (n != rule.index || rule.controls.contains_key(&i)),
                            "unknown QC SYNC dependency on {id}"
                        );
                    }
                }
            }
        }
        Ok(rule)
    }

    // An ineligible or incomplete old archive stays usable for its original
    // purposes. It cannot supply v20 insertion guards.
    pub(in crate::qc) fn sync_starts(
        &self,
        trial: &Trial,
        passed: &BTreeSet<usize>,
        grid: &[u8],
    ) -> Option<(u32, BTreeMap<usize, u32>)> {
        let id = trial.id;
        let layout = self.sync_layout(id).ok()?;
        let p = trial
            .probes
            .iter()
            .find(|p| p.index == layout.index && p.key == "SYNC")?;
        if !passed.contains(&p.index) || p.gate.is_some() || p.second_gate.is_some() {
            return None;
        }
        let mut checks = BTreeMap::new();
        for &i in layout.controls.keys().chain([&layout.index]) {
            let values = catalog_compare::numeric_table(grid, 2, 0, id, i, false).ok()?;
            values.require_shared(grid).ok()?;
            if i == p.index && values.values[0].to_bits() != p.expected.to_bits() {
                return None;
            }
            checks.insert(i, values.values[0].to_bits());
        }
        Some((id, checks))
    }

    pub(in crate::qc) fn record_sync_starts(
        &mut self,
        approval: &str,
        starts: BTreeMap<u32, BTreeMap<usize, u32>>,
    ) {
        for (id, values) in starts {
            self.6
                .sync_starts
                .entry(id)
                .or_insert_with(|| (approval.into(), values));
        }
    }

    pub(in crate::qc) fn sync_group_probes(
        &self,
        id: u32,
    ) -> Result<(Vec<verification::Probe>, String)> {
        let layout = self.sync_layout(id)?;
        let (approval, values) = self
            .6
            .sync_starts
            .get(&id)
            .context("need a complete v6 SYNC reversal on this QC")?;
        let mut switch = self
            .gated_trial(id)?
            .probes
            .into_iter()
            .find(|p| p.key == "SYNC" && p.index == layout.index)
            .context("unverified shared SYNC")?;
        ensure!(
            switch.gate.is_none()
                && switch.second_gate.is_none()
                && matches!((switch.expected, switch.target), (1., 0.) | (0., 1.))
                && values.get(&layout.index) == Some(&switch.expected.to_bits())
                && values.len() == 1 + layout.controls.len(),
            "inconsistent v6 SYNC group"
        );
        switch.measured_start = Some(switch.expected);
        let mut probes = vec![switch];
        for (&index, (key, ..)) in &layout.controls {
            let raw = f32::from_bits(*values.get(&index).context("missing shared SYNC guard")?);
            // Identity targets describe insertion checks only. No encoder
            // in the group trial ever receives these secondary addresses.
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

    pub(in crate::qc) fn record_sync_group(
        &mut self,
        digest: &str,
        device: &str,
        trial: &Trial,
    ) -> Result<()> {
        let index = self.sync_layout(trial.id)?.index;
        self.record_scene_trial(digest, device, trial.id, index)?;
        self.6.sync_groups.insert(trial.id);
        Ok(())
    }

    pub(super) fn sync_preserved(&self, id: u32) -> Result<BTreeMap<usize, u32>> {
        if !self.6.sync_groups.contains(&id) {
            return Ok(BTreeMap::new());
        }
        let layout = self.sync_layout(id)?;
        let mut values = self
            .6
            .sync_starts
            .get(&id)
            .context("missing v20 prerequisites")?
            .1
            .clone();
        values.remove(&layout.index);
        ensure!(
            values.keys().eq(layout.controls.keys()),
            "missing QC SYNC readback scope"
        );
        Ok(values)
    }
}
