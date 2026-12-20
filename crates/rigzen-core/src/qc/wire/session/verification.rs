//! Read-only assessment and separately authorized unsaved trials on two
//! vacant positions. No saved identity is inferred from the grid title.
pub(in crate::qc) mod compare;
mod evidence;
mod microphones;
mod observations;
mod plan;
pub(in crate::qc) mod rehearse;
mod run;
mod scene_control;
mod strict;
pub(in crate::qc) mod structure;
mod tone;
use super::*;
use crate::qc::{source::install::blank_review, sweep::Isolation, wire::VacantGrid};
pub use plan::{VerificationPermit, VerificationPlan};
pub use run::verify_models;
use serde_json::{Value, json};

pub fn verification_status(transport: &mut impl Transport) -> Result<Value> {
    connected(transport, |session, serial, start| {
        let raw = session.catalog(serial)?;
        let catalog = crate::qc::Catalog::from_target(&raw)?;
        let before = session.outputs()?;
        let sample = session.stable(serial, |_, _, _| Ok(()))?;
        ensure!(before == session.outputs()?, "QC output state changed");
        let position = sample.pointer.index.context("missing position")? as u8;
        let listing = &sample.listing;
        let free = (0..=u8::MAX)
            .filter(|&p| directory::vacant(listing, p).is_ok())
            .count();
        let blank = directory::vacant(listing, position).is_ok();
        let p = crate::qc::decode_binary(&sample.preset)?;
        let mut result = json!({"firmware":crate::firmware::COROS,"position":position,
          "dirty":sample.dirty,"scene":crate::qc::SCENES[sample.scene as usize],
          "vacant_positions":free,"selected_vacant":blank,"has_title":!p.name.is_empty(),
          "occupied":p.chains.iter().flat_map(|c|c.models.iter()).filter(|m|m.hash!=0).count(),
          "ports":p.chains.iter().map(|c|(c.in_portid,c.out_portid)).collect::<Vec<_>>(),
          "outputs":before,"isolation_issue":before.guard(Isolation::default()).err().map(|e|e.to_string()),
          "catalog":catalog.summary()["coverage"]["offline_authoring"],"writes":0});
        if blank {
            let grid = VacantGrid::new(
                super::super::vacant::Observation {
                    device: crate::digest(&serde_json::to_vec(&("qc-device-v1", serial))?),
                    observed_us: start,
                    position,
                    active_scene: sample.scene as u8,
                    dirty: sample.dirty,
                },
                sample.preset,
                sample.listing,
                raw,
            )?;
            result["blank"] = blank_review(&grid, grid.report(false)?);
        }
        Ok(result)
    })
}
