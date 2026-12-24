//! Portable, read-only declaration snapshots. They cannot be used as target
//! evidence by the installer or change any permissions in the reviewed registry.
use super::{Index, impact};
use crate::{
    firmware::COROS,
    qc::{catalog_mic::Menu, models, wire},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

mod author;
pub(in crate::qc) use author::SessionControls;
pub(crate) use author::Trial;
mod domain;
mod mic_starts;

const FORMAT: &str = "rigzen.qc-catalog";
const VERSION: u8 = 1;
const DEVICE: &str = "quad_cortex_full_size";
pub(super) const MODEL_FIELDS: &[&str] = &[
    "hidden",
    "internal",
    "replaces",
    "sidechain",
    "sidechain_in",
    "secondary_stomp_parameter",
];
pub(super) const PARAM_FIELDS: &[&str] = &[
    "min",
    "max",
    "units",
    "skew",
    "steps",
    "stepNames",
    "toggleOn",
    "toggleOff",
    "toggleStep",
    "min_string",
    "max_string",
    "mid_string",
    "showAsInteger",
    "hidden",
    "displayPos",
    "linkedSceneMode",
    "expAssignable",
    "dynamic",
    "xValues",
    "yValues",
];

type Fields = BTreeMap<String, String>;

#[derive(Serialize, Deserialize, Copy, Clone, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Origin {
    Declared,
    Handshake,
    TargetArchive,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    format: String,
    version: u8,
    device: String,
    firmware: String,
    firmware_source: Origin,
    definitions: Index,
    sha256: String,
}

/// Only construct from a bounded repository or a checked v1 document.
pub struct Catalog(
    Document,
    BTreeMap<u32, Measurement>,
    Option<String>,
    Option<crate::qc::AssetLibrary>,
    StructuralEvidence,
    // Kept outside the portable declarations and their fingerprint.
    BTreeMap<u32, BTreeMap<usize, Menu>>,
    TrialDetails,
    // Complete, selector-specific Multivoicer trials on this QC only.
    BTreeMap<String, SelectorTrial>,
    // Same completed v6 trial for a model, its shared mode and a dependent.
    BTreeMap<(u32, usize, usize), String>,
);

#[derive(Default)]
struct TrialDetails {
    // Preserve the exact inputs in replay order for private qualification.
    // Neither these digests nor measured permissions enter the portable file.
    reviews: Vec<[String; 2]>,
    // Pinned Off-grid digests from fully replayed, discarded sidechain trials.
    sidechains: BTreeMap<u32, [u8; 32]>,
    // A hidden control needs its complete v17 or v19 parent and a
    // separate v22 reversal of every listed address on the same QC.
    hidden: BTreeMap<u32, HiddenTrial>,
    // No permission follows from generic insertion observations or old mic menus.
    cabinets: BTreeSet<u32>,
    // Two independent restorations must agree on the complete cell and mask.
    // A conflict remains a veto, without changing older trial permissions.
    polarity_starts: BTreeMap<(u32, u8), Option<PolarityStart>>,
    // Only complete, independent v9 and v11 runs can qualify a v21 preview.
    mic_starts: BTreeMap<u8, Option<mic_starts::Start>>,
    measured_mic: Option<u32>,
    // Complete v6 reversals including temporary activation of this exact
    // parent. Stored separately from parents active at insertion.
    activated_pairs: BTreeMap<(u32, usize, usize), String>,
    // An observed child value in a v6 trial never proves a child edit.
    two_switch_starts: BTreeMap<(u32, usize), (String, BTreeSet<u32>)>,
    two_switch_reversals: BTreeMap<(u32, usize), String>,
    // Different plugin availability can change the initial mask. Keep all
    // observations and never derive an edit or license from any of them.
    initial_bypass: BTreeMap<u32, BTreeSet<bool>>,
    parameters: BTreeSet<(u32, usize)>,
    // A completed scene SYNC trial also pins two untouched shared settings.
    sync_children: BTreeMap<u32, [String; 2]>,
    // Read-only insertion guards for v20. Capturing a value never grants
    // permission to edit the corresponding time, note or companion mode.
    sync_starts: BTreeMap<u32, (String, BTreeMap<usize, u32>)>,
    sync_groups: BTreeSet<u32>,
    // V6 reversals pin each dependent's native bits. Independent v23 and
    // v26 trials can cover distinct parents on the same model.
    parent_starts: BTreeMap<(u32, usize), (String, BTreeMap<usize, u32>)>,
    parent_scenes: BTreeMap<(u32, usize), ParentScene>,
    // Model to independently tested block-bypass assignment address.
    bypass: BTreeMap<u32, usize>,
}

struct ParentScene {
    // Repeated native names get unique generated keys, including on v23.
    key: String,
    // A multi-position selector only qualifies the two tested labels.
    choices: Option<[Value; 2]>,
}

struct PolarityStart {
    approval: String,
    observed_us: u64,
    fingerprints: [String; 2],
}

struct HiddenTrial {
    version: u8,
    approval: String,
    scenes: bool,
}

#[derive(Default)]
struct StructuralEvidence {
    serial: BTreeSet<crate::qc::wire::StructuralTest>,
    parallel: BTreeSet<crate::qc::wire::StructuralTest>,
}

struct SelectorTrial {
    off_restored: bool,
    journal: String,
    direct_restored: bool,
}

#[derive(Default)]
pub(crate) struct Measurement {
    pub(crate) bypass: bool,
    pub(crate) settings: BTreeMap<String, Value>,
    pub(crate) defaults: BTreeMap<String, Value>,
}

impl Measurement {
    fn disagreements(&self) -> usize {
        self.defaults
            .values()
            .filter(|d| d["matches_declaration"] == false)
            .count()
    }
}

fn version(s: &str) -> bool {
    // Keep the suffix in the catalog identity. Only numeric syntax is shared
    // with a final release, never permissions or compatibility.
    let s = s.strip_suffix("-beta").unwrap_or(s);
    s.split('.').count() == 3
        && s.split('.')
            .all(|n| n.parse::<u16>().is_ok_and(|i| i.to_string() == n))
}

fn text(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 256 && !s.chars().any(char::is_control)
}

fn valid_fields(map: &Fields, allowed: &[&str]) -> bool {
    map.iter().all(|(k, v)| {
        allowed.contains(&k.as_str()) && v.len() <= 16384 && !v.chars().any(char::is_control)
    })
}

impl Document {
    fn check(&self) -> Result<String> {
        ensure!(
            self.format == FORMAT && self.version == VERSION && self.device == DEVICE,
            "unsupported QC catalog format, version or device"
        );
        ensure!(
            version(&self.firmware),
            "expected an exact CorOS release (x.y.z)"
        );
        let d = &self.definitions;
        ensure!(
            (1..=512).contains(&d.categories.len()) && (1..=8192).contains(&d.models.len()),
            "invalid QC catalog size"
        );
        for c in d.categories.values() {
            ensure!(
                c.name.as_deref().is_none_or(text) && c.hidden.as_deref().is_none_or(text),
                "invalid QC category"
            );
        }
        let mut count = 0;
        for (&id, m) in &d.models {
            ensure!(
                id > 0
                    && text(&m.name)
                    && d.categories.contains_key(&m.category)
                    && m.plugin.is_some() == m.sku.is_some()
                    && valid_fields(&m.metadata, MODEL_FIELDS)
                    && m.params.len() <= 512,
                "invalid QC catalog model"
            );
            for p in &m.params {
                ensure!(
                    text(&p.name)
                        && text(&p.kind)
                        && valid_fields(&p.fields, PARAM_FIELDS)
                        && p.replace.as_deref().is_none_or(text)
                        && p.default
                            .as_ref()
                            .is_none_or(|v| v.len() <= 16384 && !v.chars().any(char::is_control)),
                    "invalid QC catalog parameter"
                );
            }
            count += m.params.len();
        }
        ensure!((1..=32768).contains(&count), "invalid QC parameter count");
        // Cover the release and provenance as well as the sorted declaration projection.
        Ok(crate::digest(&serde_json::to_vec(&(
            &self.format,
            self.version,
            &self.device,
            &self.firmware,
            self.firmware_source,
            d,
        ))?))
    }
}

#[test]
fn private_replays_distinguish_the_plan_and_journal_without_changing_the_catalog() -> Result<()> {
    let raw = super::tests::verification_catalog();
    let mut book = Catalog::from_target(&raw)?;
    let original = book.draft_sha().to_owned();
    book.bind_review(b"one", b"first");
    book.bind_review(b"one", b"second");
    book.bind_review(b"two", b"first");
    let rows = book.trial_reviews();
    assert_eq!(rows.len(), 3);
    assert_ne!(rows[0], rows[1]);
    assert_ne!(rows[0], rows[2]);
    assert_eq!(book.draft_sha(), original);
    Ok(())
}

#[test]
fn inventory_compares_handshake_and_target_declarations_after_origin_checks() -> Result<()> {
    let raw = super::tests::verification_catalog();
    let handshake = Catalog::decode(&raw, COROS, Origin::Handshake)?;
    let target = Catalog::from_target(&raw)?;
    assert_ne!(handshake.draft_sha(), target.draft_sha());
    assert_eq!(handshake.inventory_scope()?, target.inventory_scope()?);
    assert_eq!(Catalog::import(&raw, COROS)?.inventory_scope()?.0, None);
    Ok(())
}

impl Catalog {
    /// Offline imports have an operator-supplied firmware label. The XML has no firmware field.
    pub fn import(bytes: &[u8], firmware: &str) -> Result<Self> {
        Self::decode(bytes, firmware, Origin::Declared)
    }

    pub fn from_hid(bytes: &[u8], firmware: &str) -> Result<Self> {
        Self::import(&wire::recorded_catalog(bytes)?, firmware)
    }

    /// Caller has checked the archive against the supported target profile.
    pub fn from_target(bytes: &[u8]) -> Result<Self> {
        Self::decode(bytes, COROS, Origin::TargetArchive)
    }

    pub fn capture(transport: &mut impl wire::Transport) -> Result<Self> {
        let bytes = wire::read_model_repo(transport)?;
        Self::decode(&bytes, COROS, Origin::Handshake)
    }

    fn decode(bytes: &[u8], firmware: &str, origin: Origin) -> Result<Self> {
        let mut d = Document {
            format: FORMAT.into(),
            version: VERSION,
            device: DEVICE.into(),
            firmware: firmware.into(),
            firmware_source: origin,
            definitions: Index::parse(bytes)?,
            sha256: String::new(),
        };
        d.sha256 = d.check()?;
        Ok(Self::declarations(d))
    }

    pub fn load(bytes: &[u8]) -> Result<Self> {
        crate::check_size(bytes)?;
        let d: Document = serde_json::from_slice(bytes).context("invalid QC catalog file")?;
        ensure!(d.sha256 == d.check()?, "QC catalog checksum mismatch");
        Ok(Self::declarations(d))
    }

    fn declarations(d: Document) -> Self {
        Self(
            d,
            BTreeMap::new(),
            None,
            None,
            StructuralEvidence::default(),
            BTreeMap::new(),
            TrialDetails::default(),
            BTreeMap::new(),
            BTreeMap::new(),
        )
    }

    pub fn with_library(mut self, bytes: &[u8]) -> Result<Self> {
        let library = crate::qc::AssetLibrary::load(bytes)?;
        self.check_trial_device(&library.device_sha256)?;
        ensure!(
            library.catalog_sha256 == self.target_sha()?,
            "library requires a matching QC target or handshake catalog"
        );
        self.3 = Some(library);
        Ok(self)
    }

    pub fn library(&self) -> Option<&crate::qc::AssetLibrary> {
        self.3.as_ref()
    }

    pub(in crate::qc) fn target_sha(&self) -> Result<String> {
        ensure!(
            self.0.firmware_source != Origin::Declared && self.0.firmware == COROS,
            "a QC target or handshake catalog is required"
        );
        Ok(crate::digest(&serde_json::to_vec(&(
            &self.0.format,
            self.0.version,
            &self.0.device,
            &self.0.firmware,
            Origin::TargetArchive,
            &self.0.definitions,
        ))?))
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        let bytes = serde_json::to_vec(&self.0)?;
        crate::check_size(&bytes)?;
        Ok(bytes)
    }

    fn header(&self) -> Value {
        json!({"format":self.0.format, "version":self.0.version, "device":self.0.device,
            "firmware":self.0.firmware, "firmware_source":self.0.firmware_source, "sha256":self.0.sha256,
            "registry_firmware":COROS, "license_confirmed":false, "installed_assets_verified":false,
            "insertion_defaults_verified":false, "device_write_allowed":false})
    }

    // Evidence is local to one invocation. It is never included in the
    // declaration file, draft fingerprint, control permissions or encoders.
    pub(in crate::qc) fn add_observations(
        &mut self,
        digest: &str,
        device: &str,
        rows: BTreeMap<u32, Measurement>,
    ) -> Result<()> {
        let target = self.target_sha()?;
        ensure!(
            target == digest,
            "QC trial declarations differ or catalog lacks QC provenance"
        );
        self.check_trial_device(device)?;
        for (id, observation) in &rows {
            if let Some(known) = self.1.get(id) {
                ensure!(
                    observation.defaults == known.defaults
                        && observation
                            .settings
                            .iter()
                            .all(|(k, v)| known.settings.get(k).is_none_or(|x| x == v)),
                    "conflicting QC observations for model {id}"
                );
            }
        }
        self.2 = Some(device.to_owned());
        for (id, observation) in rows {
            let current = self.1.entry(id).or_default();
            current.settings.extend(observation.settings);
            current.bypass |= observation.bypass;
            current.defaults = observation.defaults;
        }
        Ok(())
    }

    pub fn structure_verified(&self, kind: crate::qc::wire::StructuralTest) -> bool {
        self.4.serial.contains(&kind)
    }

    pub fn verified_structural_operations(&self) -> &BTreeSet<crate::qc::wire::StructuralTest> {
        &self.4.serial
    }

    /// A proof on a serial row cannot authorize a change on a split grid.
    pub fn verified_parallel_structural_operations(
        &self,
    ) -> BTreeSet<crate::qc::wire::StructuralTest> {
        use crate::qc::wire::StructuralTest::{Collapse, Move, Remove, Transfer};
        let mut paired: BTreeSet<_> = self
            .4
            .serial
            .intersection(&self.4.parallel)
            .copied()
            .collect();
        for (test, base) in [(Transfer, Move), (Collapse, Remove)] {
            if paired.contains(&base) && self.4.parallel.contains(&test) {
                paired.insert(test);
            }
        }
        paired
    }

    // Stereo has no serial counterpart. Only a completed mirrored
    // reversal on this catalog and unit qualifies the isolated layout.
    pub(in crate::qc) fn stereo_verified(&self) -> bool {
        self.4
            .parallel
            .contains(&crate::qc::wire::StructuralTest::Stereo)
    }

    pub(in crate::qc) fn accept_structure(
        &mut self,
        receipt: crate::qc::wire::catalog_structure::Completion<'_>,
    ) -> Result<()> {
        let (digest, device, kind, parallel) = receipt.binding();
        self.record_structure(digest, device, kind, parallel)
    }

    #[cfg(test)]
    pub(in crate::qc) fn add_structure_observation(
        &mut self,
        digest: &str,
        device: &str,
        kind: crate::qc::wire::StructuralTest,
    ) -> Result<()> {
        self.record_structure(digest, device, kind, false)
    }

    #[cfg(test)]
    pub(in crate::qc) fn add_parallel_structure_observation(
        &mut self,
        digest: &str,
        device: &str,
        kind: crate::qc::wire::StructuralTest,
    ) -> Result<()> {
        self.record_structure(digest, device, kind, true)
    }

    fn record_structure(
        &mut self,
        digest: &str,
        device: &str,
        kind: crate::qc::wire::StructuralTest,
        parallel: bool,
    ) -> Result<()> {
        self.add_observations(digest, device, BTreeMap::new())?;
        if parallel {
            self.4.parallel.insert(kind);
        } else {
            self.4.serial.insert(kind);
        }
        Ok(())
    }

    pub(in crate::qc) fn check_trial_device(&self, device: &str) -> Result<()> {
        ensure!(
            self.2.as_deref().is_none_or(|id| id == device)
                && self.3.as_ref().is_none_or(|l| l.device_sha256 == device),
            "QC trial measurements belong to a different unit"
        );
        Ok(())
    }

    /// Only the isolated trial replay supplies these two channel menus.
    /// Check all scopes before binding either channel or changing the device.
    pub(in crate::qc) fn add_verified_mics(
        &mut self,
        digest: &str,
        device: &str,
        menus: BTreeMap<usize, Menu>,
    ) -> Result<()> {
        self.add_verified_mic_batch(digest, device, vec![menus])
    }

    // Check the entire batch before publishing either selector. Digest the
    // firmware declarations once, even for a multi-cabinet evidence folder.
    pub(in crate::qc) fn add_verified_mic_batch(
        &mut self,
        digest: &str,
        device: &str,
        batch: Vec<BTreeMap<usize, Menu>>,
    ) -> Result<()> {
        ensure!(
            !device.is_empty() && (1..=16).contains(&batch.len()),
            "invalid microphone trial batch"
        );
        let mut staged = BTreeMap::new();
        for menus in batch {
            let id = self.check_verified_mics(&menus)?;
            ensure!(
                staged.insert(id, menus).is_none(),
                "duplicate QC cabinet evidence"
            );
        }
        self.add_observations(digest, device, BTreeMap::new())?;
        self.5.extend(staged);
        Ok(())
    }

    fn check_verified_mics(&self, menus: &BTreeMap<usize, Menu>) -> Result<u32> {
        ensure!(
            menus.keys().copied().eq([1, 9]),
            "expected both verified QC microphone channels"
        );
        let id = menus[&1].model;
        let generated = self.spec(id)?.generated();
        if generated || menus.values().any(Menu::exchange_only) {
            ensure!(
                *menus == self.exchange_mics(id)?,
                "unexpected factory default exchange"
            );
        } else {
            ensure!(
                models::factory_cabinet(id),
                "expected a registered factory cabinet with matching QC declarations"
            );
        }
        let fields = self.0.definitions.layout(id, &mut vec![])?;
        for (&index, menu) in menus {
            ensure!(
                menu.model == id
                    && menu.index == index
                    && ((generated && self.factory_selector(id, index))
                        || models::control(id, index)
                            .is_some_and(|c| matches!(c.domain, models::Domain::Mic)))
                    && fields.get(index).is_some_and(
                        |p| p.kind == "string" && p.default.as_ref() == Some(&menu.default_key)
                    )
                    && menu.choices.contains_key(&menu.default_key)
                    && (2..=64).contains(&menu.choices.len()),
                "inconsistent QC microphone evidence for cabinet {id} channel {index}"
            );
        }
        ensure!(
            self.5.get(&id).is_none_or(|prior| prior == menus),
            "conflicting QC microphone evidence for cabinet {id}"
        );
        Ok(id)
    }

    pub(in crate::qc) fn verified_mics(&self, id: u32) -> BTreeMap<usize, Menu> {
        self.5.get(&id).cloned().unwrap_or_default()
    }

    pub(in crate::qc) fn record_scene_trial(
        &mut self,
        digest: &str,
        device: &str,
        model: u32,
        index: usize,
    ) -> Result<()> {
        self.add_observations(digest, device, BTreeMap::new())?;
        self.6.parameters.insert((model, index));
        Ok(())
    }

    pub(crate) fn scene_trial(&self, model: u32, index: usize) -> bool {
        let rules = &crate::qc::profile::RULES.effects;
        let guarded = rules
            .alternate_parents
            .get(&model)
            .is_some_and(|r| r.index == index)
            || rules
                .parent_switches
                .get(&model)
                .is_some_and(|r| r.index == index && r.nested.is_some());
        self.6.parameters.contains(&(model, index))
            && (!guarded || self.6.parent_scenes.contains_key(&(model, index)))
    }

    fn scene_choices(&self, model: u32, index: usize) -> Option<[Value; 2]> {
        self.6.parent_scenes.get(&(model, index))?.choices.clone()
    }

    pub(in crate::qc) fn record_inserted_bypass(&mut self, model: u32, bypassed: bool) {
        self.6
            .initial_bypass
            .entry(model)
            .or_default()
            .insert(bypassed);
    }

    /// A complete shared reversal is required for this model and unit.
    /// Contradictory insertion observations never pick an initial state.
    pub(in crate::qc) fn measured_bypass_start(&self, id: u32) -> Result<bool> {
        ensure!(
            self.1.get(&id).is_some_and(|m| m.bypass),
            "missing complete QC shared bypass reversal for {id}"
        );
        let starts = self
            .6
            .initial_bypass
            .get(&id)
            .context("no QC insertion mask")?;
        ensure!(starts.len() == 1, "conflicting QC insertion masks for {id}");
        Ok(starts.contains(&true))
    }

    pub(in crate::qc) fn record_scene_bypass(
        &mut self,
        digest: &str,
        device: &str,
        trial: &Trial,
    ) -> Result<()> {
        let index = trial.measured_bypass_index()?;
        ensure!(
            trial.bypass_test
                && trial.probes.is_empty()
                && self.native_parameter_count(trial.id)? == index,
            "invalid QC scene bypass trial"
        );
        self.add_observations(digest, device, BTreeMap::new())?;
        self.6.bypass.insert(trial.id, index);
        Ok(())
    }

    /// A shared reversal alone cannot grant scene scope. Both receipts
    /// must belong to this model on the same device and catalog.
    pub(in crate::qc) fn scene_bypass_index(&self, model: u32) -> Option<usize> {
        models::bypass(model).or_else(|| {
            // A later journal can contradict the start pinned by the
            // original reversal. Require one state in either replay order.
            self.measured_bypass_start(model).ok()?;
            self.6.bypass.get(&model).copied()
        })
    }

    // Multivoicer VOICING and MIDI CH on 4.1.0 each change four other settings.
    // A scalar readback or an inverse selection cannot establish that the
    // player's original voicing survived. Keep the declaration for drafts.
    fn coupled_settings(model: u32, index: usize) -> Option<&'static [usize]> {
        let group = &crate::qc::profile::RULES.multivoicer;
        match (model, index) {
            (18012, 49) => Some(&group.interval_indices),
            (18012, 50) => Some(&group.active_indices),
            _ => None,
        }
    }

    fn annotate(&self, row: &mut Value, id: u32, detail: bool) {
        if detail && let Some(Value::Array(controls)) = row.get_mut("controls") {
            for control in controls {
                if let Some(index) = control["index"].as_u64()
                    && let Some(others) = Self::coupled_settings(id, index as usize)
                {
                    control["working_edit_blocked"] = json!({
                        "reason":"changes_other_settings",
                        "observed_indices":others
                    });
                }
            }
        }
        self.describe_coupled(row, id, detail);
        self.describe_mics(row, id, detail);
        self.describe_routing(row, id, detail);
        if self.1.is_empty() && self.6.bypass.is_empty() {
            return;
        }
        let observed = self.1.get(&id);
        let mut summary = json!({"inserted":observed.is_some() || self.6.bypass.contains_key(&id),
            "shared_bypass_verified":observed.is_some_and(|m|m.bypass),
            "scene_bypass_verified":self.6.bypass.contains_key(&id),
            "inserted_bypass_states":self.6.initial_bypass.get(&id),
            "shared_controls":observed.map_or(0, |m|m.settings.len()),
            "defaults_observed":observed.map_or(0, |m|m.defaults.len()),
            "default_disagreements":observed.map_or(0, Measurement::disagreements),
            "evidence":"private_qc_trial","license_confirmed":false});
        if detail && let Some(m) = observed {
            summary["settings"] = json!(m.settings);
            summary["insertion_defaults"] = json!(m.defaults);
        }
        row["isolated_test"] = summary;
    }

    fn observed_coverage(&self, report: &mut Value) {
        if !self.1.is_empty() || !self.6.bypass.is_empty() {
            report["isolated_tests"] = json!({
                "models_inserted":self.1.len() + self.6.bypass.keys().filter(|id| !self.1.contains_key(id)).count(),
                "shared_bypass_verified":self.1.values().filter(|m|m.bypass).count(),
                "scene_bypass_verified":self.6.bypass.len(),
                "models_adjusted":self.1.values().filter(|m|!m.settings.is_empty()).count(),
                "shared_parameters_verified":self.1.values().map(|m|m.settings.len()).sum::<usize>(),
                "defaults_observed":self.1.values().map(|m|m.defaults.len()).sum::<usize>(),
                "default_disagreements":self.1.values().map(Measurement::disagreements).sum::<usize>(),
                "evidence":"private_qc_trials","licenses_confirmed":false,
                "device_write_allowed":false});
        }
    }

    // The original draft pins its exact catalog, including provenance.
    // Compare independently verified target and handshake declarations
    // using the same target identity as session selection.
    pub(crate) fn inventory_scope(&self) -> Result<(Option<String>, Option<&str>)> {
        let trusted = self.0.firmware_source != Origin::Declared && self.0.firmware == COROS;
        let device = self
            .2
            .as_deref()
            .or_else(|| self.library().map(|lib| lib.device_sha256.as_str()));
        Ok((trusted.then(|| self.target_sha()).transpose()?, device))
    }

    pub(in crate::qc) fn bind_review(&mut self, preview: &[u8], journal: &[u8]) {
        self.6
            .reviews
            .push([crate::digest(preview), crate::digest(journal)]);
    }

    pub(crate) fn trial_reviews(&self) -> &[[String; 2]] {
        &self.6.reviews
    }

    pub(crate) fn inventory_ids(&self) -> impl Iterator<Item = u32> + '_ {
        self.0.definitions.models.keys().copied()
    }

    pub fn summary(&self) -> Value {
        let index = &self.0.definitions;
        let mut report = self.header();
        self.observed_coverage(&mut report);
        let mut unresolved = BTreeMap::new();
        let mut controls = 0;
        let mut defaults = 0;
        let mut symbolic = 0;
        let mut plugins = BTreeSet::new();
        let mut tagged = 0;
        let mut registered = 0;
        let mut mismatches = BTreeMap::new();
        let mut declared = 0;
        let mut types = BTreeMap::new();
        let mut categories = BTreeMap::new();
        for (&id, m) in &index.models {
            *categories.entry(m.category).or_insert(0usize) += 1;
            if let Some(plugin) = m.plugin {
                plugins.insert(plugin);
                tagged += 1;
            }
            if self.0.firmware == COROS && models::model(id).is_some() {
                registered += 1;
                let check = index.view(id, true, true);
                if check["status"] != "checked_declarations" {
                    mismatches.insert(id, check["status"].clone());
                }
            }
            declared += m.params.len();
            match index.layout(id, &mut vec![]) {
                Ok(fields) => {
                    controls += fields.len();
                    for p in fields {
                        *types.entry(&p.kind).or_insert(0usize) += 1;
                        defaults += usize::from(p.default.is_some());
                        symbolic += usize::from(["min", "max"].iter().any(|&k| {
                            p.fields
                                .get(k)
                                .is_some_and(|v| !v.trim().parse::<f64>().is_ok_and(f64::is_finite))
                        }));
                    }
                }
                Err(e) => {
                    unresolved.insert(id, e.to_string());
                }
            }
        }
        report["coverage"] = json!({"models":index.models.len(),"registered_ids":registered,
            "offline_authoring":self.draft_coverage(),
            "matched_declarations":registered-mismatches.len(),"registry_mismatches":mismatches,
            "plugin_ids":plugins, "models_with_direct_plugin":tagged,
            "declared_parameters":declared,"resolved_parameters":controls,
            "declared_defaults_in_resolved_layouts":defaults,"symbolic_bounds":symbolic,"parameter_types":types,
            "unresolved_layouts":unresolved, "categories":index.categories.iter().map(|(id,c)|
                json!({"id":id,"name":c.name,"hidden":c.hidden,"models":categories.get(id).copied().unwrap_or(0)})
            ).collect::<Vec<_>>()});
        report
    }

    /// The same bounded query is used by the CLI and the offline tone assistant.
    pub fn query(
        &self,
        id: Option<u32>,
        search: Option<&str>,
        after: Option<u32>,
    ) -> Result<Value> {
        ensure!(
            id.is_none() || (search.is_none() && after.is_none()),
            "use a model ID alone"
        );
        ensure!(
            search.is_none_or(text),
            "expected a nonempty search up to 256 bytes"
        );
        ensure!(
            after.is_none() || search.is_some(),
            "after requires a search"
        );
        if id.is_none() && search.is_none() {
            return Ok(self.summary());
        }
        let mut report = self.header();
        let d = &self.0.definitions;
        let reviewed_release = self.0.firmware == COROS;
        if let Some(id) = id {
            let m = d
                .models
                .get(&id)
                .context("model ID absent from QC catalog")?;
            let mut row = d.view(id, true, reviewed_release);
            self.annotate(&mut row, id, true);
            row["offline_authoring"] = self.availability(id);
            row["category"] = json!(d.categories[&m.category]);
            row["metadata"] = json!(m.metadata);
            let mut parents = vec![];
            if d.layout(id, &mut parents).is_ok() {
                row["plugin_dependencies"] = json!(dependencies(d, id, &parents));
            } else {
                // A partial chain cannot establish even the absence of a dependency.
                row["has_plugin_dependency"] = Value::Null;
                row["declarations"] = json!(m.params);
            }
            if row["status"] == "checked_declarations" {
                // Only surface the existing authoring domain after matching the correct release.
                row["tone"] = crate::tone::discover(Some(id), None)
                    .ok()
                    .map(|v| v["models"][0].clone())
                    .unwrap_or_default();
                self.describe_mics(&mut row["tone"], id, true);
            }
            report["model"] = row;
        } else {
            let term = search.unwrap().trim().to_lowercase();
            let mut rows = vec![];
            for (&id, m) in &d.models {
                let c = &d.categories[&m.category];
                if id <= after.unwrap_or(0)
                    || !(m.name.to_lowercase().contains(&term)
                        || c.name
                            .as_ref()
                            .is_some_and(|s| s.to_lowercase().contains(&term)))
                {
                    continue;
                }
                if rows.len() == 40 {
                    report["next_after"] = rows
                        .last()
                        .map(|r: &Value| r["id"].clone())
                        .unwrap_or_default();
                    break;
                }
                let mut row = d.view(id, false, reviewed_release);
                self.annotate(&mut row, id, false);
                row["offline_authoring"] = self.availability(id);
                row["category"] = json!(c.name);
                row["category_hidden"] = json!(c.hidden);
                row["metadata"] = json!(m.metadata);
                if row["status"] == "unresolved_inheritance" {
                    row["has_plugin_dependency"] = Value::Null;
                }
                rows.push(row);
            }
            report["models"] = Value::Array(rows);
        }
        Ok(report)
    }

    /// Include inherited plugin/SKU pairs even for a model without an
    /// authoring adapter. Do not expose device or session identities.
    pub(crate) fn recovery_model(&self, id: u32) -> Result<Value> {
        let index = &self.0.definitions;
        let model = index.models.get(&id).context("missing QC model")?;
        let mut parents = vec![];
        let parameters = index.layout(id, &mut parents)?;
        Ok(
            json!({"name":model.name,"category":model.category,"parents":parents,
            "registry_status":index.view(id,true,self.0.firmware == COROS)["status"],
            "parameters":parameters,"plugin_dependencies":dependencies(index,id,&parents),
            "external_io_required":model.category==13}),
        )
    }

    /// Compare effective layouts, including inherited defaults and plugin dependencies.
    /// Neither the hash nor the comparison includes opaque per-session blobs.
    pub fn diff(&self, newer: &Self) -> Result<Value> {
        let (a, b) = (&self.0.definitions, &newer.0.definitions);
        let added = b
            .models
            .keys()
            .filter(|id| !a.models.contains_key(id))
            .collect::<Vec<_>>();
        let removed = a
            .models
            .keys()
            .filter(|id| !b.models.contains_key(id))
            .collect::<Vec<_>>();
        let mut changed = BTreeMap::new();
        let mut unresolved = BTreeSet::new();
        let mut edits = 0;
        for (&id, m) in &a.models {
            let Some(n) = b.models.get(&id) else { continue };
            let (mut left, mut right) = (vec![], vec![]);
            let mut parameters = vec![];
            let mut dependency_change = false;
            match (a.layout(id, &mut left), b.layout(id, &mut right)) {
                (Ok(x), Ok(y)) => {
                    dependency_change =
                        left != right || dependencies(a, id, &left) != dependencies(b, id, &right);
                    for i in 0..x.len().max(y.len()) {
                        let edit = match (x.get(i), y.get(i)) {
                            (Some(p), Some(q)) if p != q => {
                                json!({"index":i,"fields":impact::fields(p,q)})
                            }
                            (Some(_), None) => json!({"index":i,"removed":true}),
                            (None, Some(_)) => json!({"index":i,"added":true}),
                            _ => continue,
                        };
                        edits += 1;
                        ensure!(edits <= 32768, "too many changed QC controls");
                        parameters.push(edit);
                    }
                }
                _ => {
                    unresolved.insert(id);
                }
            }
            if m != n || dependency_change || !parameters.is_empty() {
                changed.insert(
                    id,
                    json!({"declaration_changed":m!=n,"dependencies_changed":dependency_change,
                    "parameters":parameters}),
                );
            }
        }
        let categories = a
            .categories
            .keys()
            .chain(b.categories.keys())
            .filter(|id| a.categories.get(id) != b.categories.get(id))
            .collect::<BTreeSet<_>>();
        Ok(
            json!({"before":self.header(),"after":newer.header(),"firmware_changed":self.0.firmware!=newer.0.firmware,
            "declarations_equal":a.models==b.models && a.categories==b.categories,
            "added":added,"removed":removed,"changed":changed,"changed_categories":categories,
            "unresolved_common_layouts":unresolved,"migration_approved":false,"device_write_allowed":false}),
        )
    }
}

fn dependencies(d: &Index, id: u32, parents: &[u32]) -> BTreeSet<(u32, u32)> {
    parents
        .iter()
        .chain([&id])
        .filter_map(|i| {
            let m = &d.models[i];
            Some((m.plugin?, m.sku?))
        })
        .collect()
}
