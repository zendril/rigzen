//! Quad Cortex HID framing. Input is a sequence of 129-byte reports with
//! report IDs. The two directions can interleave but neither can overlap itself.
//! Only metadata is emitted, never opaque payloads or device identifiers.

mod created;
mod directory;
mod latch;
mod session;
pub use created::CreatedGrid;
pub use session::catalog::{
    CatalogDiscard, CatalogDiscardPermit, build_catalog, discard_catalog, read_catalog_grid,
    select_catalog_position,
};
pub use session::catalog_save::{
    CatalogSaveChecks, CatalogSaveEvidence, CatalogSavePermit, CatalogSavePlan, CatalogSaveStep,
    ReopenStep, VariationEvidence, VariationPlan, VariationRig, VariationStep, read_reopened,
    save_catalog_tone, save_variation, update_reopened,
};
pub use session::read_asset_inventory;
pub use session::read_created;
pub(super) use session::read_meter;
pub(crate) use session::recorded_catalog;
pub(in crate::qc) use session::verification::structure as catalog_structure;
pub use session::verification::structure::StructuralTest;
pub use session::{SceneOutputs, select_mapped_scene};
pub use session::{VerificationPermit, VerificationPlan, verification_status, verify_models};
pub(crate) use session::{check_scene_midi, native_scene_pc};
mod vacant;
pub use super::source::install::{LeavePermit, SavePermit, SavePlan, WorkingPermit, WorkingPlan};
pub use super::source::install::{PortPlan, PortResult, StudyLayout, StudyPlan, StudyResult};
pub(super) use directory::available as require_available;
pub(crate) use directory::check_keys;
pub use directory::{Binding, Directory, Slot};
pub use session::sweep::{Checkpoint, SweepIo, SweepReport, Watchdog, inspect_sweep, run_sweep};
pub(super) use session::verification::{compare as catalog_compare, rehearse as catalog_rehearse};
pub use session::{
    CopyStep, LiveSnapshot, Transport, copy_to_empty, edit_control, read_model_repo, read_snapshot,
};
pub use session::{
    DiscardStep, LeaveStep, SelectionStep, VacantSelectionStep, discard_trial, leave_created,
    read_vacant, select_from_vacant, select_position,
};
pub use session::{SaveStep, save_working};
pub use session::{WorkingStep, build_working};
pub(super) use session::{match_scalar, read_save, rehearse_scalar, save_request};
pub use vacant::VacantGrid;

use anyhow::{Context, Result, ensure};
use flate2::bufread::GzDecoder;
use serde::Serialize;
use std::io::Read;

const DEVICE: u8 = 1;
const HOST: u8 = 2;
const FIRST: u8 = 0x40;
const LAST: u8 = 0x80;
const PAYLOAD: usize = 126;
const MAX_MESSAGES: usize = 4096;

pub(super) const GRID: u16 = 1;
const POSITION: u16 = 2;
const FILE: u16 = 4;
pub(super) const MIDI_SETTINGS: u16 = 8;
const VERSION: u16 = 10;
pub(super) const SCENE: u16 = 13;
pub(super) const SCENE_LABEL: u16 = 23;
pub(super) const SCENE_COLOR: u16 = 48;
const PRESET: u16 = 15;
const KEEP_ALIVE: u16 = 32;
const DIRTY: u16 = 34;
const CONNECTION: u16 = 49;
const ERROR: u16 = 56;

// One common host encoder for the existing USB session and for testing
// readback of individual offline requests. Never fragment a long request.
fn host_report(command: u16, body: &[u8]) -> Result<[u8; 129]> {
    ensure!(body.len() <= PAYLOAD - 8, "QC request too long");
    let mut packet = [0u8; 129];
    packet[..3].copy_from_slice(&[HOST, (body.len() + 8) as u8, FIRST | LAST]);
    let end = 3 + body.len();
    packet[3..end].copy_from_slice(body);
    packet[end..end + 2].copy_from_slice(&command.to_le_bytes());
    Ok(packet)
}

pub(super) fn check_report(command: u16, body: &[u8]) -> Result<Vec<u8>> {
    let packet = host_report(command, body)?;
    ensure!(packet[0] == HOST, "expected a QC host request");
    let mut budget = PAYLOAD;
    let message = Fragments::default()
        .feed(&packet, &mut budget)?
        .context("incomplete QC request")?;
    ensure!(
        message.command == command && !message.compressed && message.payload == body,
        "QC host report changed"
    );
    Ok(message.payload)
}

pub(super) fn check_grid_report(body: &[u8]) -> Result<Vec<u8>> {
    check_report(GRID, body)
}

fn command_name(command: u16) -> Option<&'static str> {
    Some(match command {
        GRID => "Grid",
        POSITION => "SetlistPosition",
        3 => "IOSettings",
        FILE => "File",
        5 => "IOMeter",
        MIDI_SETTINGS => "MIDISettings",
        9 => "GeneralSettings",
        VERSION => "Version",
        SCENE => "Scene",
        SCENE_LABEL => "SceneLabel",
        SCENE_COLOR => "SceneColor",
        14 => "Mode",
        PRESET => "RecallPreset",
        17 => "MasterVolume",
        25 => "Screenshot",
        26 => "CPULoad",
        KEEP_ALIVE => "KeepAlive",
        33 => "GlobalTempo",
        DIRTY => "PresetDirty",
        35 => "ModuleStats",
        38 => "GlobalEQ",
        CONNECTION => "Connection",
        51 => "ModelRepo",
        52 => "ResetCommsBuffers",
        ERROR => "GenericError",
        _ => return None,
    })
}

#[derive(Serialize, Debug)]
pub struct Report {
    pub reports: usize,
    pub messages: Vec<MessageSummary>,
}

#[derive(Serialize, Debug)]
pub struct MessageSummary {
    pub direction: &'static str,
    pub command: u16,
    pub name: Option<&'static str>,
    pub compressed: bool,
    pub payload_bytes: usize,
}

struct Message {
    command: u16,
    compressed: bool,
    payload: Vec<u8>,
}

#[derive(Default)]
struct Fragments(Vec<u8>);
impl Fragments {
    fn feed(&mut self, report: &[u8], budget: &mut usize) -> Result<Option<Message>> {
        let len = usize::from(report[1]);
        let flags = report[2];
        ensure!((1..=PAYLOAD).contains(&len), "invalid HID chunk length");
        ensure!(flags & !(FIRST | LAST) == 0, "unknown HID chunk flags");
        ensure!(
            self.0.is_empty() == (flags & FIRST != 0),
            "missing or overlapping first HID chunk"
        );
        ensure!(
            self.0.len() + len <= crate::MAX_INPUT_BYTES,
            "oversized HID message"
        );
        self.0.extend_from_slice(&report[3..3 + len]);
        if flags & LAST == 0 {
            return Ok(None);
        }
        let mut data = std::mem::take(&mut self.0);
        let end = data
            .len()
            .checked_sub(8)
            .context("missing QC command trailer")?;
        let cmd = u16::from_le_bytes([data[end], data[end + 1]]);
        // The remaining four reserved bytes and two hash bytes have no
        // validated integrity semantics. Do not infer an authenticated payload.
        data.truncate(end);
        let compressed = data.starts_with(&[0x1f, 0x8b, 0x08]);
        if compressed {
            let mut decoder = GzDecoder::new(data.as_slice());
            let mut raw = Vec::new();
            decoder
                .by_ref()
                .take(*budget as u64 + 1)
                .read_to_end(&mut raw)
                .context("invalid QC gzip payload")?;
            ensure!(raw.len() <= *budget, "QC decompression limit exceeded");
            ensure!(
                decoder.get_ref().is_empty(),
                "trailing data after QC gzip payload"
            );
            data = raw;
        }
        *budget = budget
            .checked_sub(data.len())
            .context("QC decode budget exceeded")?;
        Ok(Some(Message {
            command: cmd,
            compressed,
            payload: data,
        }))
    }
}

/// Inspect a bounded recording. Messages are listed in completion order.
pub fn inspect(bytes: &[u8]) -> Result<Report> {
    recording(bytes, |_| Ok(()))
}

fn recording(bytes: &[u8], mut catalog: impl FnMut(&[u8]) -> Result<()>) -> Result<Report> {
    crate::check_size(bytes)?;
    let (reports, tail) = bytes.as_chunks::<129>();
    ensure!(tail.is_empty(), "truncated QC HID report");
    let mut device = Fragments::default();
    let mut host = Fragments::default();
    let mut budget = crate::MAX_INPUT_BYTES;
    let mut messages = vec![];
    for report in reports {
        let (stream, direction) = match report[0] {
            DEVICE => (&mut device, "from_device"),
            HOST => (&mut host, "to_device"),
            _ => anyhow::bail!("unknown QC HID report ID"),
        };
        if let Some(msg) = stream.feed(report, &mut budget)? {
            ensure!(messages.len() < MAX_MESSAGES, "too many QC messages");
            if report[0] == DEVICE && msg.command == session::MODEL_REPO {
                catalog(&msg.payload)?;
            }
            messages.push(MessageSummary {
                direction,
                command: msg.command,
                name: command_name(msg.command),
                compressed: msg.compressed,
                payload_bytes: msg.payload.len(),
            });
        }
    }
    ensure!(
        device.0.is_empty() && host.0.is_empty(),
        "incomplete QC HID message"
    );
    Ok(Report {
        reports: bytes.len() / 129,
        messages,
    })
}
