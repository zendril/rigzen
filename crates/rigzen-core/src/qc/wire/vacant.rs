//! A working buffer above a vacant directory row has no saved identity.
//! This evidence is intentionally not convertible into a LiveSnapshot,
//! a regular QC capture, an edit permit, or a source for native copy.
use super::directory;
use crate::qc::source::repository::Repository;
use crate::{digest, firmware, qc::preset::Preset};
use anyhow::{Result, ensure};
use prost::Message;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Observation {
    pub device: String,
    pub observed_us: u64,
    pub position: u8,
    pub active_scene: u8,
    pub dirty: bool,
}

pub struct VacantGrid {
    state: Observation,
    preset: Vec<u8>,
    listing: Vec<u8>,
    catalog: Vec<u8>,
}

impl VacantGrid {
    #[cfg(test)]
    pub(crate) fn example(
        observed_us: u64,
        position: u8,
        dirty: bool,
        dir: Vec<u8>,
        catalog: &[u8],
        grid: Vec<u8>,
    ) -> Result<Self> {
        let observation = Observation {
            device: digest(b"device"),
            observed_us,
            position,
            active_scene: 0,
            dirty,
        };
        Self::new(observation, grid, dir, catalog.to_vec())
    }

    pub(super) fn new(
        state: Observation,
        preset: Vec<u8>,
        listing: Vec<u8>,
        catalog: Vec<u8>,
    ) -> Result<Self> {
        let result = Self {
            state,
            preset,
            listing,
            catalog,
        };
        result.report(false)?;
        Ok(result)
    }

    pub fn decode(meta: &[u8], preset: &[u8], listing: &[u8], catalog: &[u8]) -> Result<Self> {
        crate::check_size(meta)?;
        for data in [preset, listing, catalog] {
            crate::check_size(data)?;
        }
        let raw: Value = serde_json::from_slice(meta)?;
        let state: Observation = serde_json::from_value(raw["binding"].clone())?;
        let result = Self::new(state, preset.to_vec(), listing.to_vec(), catalog.to_vec())?;
        ensure!(
            serde_json::to_vec_pretty(&result.report(true)?)? == meta,
            "vacant QC observation disagrees with its files"
        );
        Ok(result)
    }

    pub(crate) fn position(&self) -> u8 {
        self.state.position
    }

    pub(crate) fn device(&self) -> &str {
        &self.state.device
    }

    pub(crate) fn review_destination(&self, position: u8, name: &str) -> Result<String> {
        directory::named_destination(&self.listing, position, name)
    }

    pub(crate) fn review_vacant_destination(&self, position: u8) -> Result<String> {
        directory::vacant_setlist(&self.listing, position)
    }

    pub(crate) fn scene(&self) -> char {
        super::super::SCENES[self.state.active_scene as usize]
    }

    pub(crate) fn dirty(&self) -> bool {
        self.state.dirty
    }

    pub(crate) fn observed_us(&self) -> u64 {
        self.state.observed_us
    }

    pub(crate) fn working_title(&self) -> Result<String> {
        Ok(Preset::decode(self.preset.as_slice())?.name)
    }

    pub(crate) fn require_successor(&self, after: &Self) -> Result<()> {
        ensure!(
            self.state.device == after.state.device
                && self.state.position == after.state.position
                && self.observed_us() < after.observed_us()
                && self.target_data() == after.target_data(),
            "QC working readback identity, order, directory or session catalog changed"
        );
        Ok(())
    }

    pub(in crate::qc) fn same_trial(&self, other: &Self) -> bool {
        super::latch::same(&self.preset, &other.preset)
    }

    pub(in crate::qc) fn matches_trial_bytes(&self, expected: &[u8]) -> bool {
        super::latch::same(&self.preset, expected)
    }

    pub fn working_grid(&self) -> &[u8] {
        &self.preset
    }

    pub fn target_data(&self) -> (&[u8], &[u8]) {
        (&self.listing, &self.catalog)
    }

    pub fn report(&self, private: bool) -> Result<Value> {
        let s = &self.state;
        ensure!(
            s.observed_us > 0
                && s.device.len() == 64
                && s.device
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                && s.active_scene < 8
                && !self.catalog.is_empty(),
            "incomplete vacant QC observation"
        );
        let folder = directory::vacant(&self.listing, s.position)?;
        let p = Preset::decode(self.preset.as_slice())?;
        ensure!(
            p.chains.len() == 4 && p.chains.iter().all(|r| r.models.len() == 8),
            "unexpected QC working layout"
        );
        let cells = p
            .chains
            .iter()
            .flat_map(|r| &r.models)
            .filter(|b| b.hash != 0)
            .count();
        let midi = p
            .midi_messages
            .iter()
            .chain(&p.midi_messages_general)
            .chain(&p.midi_messages_general_v2)
            .filter(|m| **m != Default::default())
            .count();
        let mut report = json!({"source":"qc_vacant_working_grid","firmware":firmware::COROS,
            "position":s.position,"active_scene":super::super::SCENES[s.active_scene as usize],
            "dirty":s.dirty,"directory_record_blank":true,"occupied_working_cells":cells,
            "nonempty_midi_records":midi,"stomp_mappings":p.stomp_mode_assignments.len(),
            "has_working_title":!p.name.is_empty(),"saved_preset_identity":false,
            "clean_blank_proven":false,"write_allowed":false});
        if private {
            report["binding"] = json!(s);
            report["setlist_sha256"] = folder.into();
            report["directory_sha256"] = digest(&self.listing).into();
            report["catalog_sha256"] = digest(&self.catalog).into();
            report["working_sha256"] = digest(&self.preset).into();
        }
        Ok(report)
    }

    pub(crate) fn check_against(
        &self,
        base: &directory::Binding,
        catalog: &Repository,
        position: u8,
    ) -> Result<Value> {
        let s = &self.state;
        ensure!(
            s.observed_us > base.observed_us
                && s.position == position
                && s.device == base.device
                && directory::vacant(&self.listing, position)? == base.setlist
                && base.directory == digest(&self.listing)
                && base.blank_records.contains(&u32::from(position)),
            "vacant QC evidence is stale or the device, destination, directory or catalog changed"
        );
        let comparison = catalog.compare(&Repository::read(&self.catalog));
        ensure!(comparison.compatible, "vacant QC catalog changed");
        let mut summary = self.report(false)?;
        summary["repository"] = comparison.report;
        summary["directory_unchanged"] = true.into();
        summary["observation_sha256"] = digest(&serde_json::to_vec(&self.report(true)?)?).into();
        summary["directory_and_catalog_unchanged"] = comparison.bytes_match.into();
        Ok(summary)
    }
}
