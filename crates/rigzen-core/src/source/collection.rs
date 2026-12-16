//! Resolve an explicit, one-setlist collection of independent source files.
//! Program definitions have a single owner even when many presets use them.
use super::{Load, Manual, Source, strict};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Index {
    format: String,
    version: u8,
    channel: u8,
    first_pc: u8,
    programs: Vec<Program>,
    presets: BTreeMap<String, Preset>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Program {
    slot: u8,
    file: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Preset {
    file: String,
    on_load_slot: Option<u8>,
    manual: Option<Manual>,
}

pub struct CollectionReview {
    pub report: Value,
    pub selected: Option<Source>,
    /// One reconstructed file per source. Names never use preset keys or paths.
    pub files: BTreeMap<String, Vec<u8>>,
}

impl CollectionReview {
    /// Review every independent definition once, including unused programs.
    pub fn compatibility(
        &self,
        target: &crate::firmware::Target,
    ) -> Result<crate::firmware::Assessment> {
        let mut inputs = Vec::new();
        for group in ["presets", "programs"] {
            for (key, member) in self.report[group]
                .as_object()
                .context("missing collection group")?
            {
                let candidate = &member["candidate"];
                let gaps = if group == "presets" {
                    let file = candidate["file"]
                        .as_str()
                        .context("missing QC projection name")?;
                    crate::qc::source::Definition::read(
                        self.files.get(file).context("missing QC projection")?,
                    )?
                    .installation_layout_gaps()
                } else {
                    vec![]
                };
                inputs.push((format!("{group}/{key}"), &candidate["dependencies"], gaps));
            }
        }
        Ok(target.assess(inputs))
    }
}

pub(super) fn filename(file: &str) -> Result<()> {
    let stem = file
        .strip_suffix(".json")
        .context("expected an adjacent .json file")?;
    let upper = stem.to_ascii_uppercase();
    ensure!(
        !stem.is_empty()
            && stem.len() <= 240
            && stem
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            && !matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            && !(upper.len() == 4
                && (upper.starts_with("COM") || upper.starts_with("LPT"))
                && upper.as_bytes()[3].is_ascii_digit()),
        "expected a portable adjacent JSON filename"
    );
    Ok(())
}

impl Index {
    fn validate(&self) -> Result<()> {
        ensure!(
            self.format == "rigzen.collection" && self.version == 1,
            "expected Rigzen collection version 1"
        );
        ensure!(
            (1..=16).contains(&self.channel) && self.first_pc < 128,
            "invalid channel or first PC"
        );
        ensure!(
            !self.programs.is_empty() || !self.presets.is_empty(),
            "empty collection"
        );
        ensure!(
            self.presets.len() <= 256 && self.programs.len() <= 99,
            "expected one setlist and playlist"
        );
        let mut slots = BTreeSet::new();
        let mut files = BTreeSet::new();
        for p in &self.programs {
            ensure!((1..=99).contains(&p.slot), "invalid H90 slot {}", p.slot);
            ensure!(
                slots.insert(p.slot),
                "multiple programs for slot {}",
                p.slot
            );
            filename(&p.file)?;
            ensure!(
                files.insert(p.file.to_ascii_lowercase()),
                "reused collection file {}",
                p.file
            );
        }
        for (id, p) in &self.presets {
            ensure!(
                !id.trim().is_empty() && id.trim() == id && !id.chars().any(char::is_control),
                "invalid preset key"
            );
            filename(&p.file)?;
            ensure!(
                files.insert(p.file.to_ascii_lowercase()),
                "reused collection file {}",
                p.file
            );
            ensure!(
                p.on_load_slot.is_some() || p.manual.is_none(),
                "{id} needs an on-load mapping for manual pairing"
            );
            for slot in p.on_load_slot.into_iter().chain(p.manual.map(|m| m.slot)) {
                ensure!(
                    slots.contains(&slot),
                    "{id} needs undeclared program slot {slot}"
                );
            }
        }
        Ok(())
    }
}

/// Read every member once, check all dependencies and only then return a
/// standalone source for the selected key. The caller supplies file access.
/// No member may itself be an index, a pair or an external reference.
pub fn resolve_collection(
    bytes: &[u8],
    select: Option<&str>,
    mut read: impl FnMut(&str) -> Result<Vec<u8>>,
) -> Result<CollectionReview> {
    crate::check_size(bytes)?;
    let strict::Unique(value) = serde_json::from_slice(bytes)?;
    let index: Index = serde_json::from_value(value)?;
    index.validate()?;
    if let Some(key) = select {
        ensure!(index.presets.contains_key(key), "unknown preset key {key}");
    }
    let mut files = BTreeMap::new();
    let mut blockers = BTreeSet::new();
    let mut member = |file: &str, device: &str, output: String| -> Result<(Source, Value)> {
        let source = Source::parse(&read(file)?)?;
        ensure!(source.pairings.is_none(), "expected a single-device source");
        let mut built = source.build()?;
        let key = match device {
            "qc" => "qc-offline.pb",
            "h90" => "h90-offline.pgm90",
            _ => unreachable!(),
        };
        let data = built
            .files
            .remove(key)
            .with_context(|| format!("expected a {device} source in {file}"))?;
        let report = &built.report;
        // The index resolves a load target to one actual source. Checking
        // the physical channel and playlist remains a separate requirement.
        for gap in report["blockers"]
            .as_array()
            .context("missing source blockers")?
        {
            let name = gap.as_str().context("invalid source blocker")?;
            blockers.insert(if name == "external_preset_load_target" {
                "device_midi_channel_and_playlist_mapping".to_owned()
            } else {
                name.to_owned()
            });
        }
        let coverage = &report[device]["coverage"];
        let mut candidate = json!({"file":output,"bytes":data.len(),"sha256":crate::digest(&data),
            "dependencies":report["dependencies"][device],
            "unresolved":coverage["unresolved"]});
        if device == "qc" {
            candidate["rounding_count"] = json!(
                report["qc"]["rounding"]
                    .as_array()
                    .context("missing rounding evidence")?
                    .len()
            );
            candidate["scene_state_proposals"] = coverage["scene_state_proposals"].clone();
            candidate["shared_state_proposals"] = coverage["shared_state_proposals"].clone();
            candidate["catalog"] = coverage["catalog"].clone();
        } else {
            candidate["performance_proposals"] = coverage["performance_proposals"].clone();
        }
        ensure!(
            files.insert(output, data).is_none(),
            "repeated candidate filename"
        );
        Ok((source, candidate))
    };
    let mut programs = BTreeMap::new();
    let mut playlist = BTreeMap::new();
    let mut usage = BTreeMap::<u8, Vec<Value>>::new();
    for p in &index.programs {
        let (source, candidate) =
            member(&p.file, "h90", format!("h90-{:02}-offline.pgm90", p.slot))
                .with_context(|| format!("checking {}", p.file))?;
        let fingerprint = crate::digest(&serde_json::to_vec(&source)?);
        let definition = source
            .h90
            .with_context(|| format!("expected an H90 program in {}", p.file))?;
        playlist.insert(
            p.slot,
            json!({"file":p.file,"name":definition.name,
            "definition_sha256":fingerprint,"candidate":candidate}),
        );
        programs.insert(p.slot, definition);
    }
    let mut selected = None;
    let mut presets = BTreeMap::new();
    for (i, (id, p)) in index.presets.into_iter().enumerate() {
        let (source, candidate) = member(&p.file, "qc", format!("qc-{:03}-offline.pb", i + 1))
            .with_context(|| format!("checking {}", p.file))?;
        let qc = source
            .qc
            .with_context(|| format!("expected a QC preset in {}", p.file))?;
        if p.on_load_slot.is_none() {
            ensure!(
                qc.midi.on_load.is_empty()
                    && qc.midi.general.is_empty()
                    && qc.midi.general_v2.is_empty(),
                "{id} has MIDI messages without a declared on-load slot"
            );
        }
        let load = p.on_load_slot.map(|slot| Load {
            channel: index.channel,
            first_pc: index.first_pc,
            slot,
        });
        let rig = Source::assemble(
            Some(qc),
            p.on_load_slot.map(|s| programs[&s].clone()),
            p.manual.map(|m| programs[&m.slot].clone()),
            load,
            p.manual,
        )
        .with_context(|| format!("resolving {id}"))?;
        let bytes = serde_json::to_vec(&rig)?;
        crate::check_size(&bytes)?;
        if let Some(pairs) = &rig.pairings {
            usage.entry(pairs.on_preset_load.slot).or_default().push(json!({
                "preset":id,"role":"on_preset_load","scene":pairs.default_scene,"program_change":pairs.program_change
            }));
            if let Some(m) = pairs.manual {
                usage
                    .entry(m.slot)
                    .or_default()
                    .push(json!({"preset":id,"role":"manual","scene":m.scene}));
            }
        }
        presets.insert(
            id.clone(),
            json!({"file":p.file,"pairings":rig.pairings,"candidate":candidate,
            "definition_sha256":crate::digest(&bytes)}),
        );
        if Some(id.as_str()) == select {
            selected = Some(rig);
        }
    }
    for (&slot, program) in &mut playlist {
        let users = usage.remove(&slot).unwrap_or_default();
        program["shared"] = json!(users.len() > 1);
        program["users"] = json!(users);
    }
    let mut report = json!({"format":"rigzen.collection-check","version":1,
        "blockers":blockers,"candidate_count":files.len(),
        "offline_only":true,"hardware_ready":false,
        "channel":index.channel,"first_pc":index.first_pc,"presets":presets,"programs":playlist});
    report["collection_sha256"] = json!(crate::digest(&serde_json::to_vec(&report)?));
    Ok(CollectionReview {
        report,
        selected,
        files,
    })
}
