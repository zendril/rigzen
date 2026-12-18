//! Recompute the meaning of a completed sweep from the local journal. These
//! are consistency checks, not authentication or proof of a saved preset.
use super::{Isolation, Outputs, Route, Selection, scene_index};
use crate::{
    audio::{self, Comparison, Origin},
    digest,
    qc::parse_binary,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub struct Grids {
    pub original: Vec<u8>,
    pub usb: Vec<u8>,
    pub returned: Vec<u8>,
}

#[derive(Debug, Serialize)]
pub struct Audit {
    pub rehearsal: bool,
    pub returned_to: String,
    pub matching_start_and_end: bool,
    pub linked_monitor_pair_muted: bool,
    pub h90_slot: Option<u8>,
    pub passes: Vec<CheckedPass>,
}

#[derive(Debug, Serialize)]
pub struct CheckedPass {
    pub label: String,
    pub setlist: String,
    pub input_row: u32,
    pub output_row: u32,
    pub input_gain_db: f64,
    pub output_db: f64,
    pub pan: f64,
    pub loop_active: Option<bool>,
    pub firmware_stamp_refreshed: bool,
    pub signal_settings_preserved: bool,
    pub checked_blocks: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    restored: bool,
    rehearsal: bool,
    recovery_pass: Option<usize>,
    start_grid_sha256: String,
    final_grid_sha256: String,
    passes: Vec<Pass>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pass {
    index: usize,
    selected: Selection,
    route: Value,
    normal_sha256: String,
    usb_sha256: String,
    returned_sha256: String,
    #[serde(rename = "dirty_after_inverse")]
    _dirty_after_inverse: bool,
    firmware_stamp_on_usb: bool,
    firmware_stamp_after_inverse: bool,
}

fn valid_selection(selected: &Selection) -> Result<()> {
    scene_index(selected.scene)?;
    ensure!(
        selected.position < 256
            && !selected.setlist.trim().is_empty()
            && !selected.setlist.chars().any(char::is_control)
            && !selected.name.trim().is_empty(),
        "invalid selection in sweep record"
    );
    Ok(())
}

/// For a measurement, supply the comparison freshly recomputed from WAVs.
/// Each call to `load` supplies one complete set of positional grid files.
pub fn verify(
    preview: &[u8],
    control: &[u8],
    start: &[u8],
    end: &[u8],
    mut load: impl FnMut(usize) -> Result<Grids>,
    audio: Option<&Comparison>,
) -> Result<Audit> {
    crate::check_size(preview)?;
    crate::check_size(control)?;
    let mut plan: Value = serde_json::from_slice(preview)?;
    let id = plan
        .as_object_mut()
        .and_then(|obj| obj.remove("plan_id"))
        .context("missing sweep plan ID")?;
    ensure!(
        id == digest(&serde_json::to_vec(&plan)?)
            && plan["format"] == "rigzen.qc-sweep.v1"
            && plan["save"] == false
            && plan["transport"] == "QC HID 4.1.0",
        "invalid sweep plan or checksum"
    );
    let record: Record = serde_json::from_slice(control)?;
    let selected: Vec<Selection> = serde_json::from_value(plan["passes"].clone())?;
    let original: Selection = serde_json::from_value(plan["return_to"].clone())?;
    let outputs: Outputs = serde_json::from_value(plan["outputs"].clone())?;
    let isolation: Isolation = serde_json::from_value(plan["isolation"].clone())?;
    outputs.guard(isolation)?;
    valid_selection(&original)?;
    let snapshot = parse_binary(start)?;
    super::check_midi(&snapshot, isolation)?;
    ensure!(
        record.restored
            && record.recovery_pass.is_none()
            && start == end
            && original.name == snapshot.name
            && record.start_grid_sha256 == digest(start)
            && record.final_grid_sha256 == record.start_grid_sha256,
        "incomplete or inconsistent return to starting QC grid"
    );
    ensure!(
        record.rehearsal == audio.is_none()
            && plan["rehearse"] == record.rehearsal
            && record.passes.len() == selected.len()
            && (2..=audio::MAX_PASSES).contains(&selected.len()),
        "missing or unexpected sweep passes or audio"
    );
    for s in &selected {
        valid_selection(s)?;
    }
    let labels = selected.iter().map(Selection::label).collect::<Vec<_>>();
    audio::validate_labels(&labels)?;
    if let Some(a) = audio {
        ensure!(
            a.origin == Origin::QcUsb
                && a.passes.iter().map(|p| &p.label).eq(labels.iter())
                && plan["signal"] == serde_json::to_value(&a.signal)?,
            "audio session and sweep disagree"
        );
    }
    let mut passes = Vec::new();
    for (index, pass) in record.passes.iter().enumerate() {
        let n = index + 1;
        let files = load(index)?;
        let s = &selected[index];
        ensure!(
            pass.index == n
                && pass.selected == *s
                && pass.normal_sha256 == digest(&files.original)
                && pass.usb_sha256 == digest(&files.usb)
                && pass.returned_sha256 == digest(&files.returned)
                && parse_binary(&files.original)?.name == s.name
                && (*s != original || files.original == start),
            "pass {n} selection or grid checksum mismatch"
        );
        let route = Route::plan(&files.original, s.scene, isolation)?;
        ensure!(
            pass.route == serde_json::to_value(&route)?
                && Route::matches(&route.usb, &files.usb)?
                && Route::matches(&route.original, &files.returned)?
                && pass.firmware_stamp_on_usb == (route.usb != files.usb)
                && pass.firmware_stamp_after_inverse == (route.original != files.returned),
            "pass {n} routing or processing changes exceed the authorized endpoints"
        );
        passes.push(CheckedPass {
            label: labels[index].clone(),
            setlist: s.setlist.clone(),
            input_row: route.input_row,
            output_row: route.output_row,
            input_gain_db: route.input_gain_db,
            output_db: route.output_db,
            pan: route.pan,
            loop_active: route.loop_active,
            firmware_stamp_refreshed: pass.firmware_stamp_on_usb
                || pass.firmware_stamp_after_inverse,
            signal_settings_preserved: true,
            checked_blocks: route.checked_blocks,
        });
    }
    Ok(Audit {
        rehearsal: record.rehearsal,
        returned_to: format!("{} · {}", original.setlist, original.label()),
        matching_start_and_end: true,
        linked_monitor_pair_muted: true,
        h90_slot: isolation.h90_slot,
        passes,
    })
}
