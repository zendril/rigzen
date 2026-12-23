//! Standalone, identity-free sources for offline reconstruction. Source
//! compilation accepts no native reference, device, path or fallback template.
use crate::{Rig, digest, h90, qc};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

mod add;
pub use add::Addition;
mod arrange;
pub use arrange::{Arrangement, arrange};
mod author;
pub(crate) use author::change_document;
mod capabilities;
mod collection;
mod compare;
mod compose;
pub use compare::RevisionSnapshot;
mod example;
pub use example::{example, example_yaml};
mod install;
pub use install::{
    CheckedPrograms, InstalledPrograms, Installer, ManualAnchor, ManualPhase, QcPlan, Rehearsal,
    RigConfirmation, RigPlan, RigTargets,
};
mod review;
pub(crate) mod strict;
mod variation;
pub(crate) use collection::filename as member_filename;
pub use collection::{CollectionReview, convert_collection, resolve_collection};
pub use review::{Adaptation, Revision, Session};
#[cfg(test)]
mod tests;

const FORMAT: &str = "rigzen.source";

/// One display-unit override in a conversational revision. The full list
/// is validated together before a preview or any working operation.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Adjustment {
    pub at: String,
    pub control: String,
    pub value: Value,
    pub scene: Option<char>,
}

impl Adjustment {
    /// Bare labels stay strings. Structured values must not lose duplicate
    /// keys before the model-specific checks can examine them.
    pub fn literal(value: String) -> Result<Value> {
        if value.trim_start().starts_with(['{', '[']) {
            return change_document(value.as_bytes());
        }
        Ok(serde_json::from_str(&value).unwrap_or(Value::String(value)))
    }

    pub fn parse_list(bytes: &[u8]) -> Result<Vec<Self>> {
        change_document(bytes)
    }
}

/// The accepted definition stays authoritative. The proposal covers every
/// pending control or none, and grants no approval for edits or persistence.
pub(crate) fn manual_proposal(candidate: Result<String>) -> Value {
    match candidate {
        Ok(yaml) => json!({"status":"proposed","yaml":yaml,"request_count":0,
            "observation":"last_verified","requires_fresh_preview":true,
            "applied":false,"device_access":false,"approved":false}),
        Err(e) => json!({"status":"blocked","reason":format!("{e:#}"),
            "observation":"last_verified","applied":false,"device_access":false,"approved":false}),
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    format: String,
    version: u8,
    dependencies: Value,
    protected_sha256: String,
    qc: Option<qc::source::Definition>,
    h90: Option<h90::source::Definition>,
    manual_h90: Option<h90::source::Definition>,
    pairings: Option<Pairings>,
}

pub struct Built {
    pub files: BTreeMap<&'static str, Vec<u8>>,
    pub report: Value,
}

/// The slot is a logical destination for review, never permission to write.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Manual {
    pub scene: char,
    pub slot: u8,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Load {
    pub channel: u8,
    pub first_pc: u8,
    pub slot: u8,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pairings {
    on_preset_load: Load,
    default_scene: char,
    midi_index: usize,
    program_change: u8,
    manual: Option<Manual>,
}

impl Pairings {
    fn from_preset(q: &qc::source::Definition, load: Load, manual: Option<Manual>) -> Result<Self> {
        let expected = load.message()?;
        ensure!(
            q.midi.on_load.len() == 1 && q.midi.general.is_empty() && q.midi.general_v2.is_empty(),
            "paired source requires one unambiguous preset-load message"
        );
        let (&index, m) = q
            .midi
            .on_load
            .first_key_value()
            .context("missing preset-load message")?;
        ensure!(
            *m == expected,
            "preset-load PC, banks, channel or program slot disagree"
        );
        if let Some(other) = manual {
            ensure!(
                q.scenes.contains_key(&other.scene)
                    && (1..=99).contains(&other.slot)
                    && other.slot != load.slot,
                "invalid manual scene or overlapping program slot"
            );
        }
        Ok(Self {
            on_preset_load: load,
            default_scene: q.default_scene,
            midi_index: index,
            program_change: m.param3 as u8,
            manual,
        })
    }
}

impl Source {
    pub(crate) fn from_qc(definition: qc::source::Definition) -> Result<Self> {
        Self::assemble(Some(definition), None, None, None, None)
    }

    pub fn draft(
        qc: Option<&[u8]>,
        h90: Option<&[u8]>,
        manual_h90: Option<&[u8]>,
        load: Option<Load>,
        manual: Option<Manual>,
    ) -> Result<Self> {
        let qc = qc.map(qc::source::Definition::read).transpose()?;
        let h90 = h90.map(h90::source::Definition::read).transpose()?;
        let manual_h90 = manual_h90.map(h90::source::Definition::read).transpose()?;
        Self::assemble(qc, h90, manual_h90, load, manual)
    }

    fn assemble(
        qc: Option<qc::source::Definition>,
        h90: Option<h90::source::Definition>,
        manual_h90: Option<h90::source::Definition>,
        load: Option<Load>,
        manual: Option<Manual>,
    ) -> Result<Self> {
        let pairings = if let Some(load) = load {
            Some(Pairings::from_preset(
                qc.as_ref().context("paired sources need a QC preset")?,
                load,
                manual,
            )?)
        } else {
            ensure!(
                manual.is_none(),
                "manual pairing requires a primary pairing"
            );
            None
        };
        let mut source = Self {
            format: FORMAT.into(),
            version: 1,
            dependencies: Value::Null,
            protected_sha256: String::new(),
            qc,
            h90,
            manual_h90,
            pairings,
        };
        source.check_pairings()?;
        source.dependencies = source.manifest()?;
        source.protected_sha256 = source.protected()?;
        Ok(source)
    }

    fn check_pairings(&self) -> Result<()> {
        ensure!(self.qc.is_some() || self.h90.is_some(), "empty source");
        ensure!(
            (self.qc.is_some() && self.h90.is_some()) == self.pairings.is_some(),
            "combined sources require an explicit preset-load pairing"
        );
        ensure!(
            self.pairings.as_ref().and_then(|p| p.manual).is_some() == self.manual_h90.is_some(),
            "manual pairing and program must be supplied together"
        );
        if let Some(p) = &self.pairings {
            let expected =
                Pairings::from_preset(self.qc.as_ref().unwrap(), p.on_preset_load, p.manual)?;
            ensure!(
                expected.default_scene == p.default_scene
                    && expected.midi_index == p.midi_index
                    && expected.program_change == p.program_change,
                "stale QC scene or MIDI dependency"
            );
        }
        Ok(())
    }

    fn manifest(&self) -> Result<Value> {
        Ok(json!({
            "qc":self.qc.as_ref().map(|q|q.dependencies()).transpose()?,
            "h90":self.h90.as_ref().map(|h|h.dependencies()),
            "manual_h90":self.manual_h90.as_ref().map(|h|h.dependencies())
        }))
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        crate::check_size(bytes)?;
        if h90::tone::Tone::recognizes(bytes) {
            let program = h90::tone::Tone::parse(bytes)?.definition()?;
            return Self::assemble(None, Some(program), None, None, None);
        }
        if bytes.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
            return Self::from_yaml(bytes);
        }
        let strict::Unique(input) = serde_json::from_slice(bytes)?;
        let source: Self = serde_json::from_value(input.clone())?;
        strict::check_keys(&input, &serde_json::to_value(&source)?)?;
        ensure!(
            source.format == FORMAT && source.version == 1,
            "expected Rigzen source version 1"
        );
        Ok(source)
    }

    pub fn json(&self) -> Result<Vec<u8>> {
        let bytes = serde_json::to_vec_pretty(self)?;
        Self::parse(&bytes)?.build()?;
        Ok(bytes)
    }

    /// Consume a checked source, separating only the verified load message.
    /// Independent QC MIDI, including an explicit PC zero, stays intact.
    pub(crate) fn into_sound(mut self) -> Result<crate::sound::ResolvedSource> {
        let report = self.build()?.report;
        let capabilities = self.capabilities(&report, true)?;
        let mut destination = None;
        let link = self.pairings.map(|pair| {
            if let Some(qc) = &mut self.qc {
                qc.midi.on_load.remove(&pair.midi_index);
            }
            destination = Some((pair.on_preset_load, pair.manual.map(|m| m.slot)));
            crate::sound::Link {
                midi_index: pair.midi_index,
                manual_scene: pair.manual.map(|m| m.scene),
            }
        });
        let configuration = crate::sound::Resolved {
            qc: self.qc,
            h90: self.h90,
            manual_h90: self.manual_h90,
            link,
        };
        Ok(crate::sound::ResolvedSource {
            configuration,
            destination,
            report,
            capabilities,
        })
    }

    /// Reinsert only the paired message removed by into_sound. The normal
    /// source checks still own the pairing, manifest and protected fields.
    pub(crate) fn from_sound(
        sound: &crate::sound::Resolved,
        destination: Option<&crate::sound::Destination>,
    ) -> Result<Self> {
        let mut qc = sound.qc.clone();
        let (load, manual) = match (&sound.link, destination) {
            (None, None) => (None, None),
            (Some(link), Some(dest)) => {
                let load = dest.on_preset_load;
                let messages = &mut qc.as_mut().context("missing paired QC")?.midi.on_load;
                ensure!(
                    messages.insert(link.midi_index, load.message()?).is_none(),
                    "paired MIDI location is occupied"
                );
                let manual = link
                    .manual_scene
                    .zip(dest.manual_slot)
                    .map(|(scene, slot)| Manual { scene, slot });
                (Some(load), manual)
            }
            _ => anyhow::bail!("missing or unexpected paired destination"),
        };
        Self::assemble(
            qc,
            sound.h90.clone(),
            sound.manual_h90.clone(),
            load,
            manual,
        )
    }

    // A checksum for accidental changes to observations without a proven
    // edit conversion. No original file digest or device identity is needed.
    fn protected(&self) -> Result<String> {
        let mut data = serde_json::to_value(self)?;
        data["protected_sha256"] = Value::Null;
        if let Some(q) = &self.qc {
            data["qc"] = q.protected()?;
        }
        for key in ["h90", "manual_h90"] {
            for side in ["a", "b"] {
                if let Some(values) = data
                    .pointer_mut(&format!("/{key}/{side}/algorithm/controls"))
                    .and_then(Value::as_object_mut)
                {
                    for value in values.values_mut() {
                        *value = Value::Null;
                    }
                }
            }
        }
        Ok(digest(&serde_json::to_vec(&data)?))
    }

    pub fn build(&self) -> Result<Built> {
        self.check_pairings()?;
        ensure!(
            self.protected_sha256 == self.protected()?,
            "protected source settings changed"
        );
        ensure!(
            self.dependencies == self.manifest()?,
            "source dependency manifest mismatch"
        );
        let mut files = BTreeMap::new();
        let mut blockers = vec!["external_dependency_availability", "device_save_and_recall"];
        let mut report = json!({"format":"rigzen.source-check","version":1,"offline_only":true,
            "definition_sha256":digest(&serde_json::to_vec(self)?),
            "hardware_ready":false,"dependencies":self.dependencies,"pairings":self.pairings});
        if let Some(definition) = &self.qc {
            let data = definition.encode()?;
            let mut fresh = qc::source::Definition::read(&data)?;
            let rounding = definition.check_readback(&mut fresh)?;
            ensure!(fresh.encode()? == data, "QC offline round trip failed");
            let patch = Rig::inspect(Some(&data), None)?.qc_patch(None)?;
            // Inspection patches omit topology, tempo and pairing details that
            // the source represents. Distinguish edit gaps from lost data.
            let coverage = &patch["coverage"];
            let controls = patch["qc"]["controls"]
                .as_object()
                .context("missing QC controls")?;
            let mut reviewable = std::collections::BTreeSet::new();
            let mut shared = std::collections::BTreeSet::new();
            fresh.visit_states(|key, _, _, scene, _| {
                if scene.is_some() {
                    reviewable.insert(key.to_owned());
                } else {
                    shared.insert(key.to_owned());
                }
                Ok(())
            })?;
            if coverage["catalog"]["unknown_models"] != json!({})
                || coverage["catalog"]["missing_parameters"] != json!([])
            {
                blockers.push("unverified_qc_model_layouts");
            }
            let mut protected = BTreeMap::new();
            for (address, item) in controls {
                if item["recipe_covered"] != true {
                    protected.insert(
                        address,
                        json!({"name":item["name"],"model":item["model"],
                        "kind":item["kind"],"reason":item["reason"],"editable":false}),
                    );
                }
            }
            report["qc"] = json!({"name":definition.name,"default_scene":definition.default_scene,"rounding":rounding,
            "bytes":data.len(),"sha256":digest(&data),"coverage":{
                "schema_1":coverage["schema_1"],"protected_controls":protected,
                "scene_state_proposals":reviewable,"shared_state_proposals":shared,"catalog":coverage["catalog"],
                "unresolved":coverage["unresolved"],
                "unknown_bypass_assignment":coverage["unknown_bypass_assignment"],
                "scene_count":definition.scenes.len(),
                "stomps":patch["qc"]["stomps"]["assignments"],
                "topology_preserved":true,"tempo_program_preserved":true,
                "protected":["routing","stomps","expression","tempo","midi","scene_metadata"]
            }});
            files.insert("qc-offline.pb", data);
            blockers.push("qc_identity_and_device_import");
            if self.pairings.is_none() && !definition.midi.on_load.is_empty() {
                blockers.push("external_preset_load_target");
            }
        }
        for (key, name, definition) in [
            ("h90", "h90-offline.pgm90", &self.h90),
            ("manual_h90", "manual-h90-offline.pgm90", &self.manual_h90),
        ] {
            let Some(definition) = definition else {
                continue;
            };
            let data = definition.encode()?;
            let patch = Rig::inspect(None, Some(&data))?.h90_patch()?;
            let coverage = &patch["coverage"];
            report[key] = json!({"name":definition.name,"bytes":data.len(),"sha256":digest(&data),
            "routing":patch["h90"]["routing"],"assignments":patch["h90"]["assignments"],
            "coverage":{"schema_1":coverage["schema_1"],"protected_algorithm_fields":coverage["schema_1_extra_fields"],
                "observed_assignments":coverage["observed_assignments"],"editable_assignments":0,
                "performance_proposals":definition.performance_controls().into_keys().collect::<Vec<_>>(),
                "unresolved":coverage["unresolved"],"protected":["routing","properties","targets","assignments"]
            }});
            files.insert(name, data);
        }
        if self.h90.is_some() {
            blockers.push("h90_placeholder_references_and_device_import");
        }
        if self.pairings.is_some() {
            blockers.push("device_midi_channel_and_playlist_mapping");
        }
        report["blockers"] = json!(blockers);
        Ok(Built { files, report })
    }
}
