//! A v21 exchange is for one reviewed factory layout with a reproducible
//! mismatch on the second selector. The declaration, the v9 block bypass
//! trial and the v11 cabinet trial must all agree on the first microphone.
//! Nothing here grants access to the unobserved declared alternative.
use super::*;
use crate::qc::{catalog_mic, preset::ParamValue, profile::RULES};

type Menus = BTreeMap<usize, Menu>;

pub(super) struct Start {
    plan: String,
    observed_us: u64,
    menus: Menus,
}

impl Catalog {
    fn observed_pair(&self, id: u32, grid: &[u8]) -> Result<Menus> {
        let rule = &RULES.cabinet.factory_selector.measured_pair;
        let index = &self.0.definitions;
        let mut parents = vec![];
        let layout = index.layout(id, &mut parents)?;
        let entry = &index.models[&id];
        ensure!(
            id == rule.model
                && rule.index == 9
                && layout.len() == rule.parameters
                && parents == [rule.parent]
                && entry.category == 12
                && entry.metadata.is_empty()
                && models::model(id).is_none()
                && self.spec(id)?.plugins.is_empty(),
            "unreviewed measured QC microphone layout"
        );
        let declared = self.exchange_mics(id)?;
        let first = &declared[&1].default_key;
        let second = &declared[&rule.index].default_key;
        // Inspect only. The normal projection checks the exact block,
        // all eight shared values and the selector's canonical encoding.
        let (observed, _) = wire::catalog_compare::project_selector(
            grid,
            2,
            0,
            id,
            rule.index,
            ParamValue::from_text(second.clone()),
            false,
        )?;
        ensure!(
            observed != *second,
            "use the declared QC microphone exchange"
        );
        // The measured second key must belong to the same speaker and
        // differ from both declared keys. Never derive a key from a label.
        let menus = catalog_mic::exchange(id, layout.len(), [first, &observed])?;
        for menu in menus.values() {
            let (before, after) = menu.project(grid, 2, 0, &menu.default_key)?;
            ensure!(
                before == menu.default_key && after == grid,
                "unrecognized QC microphone insertion"
            );
        }
        Ok(menus)
    }

    pub(in crate::qc) fn note_mic_start(
        &mut self,
        id: u32,
        version: u8,
        approval: &str,
        observed_us: u64,
        grid: &[u8],
    ) -> Result<()> {
        if id != RULES.cabinet.factory_selector.measured_pair.model || !matches!(version, 9 | 11) {
            return Ok(());
        }
        // A bad or contradictory observation bars the special trial only.
        // Legacy numeric and bypass evidence keeps its original scope.
        let current = self.observed_pair(id, grid).ok().map(|menus| Start {
            plan: approval.to_owned(),
            observed_us,
            menus,
        });
        if let Some(existing) = self.6.mic_starts.get_mut(&version) {
            if existing.as_ref().map(|s| &s.menus) != current.as_ref().map(|s| &s.menus) {
                ensure!(
                    self.6.measured_mic.is_none(),
                    "conflicting QC microphone insertion evidence"
                );
                *existing = None;
            }
        } else {
            self.6.mic_starts.insert(version, current);
        }
        Ok(())
    }

    pub(in crate::qc) fn measured_mics(
        &self,
        id: u32,
        fresh_us: u64,
    ) -> Result<(&Menus, [&str; 2])> {
        let get = |v| {
            self.6
                .mic_starts
                .get(&v)
                .and_then(Option::as_ref)
                .with_context(|| {
                    format!("need a complete v{v} QC microphone insertion observation")
                })
        };
        let a = get(9)?;
        let b = get(11)?;
        ensure!(
            id == RULES.cabinet.factory_selector.measured_pair.model
                && self.cabinet_verified(id)
                && self.1.get(&id).is_some_and(|m| m.bypass)
                && a.plan != b.plan
                && a.observed_us != b.observed_us
                && a.observed_us.max(b.observed_us) < fresh_us
                && a.menus == b.menus
                && self.5.get(&id).is_none_or(|m| m == &a.menus),
            "need matching independent bypass and cabinet observations and a newer blank"
        );
        Ok((&a.menus, [&a.plan, &b.plan]))
    }

    pub(in crate::qc) fn record_measured_mics(
        &mut self,
        id: u32,
        device: &str,
        fresh_us: u64,
        menus: Menus,
    ) -> Result<()> {
        self.check_trial_device(device)?;
        ensure!(
            *self.measured_mics(id, fresh_us)?.0 == menus,
            "changed measured QC microphone pair"
        );
        self.5.insert(id, menus);
        self.6.measured_mic = Some(id);
        Ok(())
    }
}
