//! Isolated storage receiver. Only a verified unsaved grid can be saved.
//! A CREATE selects one destination and name. It never carries grid bytes.
use super::{Definition, Product, assemble};
use crate::{digest, qc::wire};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const SETLIST: &str = "rigzen-virtual-setlist";

struct Record {
    id: String,
    name: String,
    bytes: Vec<u8>,
}

#[derive(Default)]
pub(crate) struct Setlist {
    records: BTreeMap<u8, Record>,
    protected: BTreeMap<u8, String>,
    active: Option<u8>,
    draft: Option<Product>,
    issued: usize,
}

#[derive(PartialEq)]
struct Baseline {
    active: Option<u8>,
    records: BTreeMap<u8, String>,
}

struct Pending {
    baseline: Baseline,
    slot: u8,
    name: String,
    grid: String,
    sequence: u64,
}

impl Setlist {
    /// Keep all other directory records, including unused ones, opaque.
    /// Only this simulation's own writes can be recalled as saved presets.
    pub(crate) fn from_directory(qc: &crate::capture::Qc, slot: u8) -> Result<Self> {
        let (active, protected) = qc.protected_records(slot)?;
        ensure!(
            protected.len() == 255
                && !protected.contains_key(&slot)
                && protected.contains_key(&active),
            "invalid QC protection set"
        );
        Ok(Self {
            active: Some(active),
            protected,
            ..Self::default()
        })
    }

    fn baseline(&self) -> Result<Baseline> {
        let mut records = self.protected.clone();
        for (&slot, r) in &self.records {
            ensure!(
                !records.contains_key(&slot),
                "overlap with a protected QC position"
            );
            records.insert(
                slot,
                digest(&serde_json::to_vec(&(&r.id, &r.name, digest(&r.bytes)))?),
            );
        }
        Ok(Baseline {
            active: self.active,
            records,
        })
    }

    fn free(&self, slot: u8, name: &str) -> Result<()> {
        ensure!(
            self.active != Some(slot)
                && !self.records.contains_key(&slot)
                && !self.protected.contains_key(&slot),
            "occupied QC position"
        );
        ensure!(
            self.records
                .values()
                .all(|r| r.name.trim().to_lowercase() != name.trim().to_lowercase()),
            "QC name collision"
        );
        Ok(())
    }

    fn prepare(&mut self, slot: u8, d: &Definition) -> Result<Pending> {
        ensure!(
            self.draft.is_none(),
            "preserve unsaved QC changes before another operation"
        );
        self.free(slot, &d.name)?;
        let baseline = self.baseline()?;
        let draft = assemble(d)?;
        let grid = digest(&draft.bytes);
        self.draft = Some(draft);
        Ok(Pending {
            baseline,
            slot,
            name: d.name.clone(),
            grid,
            sequence: self.issued as u64 + 1,
        })
    }

    fn save_once(&mut self, tx: &Pending, body: &[u8]) -> Result<Product> {
        ensure!(
            self.issued as u64 + 1 == tx.sequence && self.baseline()? == tx.baseline,
            "QC selection or directory changed before save"
        );
        let (slot, name) = wire::read_save(body, tx.sequence, SETLIST)?;
        ensure!(slot == tx.slot && name == tx.name, "redirected QC CREATE");
        self.free(slot, &name)?;
        let draft = self.draft.as_ref().context("missing QC working grid")?;
        ensure!(
            digest(&draft.bytes) == tx.grid && Definition::read(&draft.bytes)?.name == name,
            "QC working grid changed before save"
        );
        // No retry or undo from this point, including if a later check fails.
        self.issued += 1;
        let id = digest(&serde_json::to_vec(&(
            SETLIST,
            slot,
            &tx.grid,
            tx.sequence,
        ))?);
        ensure!(
            self.records.values().all(|r| r.id != id),
            "reused QC identity"
        );
        self.records.insert(
            slot,
            Record {
                id,
                name,
                bytes: draft.bytes.clone(),
            },
        );
        self.active = Some(slot);
        self.draft.take().context("missing saved draft")
    }

    fn inspect(&self, tx: &Pending) -> Result<()> {
        ensure!(
            self.active == Some(tx.slot) && self.draft.is_none(),
            "unexpected QC selection after save"
        );
        let after = self.baseline()?;
        let saved = self
            .records
            .get(&tx.slot)
            .context("missing saved QC record")?;
        ensure!(
            saved.name == tx.name && digest(&saved.bytes) == tx.grid,
            "wrong saved QC content"
        );
        for pos in 0..=255u8 {
            if pos != tx.slot {
                ensure!(
                    tx.baseline.records.get(&pos) == after.records.get(&pos),
                    "unrelated QC record changed at {pos}"
                );
            }
        }
        Ok(())
    }

    pub(crate) fn recall(&mut self, slot: u8) -> Result<Vec<u8>> {
        ensure!(self.draft.is_none(), "cannot discard unsaved QC changes");
        self.active = None;
        let record = self
            .records
            .get(&slot)
            .context("QC recall position missing")?;
        let bytes = record.bytes.clone();
        self.active = Some(slot);
        Ok(bytes)
    }

    pub(crate) fn install(&mut self, slot: u8, d: &Definition) -> Result<Product> {
        let tx = self.prepare(slot, d)?;
        let request = wire::save_request(tx.sequence, SETLIST, slot, &d.name)?;
        let mut product = self.save_once(&tx, &request)?;
        self.inspect(&tx)?;
        // Drop the working value before loading a saved copy by position.
        product.bytes = Vec::new();
        let saved = self.recall(slot)?;
        let mut decoded = Definition::read(&saved)?;
        d.check_readback(&mut decoded)?;
        ensure!(
            digest(&saved) == tx.grid && decoded.default_scene == d.default_scene,
            "QC simulated recall changed settings"
        );
        product.review["storage"] = json!({
            "simulated":true,"position":slot,"name":d.name,"create_request_bytes":request.len(),
            "protected_directory_digests":self.protected.len(),
            "binary_in_save_request":false,"other_records_unchanged":255,
            "saved_sha256":tx.grid,"recalled_default_scene":decoded.default_scene,
            "simulated_recall_match":true,"real_saved_bytes_verified":false,
            "device_save_verified":false,"device_recall_verified":false,
            "native_bootstrap_verified":false,"retry_allowed":false
        });
        product.bytes = saved;
        Ok(product)
    }
}

pub(crate) fn hardware_gaps() -> Value {
    json!([
        "fresh_identity_and_destination",
        "independent_blank_working_grid",
        "catalog_and_assets_on_target",
        "topology_and_model_creation",
        "lane_and_tempo_controls",
        "expression_and_native_parameters",
        "scene_select_assignments_labels_colors_and_bypass",
        "stomps_and_default_scene",
        "preset_midi_write_and_external_routing",
        "inspected_unsaved_grid",
        "authorized_save_independent_saved_read_and_recall"
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    fn example() -> Definition {
        Definition::read(&crate::qc::source::tests::grid()).unwrap()
    }

    #[test]
    fn no_payload_overwrite_or_retry_even_after_an_uncertain_save() {
        let mut state = Setlist::default();
        let source = example();
        let tx = state.prepare(0, &source).unwrap();
        let body = wire::save_request(tx.sequence, SETLIST, 0, &source.name).unwrap();
        let mut with_extra = body.clone();
        with_extra.extend([0x2a, 0]);
        assert!(state.save_once(&tx, &with_extra).is_err());
        let redirected = wire::save_request(tx.sequence, SETLIST, 1, &source.name).unwrap();
        assert!(state.save_once(&tx, &redirected).is_err());
        assert!(state.prepare(1, &source).is_err());
        assert!(state.recall(1).is_err());
        state.active = Some(15);
        assert!(state.save_once(&tx, &body).is_err());
        state.active = None;
        state.save_once(&tx, &body).unwrap();
        assert!(state.save_once(&tx, &body).is_err());
        state.inspect(&tx).unwrap();
        assert_eq!(state.issued, 1);
        assert!(state.prepare(0, &source).is_err());
        assert!(state.prepare(1, &source).is_err());
    }

    #[test]
    fn directory_mirror_refuses_protected_saves_and_drift() {
        let mut state = Setlist::default();
        state.protected.insert(10, digest(b"unrelated"));
        let target = example();
        assert!(state.prepare(10, &target).is_err());
        assert!(state.recall(10).is_err());
        let pending = state.prepare(0, &target).unwrap();
        let body = wire::save_request(pending.sequence, SETLIST, 0, &target.name).unwrap();
        state.protected.insert(10, digest(b"changed"));
        assert!(state.save_once(&pending, &body).is_err());
        assert_eq!(state.issued, 0);
    }

    #[test]
    fn unrelated_saved_bytes_are_part_of_the_guard_even_with_equal_names() {
        let mut state = Setlist::default();
        let mut source = example();
        state.install(255, &source).unwrap();
        source.name = "Second".into();
        let tx = state.prepare(0, &source).unwrap();
        let body = wire::save_request(tx.sequence, SETLIST, 0, &source.name).unwrap();
        state.records.get_mut(&255).unwrap().bytes.push(0);
        assert!(state.save_once(&tx, &body).is_err());
        state.records.get_mut(&255).unwrap().bytes.pop();
        state.save_once(&tx, &body).unwrap();
        state.records.get_mut(&255).unwrap().bytes.push(0);
        assert!(state.inspect(&tx).is_err());
    }
}
