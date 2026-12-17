//! Capture the two independent names after native creation. Never treat
//! a diagnostic observation as a regular named or vacant preset.
use super::{directory, vacant::Observation};
use crate::{digest, firmware, qc::preset::Preset};
use anyhow::{Result, ensure};
use prost::Message;
use serde_json::{Value, json};

pub struct CreatedGrid {
    pub(super) state: Observation,
    pub(super) preset: Vec<u8>,
    pub(super) listing: Vec<u8>,
    pub(super) catalog: Vec<u8>,
}
impl CreatedGrid {
    pub(crate) fn device(&self) -> &str {
        &self.state.device
    }
    pub(crate) fn observed_us(&self) -> u64 {
        self.state.observed_us
    }
    pub(crate) fn checked_directory(
        &self,
        position: u8,
        name: &str,
    ) -> Result<(super::Directory, super::Binding)> {
        let s = &self.state;
        let working = Preset::decode(self.preset.as_slice())?.name;
        ensure!(
            s.position == position
                && !s.dirty
                && s.active_scene == 0
                && (working.is_empty() || working == name),
            "wrong QC position, working title, scene or dirty flag after creation"
        );
        super::Directory::read_listing(
            &self.listing,
            u32::from(position),
            name,
            s.device.clone(),
            s.observed_us,
        )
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
                && s.active_scene < 8
                && s.device.len() == 64
                && s.device
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                && !self.catalog.is_empty(),
            "incomplete QC creation observation"
        );
        let title = directory::title(&self.listing, s.position)?;
        let working = Preset::decode(self.preset.as_slice())?.name;
        let mut report = json!({"source":"qc_post_create","firmware":firmware::COROS,
            "position":s.position,"active_scene":super::super::SCENES[s.active_scene as usize],"dirty":s.dirty,
            "directory_name":title,"working_name":working,"titles_match":title==working,
            "working_sha256":digest(&self.preset),"directory_sha256":digest(&self.listing),
            "catalog_sha256":digest(&self.catalog),"independent_saved_bytes_verified":false});
        if private {
            report["binding"] = json!(s);
        }
        Ok(report)
    }
    pub fn decode(meta: &[u8], preset: &[u8], listing: &[u8], catalog: &[u8]) -> Result<Self> {
        for data in [meta, preset, listing, catalog] {
            crate::check_size(data)?;
        }
        let report: Value = serde_json::from_slice(meta)?;
        let result = Self {
            state: serde_json::from_value(report["binding"].clone())?,
            preset: preset.to_vec(),
            listing: listing.to_vec(),
            catalog: catalog.to_vec(),
        };
        ensure!(
            serde_json::to_vec_pretty(&result.report(true)?)? == meta,
            "QC post-create report disagrees with files"
        );
        Ok(result)
    }
}
