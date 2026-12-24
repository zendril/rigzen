//! Decode the exact bytes checked by the archive loader. Never treat session
//! metadata as independent proof of the saved QC file or a physical device.
mod copy;
mod deployment;
pub(crate) use copy::unsafe_native_name;
pub use copy::{CopyCheck, CopyPermit, CopyPlan, check_copy};
mod discard;
pub use discard::{DiscardPermit, DiscardPlan};
mod edit;
pub use edit::{EditCheck, EditPermit, EditPlan, check_edit, plan_qc_edit};
mod guard;
mod install;
mod select;
mod select_vacant;
pub use guard::{Preflight, ReloadCheck};
pub use select::{SelectionPermit, SelectionPlan};
pub use select_vacant::{VacantSelectionPermit, VacantSelectionPlan};
mod scene;
mod scene_map;
pub use scene::{PresetCheck, SceneCheck};
pub use scene_map::{
    NativeObservation, NativeProbe, SceneMap, ScenePermit, ScenePlan, check_scene_receipt,
};
mod observations;
mod preservation;

use crate::{
    Rig, digest,
    h90::{self, sysex},
    links, qc,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct QcReport {
    source: String,
    session: Session,
    qc: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Session {
    device: String,
    firmware: String,
    active_scene: usize,
    position: u32,
    dirty: bool,
    directory: qc::wire::Directory,
    binding: Option<qc::wire::Binding>,
}

#[derive(Serialize)]
pub struct QcState {
    pub name: String,
    #[serde(flatten)]
    pub origin: QcOrigin,
    pub protected: bool,
    pub saved_state: &'static str,
    #[serde(skip)]
    directory: Option<qc::wire::Directory>,
    #[serde(skip)]
    binding: Option<qc::wire::Binding>,
}

#[derive(Serialize)]
#[serde(tag = "source", rename_all = "snake_case")]
pub enum QcOrigin {
    WorkingCapture {
        position: u32,
        active_scene: char,
        dirty: bool,
        read_only: bool,
    },
    HistoricalExport,
}

pub struct Qc {
    snapshot: qc::Snapshot,
    state: QcState,
    fingerprint: String,
    grid_sha256: String,
    target: Option<install::Target>,
}

// Compare the same JSON representation written by the capture command,
// including float formatting and the JSON decoder's number conversions.
fn projection(value: &impl Serialize) -> Result<Value> {
    Ok(serde_json::from_slice(&serde_json::to_vec(value)?)?)
}

impl Qc {
    /// A loose grid can add dependencies but cannot establish a device slot,
    /// active scene or dirty flag. It is never eligible as the profile target.
    pub fn historical(grid: &[u8]) -> Result<Self> {
        let snapshot = qc::parse_binary(grid)?;
        let fingerprint = digest(grid);
        Ok(Self {
            state: QcState {
                name: snapshot.name.clone(),
                origin: QcOrigin::HistoricalExport,
                protected: true,
                saved_state: "unknown",
                directory: None,
                binding: None,
            },
            snapshot,
            grid_sha256: fingerprint.clone(),
            target: None,
            fingerprint,
        })
    }

    pub fn decode(manifest: String, report: &[u8], grid: &[u8]) -> Result<Self> {
        let r: QcReport = serde_json::from_slice(report)?;
        let s = r.session;
        ensure!(
            r.source == "live_working_grid"
                && s.device == "Quad Cortex"
                && s.firmware == crate::firmware::COROS,
            "unexpected QC capture metadata"
        );
        ensure!(
            s.directory.slots.len() == 256
                && s.directory
                    .slots
                    .iter()
                    .enumerate()
                    .all(|(i, row)| row.position as usize == i),
            "invalid QC directory order"
        );
        if let Some(binding) = &s.binding {
            binding.validate(&s.directory)?;
        }
        let slot = s
            .directory
            .slots
            .get(s.position as usize)
            .context("missing active QC slot")?;
        let mut snapshot = qc::parse_binary(grid)?;
        ensure!(
            slot.has_key && !slot.name.trim().is_empty() && slot.name == snapshot.name,
            "QC working grid and selected slot disagree"
        );
        let active_scene = *snapshot
            .scenes
            .keys()
            .nth(s.active_scene)
            .context("invalid QC capture scene")?;
        snapshot.firmware = Some(s.firmware);
        snapshot.active_scene = Some(active_scene);
        let current = projection(&snapshot)?;
        let expected = if r.qc.get("catalog_revision").is_none() {
            snapshot.original_report(current)
        } else {
            current
        };
        ensure!(r.qc == expected, "QC report and working grid disagree");
        let state = QcState {
            name: snapshot.name.clone(),
            origin: QcOrigin::WorkingCapture {
                position: s.position,
                active_scene,
                dirty: s.dirty,
                read_only: slot.is_readonly,
            },
            protected: slot.is_readonly,
            saved_state: "unknown",
            directory: Some(s.directory),
            binding: s.binding,
        };
        Ok(Self {
            snapshot,
            state,
            fingerprint: manifest,
            grid_sha256: digest(grid),
            target: None,
        })
    }
}

#[derive(Serialize)]
pub struct H90State {
    pub working_slot: u32,
    pub edit_marker: Option<u8>,
    pub selected_saved_slot: Option<u32>,
    pub selected_program_slots: Vec<u32>,
    pub working_is_selected_program: Option<bool>,
    pub differing_side_labels: Vec<char>,
    pub protected: bool,
}

pub struct H90 {
    report: sysex::Report,
    snapshot_sha256: String,
    // Private evidence only, outside all serialized rig and plan types.
    saved_hashes: BTreeMap<u32, String>,
    program: Option<h90::Program>,
    state: H90State,
    manifest: String,
}

impl H90 {
    pub fn decode(
        manifest: String,
        files: &BTreeMap<String, Vec<u8>>,
        playlist: bool,
        slot: Option<u32>,
    ) -> Result<Self> {
        let report = sysex::inspect(files.get("snapshot.syx").context("missing H90 snapshot")?)?;
        ensure!(
            report.response_types == ["28", "15"],
            "expected playlist followed by working reply"
        );
        let work = report
            .working
            .as_ref()
            .context("missing working H90 program")?;
        let list = report.playlist.as_ref().context("missing H90 playlist")?;
        let recorded: Value =
            serde_json::from_slice(files.get("report.json").context("missing H90 report")?)?;
        let expected = serde_json::json!({"source":"live_working_program","sysex":report,"saved_files":if playlist {99}else{0}});
        ensure!(
            recorded == projection(&expected)?,
            "H90 report and snapshot disagree"
        );
        let mut state = H90State {
            working_slot: work.slot,
            edit_marker: work.edit_marker,
            selected_saved_slot: None,
            selected_program_slots: vec![],
            working_is_selected_program: None,
            differing_side_labels: vec![],
            protected: false,
        };
        let program = if playlist {
            let selected = slot.unwrap_or(work.slot);
            let (saved, aliases) = sysex::verified_program(list, files, selected)?;
            state.selected_saved_slot = Some(selected);
            let same = aliases.contains(&work.slot);
            state.working_is_selected_program = Some(same);
            state.selected_program_slots = aliases;
            if same {
                state.differing_side_labels = work
                    .preset_labels
                    .iter()
                    .filter_map(|(side, label)| {
                        (saved.preset_labels.get(side) != Some(label)).then_some(*side)
                    })
                    .collect();
            }
            Some(saved)
        } else {
            ensure!(
                slot.is_none(),
                "a saved slot requires an H90 playlist capture"
            );
            None
        };
        let mut saved_hashes = BTreeMap::new();
        if playlist {
            for row in &list.slots {
                let name = format!("{:02}.pgm90", row.slot);
                let data = files.get(&name).context("missing saved H90 program")?;
                saved_hashes.insert(row.slot, digest(data));
            }
        }
        Ok(Self {
            report,
            saved_hashes,
            snapshot_sha256: digest(&files["snapshot.syx"]),
            program,
            state,
            manifest,
        })
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub channel: u8,
    pub first_pc: u8,
    pub protected_qc_positions: Vec<u32>,
    pub protected_h90_slots: Vec<u32>,
}

#[derive(Serialize)]
pub struct Evidence {
    pub capture_id: String,
    #[serde(skip)]
    protected_qc_positions: Vec<u32>,
    pub qc: Vec<QcState>,
    pub h90: Option<H90State>,
    pub links: Option<links::Report>,
    pub warnings: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scene_check: Option<SceneCheck>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preset_check: Option<PresetCheck>,
}

impl Rig {
    /// The first QC is the recipe target. All others inform dependency checks.
    pub fn from_captures(
        qcs: Vec<Qc>,
        h90: Option<H90>,
        profile: Option<(&Policy, &str)>,
    ) -> Result<Self> {
        ensure!(!qcs.is_empty() || h90.is_some(), "missing captures");
        ensure!(
            qcs.len() <= 1 || profile.is_some(),
            "multiple QC captures require a profile"
        );
        let mut states = Vec::new();
        let mut snapshots = Vec::new();
        let mut hashes = Vec::new();
        let mut warnings = Vec::new();
        let mut historical = Vec::new();
        let mut grids = BTreeSet::new();
        for (index, qc) in qcs.into_iter().enumerate() {
            match qc.state.origin {
                QcOrigin::WorkingCapture { .. } => {
                    ensure!(
                        historical.is_empty(),
                        "QC captures must precede historical exports"
                    );
                    grids.insert(qc.grid_sha256);
                }
                QcOrigin::HistoricalExport => {
                    ensure!(index > 0, "a historical export cannot be the primary QC");
                    ensure!(grids.insert(qc.grid_sha256), "duplicate QC reference");
                    historical.push(index);
                }
            }
            ensure!(!hashes.contains(&qc.fingerprint), "duplicate QC capture");
            hashes.push(qc.fingerprint);
            states.push(qc.state);
            snapshots.push(qc.snapshot);
        }
        if !states.is_empty() {
            warnings.push("qc_working_grid_only");
            if !historical.is_empty() {
                warnings.push("historical_qc_references");
            }
            if states
                .iter()
                .any(|s| matches!(s.origin, QcOrigin::WorkingCapture { dirty: true, .. }))
            {
                warnings.push("qc_dirty");
            }
        }
        let (sysex, program, mut selected) = if let Some(h) = h90 {
            hashes.push(h.manifest);
            if h.state.edit_marker == Some(1) {
                warnings.push("h90_possible_unsaved_edits");
            }
            if h.program.is_none() {
                warnings.push("h90_saved_files_unavailable");
            } else {
                warnings.push("h90_recipe_uses_saved_file");
                if h.state.working_is_selected_program == Some(false) {
                    warnings.push("h90_working_program_differs");
                }
                if !h.state.differing_side_labels.is_empty() {
                    warnings.push("h90_side_labels_differ");
                }
            }
            (Some(h.report), h.program, Some(h.state))
        } else {
            (None, None, None)
        };
        use h90::comparison::Comparison;
        let h90_comparison = h90::comparison::from_inputs(program.as_ref(), sysex.as_ref());
        match &h90_comparison {
            Some(Comparison::Controls {
                differences,
                unresolved,
                performance,
                ..
            }) => {
                if !performance.differences.is_empty() {
                    warnings.push("h90_working_performance_differs");
                }
                if !performance.unresolved.is_empty() {
                    warnings.push("h90_working_performance_incomplete");
                }
                if !differences.is_empty() {
                    warnings.push("h90_working_controls_differ");
                }
                if !unresolved.is_empty() {
                    warnings.push("h90_control_comparison_incomplete");
                }
            }
            Some(Comparison::Unavailable { .. }) => {
                warnings.push("h90_control_comparison_unavailable")
            }
            None => {}
        }
        let mut shared = selected
            .as_ref()
            .is_some_and(|h| h.selected_program_slots.len() > 1);
        let links = if let Some((policy, _)) = profile {
            validate_positions(&policy.protected_qc_positions, 0..=255)?;
            validate_positions(&policy.protected_h90_slots, 1..=99)?;
            for state in &mut states {
                if let QcOrigin::WorkingCapture { position, .. } = state.origin {
                    state.protected |= policy.protected_qc_positions.contains(&position);
                }
            }
            let state = selected.as_mut().context("profile requires H90")?;
            let slot = state
                .selected_saved_slot
                .context("profile requires saved H90 files")?;
            state.protected = state
                .selected_program_slots
                .iter()
                .any(|slot| policy.protected_h90_slots.contains(slot));
            let list = sysex
                .as_ref()
                .and_then(|s| s.playlist.as_ref())
                .context("missing playlist")?;
            let mut report = links::analyze(&snapshots, list, policy.channel, policy.first_pc)?;
            report.historical_qc_indices = historical;
            warnings.push("on_load_links_only_scene_routes_unknown");
            if !report.unresolved.is_empty() {
                warnings.push("unresolved_midi");
            }
            let group = report
                .programs
                .iter()
                .find(|p| p.playlist_slots.contains(&slot));
            if let Some(p) = group {
                shared |= p.shared;
                if p.references.iter().any(|r| states[r.qc_index].protected) {
                    state.protected = true;
                    warnings.push("h90_referenced_by_protected_qc");
                }
            }
            if !group.is_some_and(|p| p.references.iter().any(|r| r.qc_index == 0)) {
                warnings.push("selected_h90_not_linked_to_primary_qc");
            }
            Some(report)
        } else {
            if selected.is_some() {
                warnings.push("shared_dependencies_not_checked");
            }
            None
        };
        if states.first().is_some_and(|q| q.protected) {
            warnings.push("protected_qc_position");
        }
        if selected.as_ref().is_some_and(|h| h.protected) {
            warnings.push("protected_h90_program");
        }
        if shared {
            warnings.push("shared_h90_program");
        }
        let capture_id = digest(&serde_json::to_vec(&(
            hashes,
            selected.as_ref().and_then(|h| h.selected_saved_slot),
            profile,
        ))?);
        Ok(Self {
            source: if profile.is_some() {
                "rig_profile"
            } else {
                "verified_captures"
            },
            audio: None,
            input_sha256: BTreeMap::from([("capture", capture_id.clone())]),
            qc: snapshots.into_iter().next(),
            h90: program,
            h90_comparison,
            sysex,
            hid: None,
            captures: Some(Evidence {
                capture_id,
                protected_qc_positions: profile
                    .map(|(p, _)| p.protected_qc_positions.clone())
                    .unwrap_or_default(),
                qc: states,
                h90: selected,
                links,
                warnings,
                scene_check: None,
                preset_check: None,
            }),
        })
    }

    pub fn links(&self, channel: Option<u8>, first_pc: Option<u8>) -> Result<serde_json::Value> {
        if let Some(report) = self.captures.as_ref().and_then(|c| c.links.as_ref()) {
            ensure!(
                channel.is_none_or(|ch| ch == report.channel)
                    && first_pc.is_none_or(|pc| pc == report.first_pc),
                "MIDI mapping conflicts with loaded profile"
            );
            return Ok(serde_json::to_value(report)?);
        }
        let qc = self.qc.as_ref().context("links require a QC snapshot")?;
        let list = self
            .sysex
            .as_ref()
            .and_then(|s| s.playlist.as_ref())
            .context("links require an H90 playlist")?;
        let report = links::analyze(
            std::slice::from_ref(qc),
            list,
            channel.context("missing channel")?,
            first_pc.context("missing first_pc")?,
        )?;
        Ok(serde_json::to_value(report)?)
    }
}

fn validate_positions(values: &[u32], range: std::ops::RangeInclusive<u32>) -> Result<()> {
    let mut seen = BTreeSet::new();
    ensure!(
        values.iter().all(|v| range.contains(v) && seen.insert(*v)),
        "invalid or duplicate protected position"
    );
    Ok(())
}
