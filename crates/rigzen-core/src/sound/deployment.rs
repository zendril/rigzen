//! Versioned placement and dependency analysis. This module cannot select
//! hardware, produce a write permit, stage imports or replace a destination.
use super::{Configuration, SoundDefinition, Target, fingerprint, recovery};
use crate::{digest, qc, source};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

mod configuration;
use configuration::Layout;
mod coverage;
pub use coverage::capabilities;
mod inventory;
pub(crate) use inventory::Finding;
pub use inventory::Inventory;
mod plan;
pub mod restore;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Serialize, PartialOrd, Ord, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Device {
    Qc,
    H90,
}

#[derive(Serialize, Default, Clone)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    #[default]
    Rig,
    Device(Device),
    Sound(String),
    Setlist(String),
    Collection(String),
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "device", rename_all = "lowercase", deny_unknown_fields)]
enum Place {
    H90 { slot: u8 },
    Qc { setlist: String, position: u8 },
}

struct Member {
    sound: SoundDefinition,
    place: Place,
    settings: Option<String>,
    qc: Option<qc::source::Definition>,
    links: Vec<Value>,
    references: BTreeSet<String>,
    verify_only: bool,
}

impl Member {
    fn key(&self) -> &str {
        &self.sound.logical_id.0
    }

    fn resolve(
        layout: &Layout,
        scope: &Scope,
        sound: SoundDefinition,
        place: Place,
    ) -> Result<Self> {
        let key = &sound.logical_id.0;
        let mut links = vec![];
        let mut references = BTreeSet::new();
        let mut grid = None;
        let mut verify_only = false;
        let settings = match &place {
            Place::H90 { .. } => {
                ensure!(sound.target == Target::H90, "{key} must be one H90 program");
                verify_only = matches!(scope, Scope::Device(Device::Qc));
                sound.reconstruction.native_sha256.get("h90").cloned()
            }
            Place::Qc { .. } => {
                ensure!(sound.target == Target::Qc, "{key} must be one QC preset");
                let preset = &layout.presets[key];
                references.extend(preset.references().into_iter().map(str::to_owned));
                for (scene, manual) in &preset.scenes {
                    links.push(json!({"selection":"manual","scene":scene,"h90":manual.h90,
                        "slot":layout.programs[&manual.h90].slot,"sends_midi":false}));
                }
                match &sound.configuration {
                    Configuration::Resolved(config) => {
                        let mut desired = config.qc.clone().context("missing QC grid")?;
                        // A logical load role may add one message to an empty
                        // table or rebind the sole bank-free PC. All other
                        // MIDI must stay outside this placement operation.
                        if let Some(r) = &preset.on_load {
                            let old = qc::source::install::sole_pc(&desired);
                            ensure!(
                                desired.midi.is_empty() || old.is_some(),
                                "cannot replace unrelated QC MIDI in {key}"
                            );
                            let load = layout.mapping(r)?;
                            let message = load.message()?;
                            links.insert(0,json!({"selection":"on_load","scene":desired.default_scene,
                                "h90":r.h90,"slot":load.slot,"channel":load.channel,
                                "first_pc":load.first_pc,"program_change":message.param3,
                                "previous":old.map(|m|json!({"channel":m.channel,"program_change":m.param3}))}));
                            desired.midi.on_load.insert(0, message);
                        } else {
                            ensure!(
                                desired.midi.is_empty(),
                                "QC MIDI in {key} needs an explicit load role"
                            );
                        }
                        let bytes = desired.encode()?;
                        let decoded = qc::source::Definition::read(&bytes)?;
                        ensure!(
                            decoded.encode()? == bytes
                                && decoded.midi.on_load == desired.midi.on_load
                                && preset.scenes.keys().all(|s| decoded.scenes.contains_key(s)),
                            "QC placement did not round trip for {key}"
                        );
                        grid = Some(desired);
                        Some(digest(&bytes))
                    }
                    _ => None,
                }
            }
        };
        Ok(Self {
            sound,
            place,
            settings,
            qc: grid,
            links,
            references,
            verify_only,
        })
    }
}

/// Validate all declarations first. Load only the selected source files
/// and their dependencies, once each. A narrow plan cannot reach another
/// device just because its declaration is present in the same manifest.
pub fn plan(
    bytes: &[u8],
    scope: Scope,
    inventory: &Inventory<'_>,
    review: &recovery::Review<'_>,
    read: impl FnMut(&str) -> Result<Vec<u8>>,
) -> Result<Value> {
    let (layout, members, dependencies) = resolve(bytes, &scope, review, read)?;
    let plan::Plan {
        review: mut result,
        positions,
        ..
    } = plan::build(
        &layout,
        &members,
        scope.clone(),
        inventory,
        &dependencies,
        digest(bytes),
    )?;
    // Coverage is an independent report. Keep the v1 review fingerprint
    // stable so adding a reporting capability cannot invalidate journals.
    result["configuration_coverage"] =
        coverage::Report::new(&layout, &members, &scope, &result)?.plan(inventory, &positions)?;
    Ok(result)
}

fn resolve(
    bytes: &[u8],
    scope: &Scope,
    review: &recovery::Review<'_>,
    mut read: impl FnMut(&str) -> Result<Vec<u8>>,
) -> Result<(Layout, Vec<Member>, recovery::Assessment)> {
    let layout = Layout::parse(bytes)?;
    let selected = layout.select(scope)?;
    let mut members = Vec::new();
    let mut total = bytes.len();
    for key in layout
        .programs
        .keys()
        .chain(layout.presets.keys())
        .filter(|k| selected.contains(*k))
    {
        let (file, place) = layout.entry(key);
        let data = read(file).with_context(|| format!("reading deployment source for {key}"))?;
        crate::check_size(&data)?;
        total += data.len();
        ensure!(
            total <= 64 * 1024 * 1024,
            "deployment sources exceed 64 MiB"
        );
        if file.ends_with(".json") {
            crate::device_profile::strict_json(&data)?;
        }
        let inputs = super::Inputs {
            qc_catalog: review.catalog,
            ..Default::default()
        };
        let sound = SoundDefinition::parse_with(key, &data, inputs)
            .with_context(|| format!("validating deployment source for {key}"))?;
        members.push(Member::resolve(&layout, scope, sound, place)?);
    }
    let dependencies = review.deployment(members.iter().map(|m| &m.sound))?;
    Ok((layout, members, dependencies))
}
