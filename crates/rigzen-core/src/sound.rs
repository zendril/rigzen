//! Desired sound state, independent of any device, journal or write permit.
//! This is a projection of existing definitions. It is deliberately not a new
//! authoring format. Always edit and validate the player's original document.
use crate::{digest, h90, qc, source, tone};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

mod adapters;
pub mod deployment;
mod reconstruction;
pub mod recovery;
mod replacement;
pub(crate) mod revision;
pub mod session;
pub use reconstruction::{Reconstruction, Requirement, Status};
pub use replacement::{rehearse_h90, rehearse_qc};
#[cfg(test)]
mod tests;

const VERSION: u8 = 1;

/// A stable key owned by the private library. Neither name nor slot is a key.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct SoundId(String);

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct RevisionId(String);

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct DestinationId(String);

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    Qc,
    H90,
    Paired,
}

/// A declared mapping, never the identity of an observed unit or an approval.
#[derive(Serialize)]
pub struct Destination {
    pub id: DestinationId,
    pub on_preset_load: source::Load,
    pub manual_slot: Option<u8>,
}

/// Optional caller-supplied validation inputs. None of these are stored in a sound.
/// Select catalog or native library mode explicitly, just as in the authoring tools.
#[derive(Default)]
pub struct Inputs<'a> {
    pub qc_catalog: Option<&'a qc::Catalog>,
    pub microphones: Option<&'a tone::MicMap>,
    pub h90_library: Option<&'a h90::tone::NativeLibrary>,
    pub h90_directory: Option<&'a h90::install::WorkingObservation>,
}

/// Complete device definitions retain the original typed topology, controls,
/// performance mappings and protected fields. Only the paired load message
/// is factored out. Its sparse index is musical structure, its PC is derived.
#[derive(Serialize)]
pub(crate) struct Resolved {
    pub qc: Option<qc::source::Definition>,
    pub h90: Option<h90::source::Definition>,
    pub manual_h90: Option<h90::source::Definition>,
    pub link: Option<Link>,
}

#[derive(Serialize)]
pub(crate) struct Link {
    pub midi_index: usize,
    pub manual_scene: Option<char>,
}

pub(crate) struct ResolvedSource {
    pub configuration: Resolved,
    pub destination: Option<(source::Load, Option<u8>)>,
    pub report: Value,
    pub capabilities: Value,
}

/// Keep sparse intent sparse. Insertion defaults, private library defaults and
/// working values must never be filled from a simulation or an unrelated sound.
#[derive(Serialize)]
#[serde(tag = "kind", content = "settings", rename_all = "snake_case")]
enum Configuration {
    Resolved(Box<Resolved>),
    H90Program(Box<h90::tone::PortableProgram>),
    QcOverrides(Box<tone::Document>),
    H90Overrides {
        program: Box<h90::tone::Tone>,
        live: Option<Vec<h90::install::LiveChange>>,
    },
}

/// The configuration is immutable once assessed. The serialized projection
/// is private and can contain names, reference pins and asset requirements.
#[derive(Serialize)]
pub struct SoundDefinition {
    schema_version: u8,
    logical_id: SoundId,
    revision: RevisionId,
    name: Option<String>,
    target: Target,
    configuration: Configuration,
    destination: Option<Destination>,
    dependencies: Value,
    /// Authored paths are explicit unless listed here or in requirements.
    /// Paths use the source document's control names and JSON Pointer escaping.
    inherited: BTreeMap<String, Value>,
    reconstruction: Reconstruction,
}

impl SoundDefinition {
    pub fn parse(key: &str, bytes: &[u8]) -> Result<Self> {
        Self::parse_with(key, bytes, Inputs::default())
    }

    pub fn parse_with(key: &str, bytes: &[u8], inputs: Inputs<'_>) -> Result<Self> {
        ensure!(
            !key.is_empty() && key.trim() == key && !key.chars().any(char::is_control),
            "expected a nonempty, trimmed library key"
        );
        crate::check_size(bytes)?;
        let parts = adapters::read(bytes, inputs)?;
        // The digest is scoped to this semantic projection only. Legacy native,
        // journal, preview and approval digests still use their original bytes.
        let mut semantic = serde_json::to_value(&parts.configuration)?;
        semantic.sort_all_objects();
        let revision = RevisionId(fingerprint("revision", &semantic)?);
        let destination = parts
            .destination
            .map(|(load, manual_slot)| -> Result<_> {
                Ok(Destination {
                    id: DestinationId(fingerprint("destination", &(load, manual_slot))?),
                    on_preset_load: load,
                    manual_slot,
                })
            })
            .transpose()?;
        Ok(Self {
            schema_version: VERSION,
            logical_id: SoundId(key.to_owned()),
            revision,
            name: parts.name,
            target: parts.target,
            configuration: parts.configuration,
            destination,
            dependencies: parts.dependencies,
            inherited: parts.inherited,
            reconstruction: parts.reconstruction,
        })
    }

    /// Recreate identity-free files from the typed state alone. This can
    /// neither promote a sparse draft nor select or authorize a device.
    pub fn rebuild(&self) -> Result<source::Built> {
        ensure!(
            self.reconstruction.status == Status::Portable,
            "resolve the sound's reconstruction requirements first"
        );
        let built = match &self.configuration {
            Configuration::Resolved(config) => {
                source::Source::from_sound(config, self.destination())?.build()?
            }
            Configuration::H90Program(program) => program.build()?,
            _ => anyhow::bail!("missing resolved device configuration"),
        };
        ensure!(
            built.files.len() == self.reconstruction.native_sha256.len(),
            "the rebuilt role count changed"
        );
        for (role, expected) in &self.reconstruction.native_sha256 {
            ensure!(
                built.report[role]["sha256"] == *expected,
                "rebuilding changed {role}"
            );
        }
        Ok(built)
    }

    pub fn logical_id(&self) -> &SoundId {
        &self.logical_id
    }
    pub fn revision(&self) -> &RevisionId {
        &self.revision
    }
    pub fn destination(&self) -> Option<&Destination> {
        self.destination.as_ref()
    }
    pub fn target(&self) -> &Target {
        &self.target
    }
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }
    pub fn inherited(&self) -> &BTreeMap<String, Value> {
        &self.inherited
    }
    pub fn dependencies(&self) -> &Value {
        &self.dependencies
    }
    pub fn reconstruction(&self) -> &Reconstruction {
        &self.reconstruction
    }
}

fn fingerprint(scope: &str, value: &impl Serialize) -> Result<String> {
    Ok(digest(&serde_json::to_vec(&(
        "rigzen.sound",
        VERSION,
        scope,
        value,
    ))?))
}

pub(crate) fn path_key(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}
