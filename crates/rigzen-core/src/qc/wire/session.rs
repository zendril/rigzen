//! Single-owner QC session. A separate permit is required for native creation.
pub(super) mod catalog;
pub(super) mod catalog_save;
mod library;
pub(super) mod sweep;
pub(in crate::qc) mod verification;
use super::{
    CONNECTION, DEVICE, DIRTY, ERROR, FILE, Fragments, KEEP_ALIVE, PAYLOAD, POSITION, PRESET,
    SCENE, VERSION, directory, directory::Directory,
};
mod mapped;
mod meter;
use crate::capture::{CopyCheck, CopyPermit, EditCheck, EditPermit, Qc};
use anyhow::{Context, Result, bail, ensure};
pub use library::read_asset_inventory;
pub use mapped::{SceneOutputs, select_mapped_scene};
pub(crate) use mapped::{check_scene_midi, native_scene_pc};
pub(in crate::qc) use meter::read_meter;
use prost::Message;
use serde::Serialize;
use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
pub use verification::{VerificationPermit, VerificationPlan, verification_status, verify_models};

const READ: u32 = 3;
const UPDATE: u32 = 1;
pub(super) const MODEL_REPO: u16 = 51;
const HEARTBEAT: Duration = Duration::from_millis(200);

/// An open, exclusively held QC interface. A timeout returns None. Short I/O
/// and disconnections must be errors. The caller always releases the handle.
pub trait Transport {
    fn send(&mut self, report: &[u8; 129]) -> Result<()>;
    fn receive(&mut self, timeout: Duration) -> Result<Option<[u8; 129]>>;
}

/// Two identical reads of a working grid. A false dirty flag alone cannot
/// prove equality with the saved file. Position and active scene are zero-based.
#[derive(Serialize)]
pub struct LiveSnapshot {
    pub device: &'static str,
    pub firmware: String,
    pub position: u32,
    pub active_scene: usize,
    pub dirty: bool,
    pub directory: Directory,
    #[serde(skip)]
    pub preset: Vec<u8>,
    #[serde(skip)]
    pub binding: directory::Binding,
    #[serde(skip)]
    listing: Vec<u8>,
    #[serde(skip)]
    model_repo: Option<Vec<u8>>,
    #[serde(skip)]
    folder: String,
}

impl LiveSnapshot {
    pub fn report(&self, private: bool) -> Result<serde_json::Value> {
        let mut qc = crate::qc::parse_binary(&self.preset)?;
        qc.firmware = Some(self.firmware.clone());
        qc.active_scene = Some(
            *qc.scenes
                .keys()
                .nth(self.active_scene)
                .context("invalid QC scene")?,
        );
        let mut report = serde_json::json!({"source":"live_working_grid","session":self,"qc":qc});
        if private {
            report["session"]["binding"] = serde_json::to_value(&self.binding)?;
        }
        Ok(report)
    }
    /// Private evidence from the existing handshake and stable directory
    /// reads. No model availability or saved-preset claim follows from it.
    pub fn target_data(&self) -> Result<(&[u8], &[u8])> {
        Ok((
            &self.listing,
            self.model_repo
                .as_deref()
                .context("no model repository in this observation")?,
        ))
    }

    fn capture(&self) -> Result<Qc> {
        let report = serde_json::to_vec_pretty(&self.report(true)?)?;
        Qc::decode(crate::digest(&report), &report, &self.preset)
    }
}

// Single-record native CREATE. Explicit optional fields preserve zero values.
// There is no binary payload, replace option or alternate setlist input.
#[derive(Message)]
struct Create {
    #[prost(uint32, optional, tag = "1")]
    action: Option<u32>,
    #[prost(uint64, tag = "2")]
    id: u64,
    #[prost(int32, optional, tag = "3")]
    kind: Option<i32>,
    #[prost(message, required, tag = "4")]
    folder: NewFile,
}
#[derive(Message)]
struct NewFile {
    #[prost(string, tag = "1")]
    key: String,
    #[prost(bool, optional, tag = "4")]
    factory: Option<bool>,
    #[prost(message, required, tag = "7")]
    record: Target,
}
#[derive(Message)]
struct Target {
    #[prost(int32, optional, tag = "2")]
    index: Option<i32>,
    #[prost(string, tag = "3")]
    name: String,
}

#[derive(Clone, Copy)]
pub enum CopyStep {
    Before,
    After,
}

#[derive(Message)]
struct Request {
    #[prost(uint32, tag = "1")]
    action: u32,
    #[prost(uint64, tag = "2")]
    id: u64,
}
#[derive(Message)]
struct Client {
    #[prost(uint32, tag = "1")]
    action: u32,
    #[prost(uint64, tag = "2")]
    id: u64,
    #[prost(string, tag = "11")]
    compatibility: String,
}
#[derive(Message)]
struct Version {
    #[prost(string, tag = "4")]
    version: String,
    #[prost(string, tag = "7")]
    app: String,
    #[prost(string, tag = "9")]
    serial: String,
    #[prost(uint32, optional, tag = "12")]
    model: Option<u32>,
    #[prost(bool, optional, tag = "14")]
    compatible: Option<bool>,
}
#[derive(Clone, Message, PartialEq)]
struct Position {
    #[prost(string, tag = "3")]
    folder: String,
    #[prost(uint32, optional, tag = "4")]
    index: Option<u32>,
    #[prost(bool, tag = "5")]
    factory: bool,
    #[prost(bool, tag = "6")]
    downloads: bool,
    #[prost(string, tag = "7")]
    download_key: String,
    #[prost(bool, tag = "8")]
    plugin: bool,
    #[prost(string, tag = "9")]
    plugin_key: String,
}
#[derive(Message)]
struct Catalog {
    #[prost(bytes = "vec", tag = "3")]
    payload: Vec<u8>,
}
#[derive(Message)]
struct Selected {
    #[prost(uint32, optional, tag = "3")]
    scene: Option<u32>,
}
#[derive(Message)]
struct Dirty {
    #[prost(bool, tag = "3")]
    dirty: bool,
}
#[derive(Message)]
struct PresetName {
    #[prost(string, tag = "2")]
    name: String,
}
#[derive(Message)]
struct Grid {
    #[prost(bytes = "vec", tag = "3")]
    preset: Vec<u8>,
}

struct Stable<T> {
    pointer: Position,
    scene: u32,
    dirty: bool,
    listing: Vec<u8>,
    preset: Vec<u8>,
    evidence: T,
}

struct Session<'a, T> {
    transport: &'a mut T,
    id: u64,
    heartbeat: Instant,
    fragments: Fragments,
    healthy: bool,
}

impl<T: Transport> Session<'_, T> {
    // Never fragment or retry an outbound command.
    fn send(&mut self, command: u16, body: &[u8]) -> Result<()> {
        let packet = super::host_report(command, body)?;
        self.healthy = false;
        self.transport.send(&packet)?;
        self.healthy = true;
        Ok(())
    }

    fn beat(&mut self) -> Result<()> {
        // KeepAlive(action=UPDATE, is_online=true).
        self.send(KEEP_ALIVE, &[8, 1, 24, 1])?;
        self.heartbeat = Instant::now();
        Ok(())
    }

    fn announce(&mut self) -> Result<()> {
        self.id += 1;
        let client = Client {
            action: UPDATE,
            id: self.id,
            compatibility: crate::firmware::COROS.into(),
        };
        self.send(VERSION, &client.encode_to_vec())?;
        self.receive(VERSION, self.id, |bytes| {
            let version = Version::decode(bytes)?;
            ensure!(
                version.compatible == Some(true),
                "QC did not confirm compatibility"
            );
            Ok(Some(()))
        })
    }

    fn request<M: Message + Default>(&mut self, command: u16) -> Result<M> {
        self.exchange(command, |bytes| Ok(Some(M::decode(bytes)?)))
    }

    fn directory(&mut self, key: &str) -> Result<Vec<u8>> {
        self.exchange(FILE, |bytes| directory::matching(bytes, key))
    }

    fn exchange<M>(
        &mut self,
        command: u16,
        select: impl Fn(&[u8]) -> Result<Option<M>>,
    ) -> Result<M> {
        self.id += 1;
        let mut query = Request {
            action: READ,
            id: self.id,
        }
        .encode_to_vec();
        if command == FILE {
            // File.omit_factory_content=true. No destination or preset bytes.
            query.extend_from_slice(&[88, 1]);
        }
        self.send(command, &query)?;
        self.receive(command, self.id, select)
    }

    fn receive<M>(
        &mut self,
        command: u16,
        expected: u64,
        mut select: impl FnMut(&[u8]) -> Result<Option<M>>,
    ) -> Result<M> {
        self.receive_stream(command, expected, |part| match part {
            Some(bytes) => select(bytes),
            None => Ok(None),
        })
    }

    fn receive_stream<M>(
        &mut self,
        command: u16,
        expected: u64,
        mut select: impl FnMut(Option<&[u8]>) -> Result<Option<M>>,
    ) -> Result<M> {
        let timeout = Duration::from_secs(match command {
            PRESET => 6,
            FILE => 25,
            _ => 3,
        });
        let deadline = Instant::now() + timeout;
        let mut budget = crate::MAX_INPUT_BYTES;
        // Report only counts, never identifiers or preset contents.
        let (mut reports, mut messages, mut wrong_id, mut no_id, mut acks, mut unmatched) =
            (0, 0, 0, 0, 0, 0);
        // Bound the number of reports even for a continuously streaming device.
        for _ in 0..(crate::MAX_INPUT_BYTES / 129) {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            if now.duration_since(self.heartbeat) >= HEARTBEAT {
                self.beat()?;
            }
            let wait = (deadline - now).min(HEARTBEAT.saturating_sub(self.heartbeat.elapsed()));
            if wait.is_zero() {
                continue;
            }
            self.healthy = false;
            let report = self.transport.receive(wait)?;
            self.healthy = true;
            if Instant::now() >= deadline {
                break;
            }
            let Some(report) = report else {
                if self.fragments.0.is_empty()
                    && let Some(result) = select(None)?
                {
                    return Ok(result);
                }
                continue;
            };
            reports += 1;
            ensure!(report[0] == DEVICE, "unexpected input report ID");
            let Some(msg) = self.fragments.feed(&report, &mut budget)? else {
                continue;
            };
            messages += 1;
            ensure!(msg.command != ERROR, "QC returned a device error");
            if msg.command != command {
                continue;
            }
            let header = Request::decode(msg.payload.as_slice())?;
            if header.id != expected {
                if header.id == 0 {
                    no_id += 1
                } else {
                    wrong_id += 1
                }
                continue;
            }
            if header.action == READ {
                acks += 1;
                continue;
            }
            ensure!(header.action == UPDATE, "unexpected QC response action");
            if let Some(result) = select(Some(&msg.payload))? {
                return Ok(result);
            }
            unmatched += 1;
        }
        bail!(
            "no fresh QC {} reply (command {command}, {reports} reports, {messages} messages, {no_id} missing IDs, {wrong_id} different IDs, {acks} READ acknowledgements, {unmatched} unrelated updates)",
            super::command_name(command).unwrap_or("unknown")
        )
    }

    fn identity(&mut self) -> Result<String> {
        // CorOS 4.1.0 emits Version without an ID, then asks the client for
        // its own version. Only this identity query and the catalog are untagged.
        self.send(VERSION, &[8, READ as u8])?;
        let version = self.receive(VERSION, 0, |payload| Ok(Some(Version::decode(payload)?)))?;
        ensure!(
            version.model == Some(0),
            "expected a full-size Quad Cortex identity"
        );
        ensure!(
            !version.serial.trim().is_empty(),
            "missing QC serial number"
        );
        ensure!(
            version.compatible != Some(false),
            "QC reported incompatible client"
        );
        crate::firmware::check_qc_identity(&version.version, &version.app)?;
        Ok(version.serial)
    }

    fn selection(&mut self) -> Result<(Position, u32, bool)> {
        let state = self.current()?;
        ensure!(!state.0.factory, "unverified local QC slot");
        Ok(state)
    }

    fn current(&mut self) -> Result<(Position, u32, bool)> {
        let p: Position = self.request(POSITION)?;
        ensure!(
            !p.folder.is_empty()
                && p.index.is_some_and(|i| i < 256)
                && !p.downloads
                && !p.plugin
                && p.plugin_key.is_empty()
                && p.download_key.is_empty(),
            "unverified local QC slot"
        );
        let state: Selected = self.request(SCENE)?;
        let scene = state
            .scene
            .filter(|n| *n < 8)
            .context("invalid or missing QC scene")?;
        let dirty: Dirty = self.request(DIRTY)?;
        Ok((p, scene, dirty.dirty))
    }

    fn catalog(&mut self, serial: &str) -> Result<Vec<u8>> {
        // A ModelRepo READ enables the QC's state stream. It responds with
        // an untagged catalog. Do not use this as a preset or state response.
        self.send(MODEL_REPO, &[8, READ as u8])?;
        let model_repo = self.receive(MODEL_REPO, 0, |payload| {
            let catalog = Catalog::decode(payload)?;
            Ok((!catalog.payload.is_empty()).then_some(catalog.payload))
        })?;
        ensure!(
            self.identity()? == serial,
            "QC identity changed during handshake"
        );
        Ok(model_repo)
    }

    fn snapshot(&mut self, serial: &str, observed_us: u64) -> Result<LiveSnapshot> {
        let model_repo = self.catalog(serial)?;
        let mut snapshot = self.observe(serial, observed_us)?;
        snapshot.model_repo = Some(model_repo);
        Ok(snapshot)
    }

    fn revalidate(&mut self, serial: &str, before: &LiveSnapshot) -> Result<()> {
        // Revalidate after all filesystem I/O, on the same exclusive handle.
        ensure!(
            self.identity()? == serial,
            "QC identity changed before send"
        );
        ensure!(
            self.directory(&before.folder)? == before.listing,
            "QC directory changed before send"
        );
        let latest: Grid = self.request(PRESET)?;
        ensure!(
            latest.preset == before.preset,
            "QC grid changed before send"
        );
        let (pointer, scene, dirty) = self.selection()?;
        ensure!(
            pointer.folder == before.folder
                && pointer.index == Some(before.position)
                && scene as usize == before.active_scene
                && dirty == before.dirty,
            "QC selection or dirty state changed before send"
        );
        Ok(())
    }

    // The first correlated state reply can still have the old dirty
    // flag after an edit or its inverse.
    // Poll only read requests. Stop immediately on any selection change.
    fn wait_for_dirty_transition(&mut self, before: &LiveSnapshot) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(1);
        loop {
            let (pointer, scene, dirty) = self.selection()?;
            ensure!(
                pointer.folder == before.folder
                    && pointer.index == Some(before.position)
                    && scene as usize == before.active_scene,
                "QC selection changed after edit"
            );
            if dirty != before.dirty || Instant::now() >= deadline {
                // On timeout still gather stable evidence. Both directions
                // require exact bytes. Only the forward edit requires dirty.
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn confirm_selection(&mut self, expected: &(Position, u32, bool)) -> Result<()> {
        let (position, scene, dirty) = self.selection()?;
        ensure!(
            position == expected.0,
            "QC preset selection changed during readback"
        );
        ensure!(scene == expected.1, "QC scene changed during readback");
        ensure!(dirty == expected.2, "QC dirty flag changed during readback");
        Ok(())
    }

    fn stable<R>(
        &mut self,
        serial: &str,
        validate: impl FnOnce(u32, &[u8], &[u8]) -> Result<R>,
    ) -> Result<Stable<R>> {
        self.stable_by(serial, validate, <[u8]>::eq)
    }

    fn stable_by<R>(
        &mut self,
        serial: &str,
        validate: impl FnOnce(u32, &[u8], &[u8]) -> Result<R>,
        same: fn(&[u8], &[u8]) -> bool,
    ) -> Result<Stable<R>> {
        let before = self.selection()?;
        let position = before.0.index.context("missing position")?;
        let listing = self.directory(&before.0.folder)?;
        self.confirm_selection(&before)?;
        let a: Grid = self.request(PRESET)?;
        let evidence = validate(position, &listing, &a.preset)?;
        self.confirm_selection(&before)?;
        let b: Grid = self.request(PRESET)?;
        ensure!(same(&a.preset, &b.preset), "QC working preset changed");
        ensure!(
            self.directory(&before.0.folder)? == listing,
            "QC directory changed"
        );
        self.confirm_selection(&before)?;
        ensure!(self.identity()? == serial, "QC identity changed");
        Ok(Stable {
            pointer: before.0,
            scene: before.1,
            dirty: before.2,
            listing,
            preset: a.preset,
            evidence,
        })
    }

    fn observe(&mut self, serial: &str, observed_us: u64) -> Result<LiveSnapshot> {
        let sample = self.stable(serial, |position, listing, preset| {
            let name = PresetName::decode(preset)?.name;
            Directory::checked(listing, position, &name, serial, observed_us)
        })?;
        let (directory, binding) = sample.evidence;
        Ok(LiveSnapshot {
            device: "Quad Cortex",
            firmware: crate::firmware::COROS.into(),
            position: sample.pointer.index.context("missing position")?,
            binding,
            directory,
            active_scene: sample.scene as usize,
            dirty: sample.dirty,
            preset: sample.preset,
            listing: sample.listing,
            model_repo: None,
            folder: sample.pointer.folder,
        })
    }
}

/// Read a working preset without recall. Does not reset communication buffers
/// or use an existing session. The quiet check supplements exclusive ownership.
pub fn read_snapshot(transport: &mut impl Transport) -> Result<LiveSnapshot> {
    connected(transport, |session, serial, start| {
        session.snapshot(serial, start)
    })
}

/// Recorded replies only. A READ acknowledgement is not a catalog.
pub(crate) fn recorded_catalog(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut result = None;
    super::recording(bytes, |msg| {
        let header = Request::decode(msg)?;
        if header.action == READ {
            return Ok(());
        }
        ensure!(
            header.action == UPDATE && header.id == 0 && result.is_none(),
            "ambiguous QC ModelRepo reply"
        );
        let reply = Catalog::decode(msg)?;
        ensure!(!reply.payload.is_empty(), "empty QC ModelRepo reply");
        result = Some(reply.payload);
        Ok(())
    })?;
    result.context("no QC ModelRepo reply")
}

/// Only the existing handshake and ModelRepo READ. No preset or directory requests.
pub fn read_model_repo(transport: &mut impl Transport) -> Result<Vec<u8>> {
    connected(transport, |session, serial, _| session.catalog(serial))
}

impl<T: Transport> Session<'_, T> {
    fn vacant(
        &mut self,
        serial: &str,
        start: u64,
        position: u8,
        catalog: Vec<u8>,
    ) -> Result<super::VacantGrid> {
        self.vacant_by(serial, start, position, catalog, <[u8]>::eq)
    }

    fn trial(
        &mut self,
        serial: &str,
        start: u64,
        position: u8,
        catalog: Vec<u8>,
    ) -> Result<super::VacantGrid> {
        self.vacant_by(serial, start, position, catalog, super::latch::same)
    }

    fn vacant_by(
        &mut self,
        serial: &str,
        start: u64,
        position: u8,
        catalog: Vec<u8>,
        same: fn(&[u8], &[u8]) -> bool,
    ) -> Result<super::VacantGrid> {
        let sample = self.stable_by(
            serial,
            |selected, listing, _| {
                ensure!(
                    selected == u32::from(position),
                    "QC is not on the requested vacant position"
                );
                directory::vacant(listing, position)?;
                Ok(())
            },
            same,
        )?;
        let state = super::vacant::Observation {
            device: crate::digest(&serde_json::to_vec(&("qc-device-v1", serial))?),
            observed_us: start,
            position,
            active_scene: sample.scene as u8,
            dirty: sample.dirty,
        };
        super::VacantGrid::new(state, sample.preset, sample.listing, catalog)
    }
}

/// Read only the already selected position. Never select, clear or
/// infer a clean working buffer from the directory entry alone.
pub fn read_vacant(transport: &mut impl Transport, position: u8) -> Result<super::VacantGrid> {
    connected(transport, |session, serial, start| {
        let catalog = session.catalog(serial)?;
        session.trial(serial, start, position, catalog)
    })
}

impl<T: Transport> Session<'_, T> {
    fn created(
        &mut self,
        serial: &str,
        start: u64,
        position: u8,
        catalog: Vec<u8>,
    ) -> Result<super::CreatedGrid> {
        let sample = self.stable(serial, |selected, listing, _| {
            ensure!(
                selected == u32::from(position),
                "QC is not on the requested creation position"
            );
            directory::title(listing, position)
        })?;
        let state = super::vacant::Observation {
            device: crate::digest(&serde_json::to_vec(&("qc-device-v1", serial))?),
            observed_us: start,
            position,
            active_scene: sample.scene as u8,
            dirty: sample.dirty,
        };
        Ok(super::CreatedGrid {
            state,
            preset: sample.preset,
            listing: sample.listing,
            catalog,
        })
    }
}

/// Stable read only, including when the working and directory titles differ.
pub fn read_created(transport: &mut impl Transport, position: u8) -> Result<super::CreatedGrid> {
    connected(transport, |session, serial, start| {
        let catalog = session.catalog(serial)?;
        session.created(serial, start, position, catalog)
    })
}

mod save;
pub use save::{SaveStep, save_working};
mod working;
pub use working::{WorkingStep, build_working};
mod select;
pub use select::{
    DiscardStep, LeaveStep, SelectionStep, VacantSelectionStep, discard_trial, leave_created,
    select_from_vacant, select_position,
};

fn now_us() -> Result<u64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_micros()
        .try_into()?)
}

/// Journal a verified backup before the final guards. The callback must finish
/// synchronously. If the send or a later observation fails, stop unconditionally.
pub fn copy_to_empty<T: Transport>(
    transport: &mut T,
    permit: CopyPermit,
    mut archive: impl FnMut(CopyStep, &LiveSnapshot) -> Result<()>,
) -> Result<CopyCheck> {
    connected(transport, |session, serial, start| {
        let before = session.snapshot(serial, start)?;
        let baseline = before.capture()?;
        permit.require_source(&baseline)?;
        let (index, name) = permit.target();
        directory::check_keys(&before.listing, name)?;
        archive(CopyStep::Before, &before)?;
        session.revalidate(serial, &before)?;
        session.id += 1;
        let request = create(session.id, &before.folder, index, name);
        // This is the only persistent operation. An acknowledgement alone
        // cannot verify the result. Only fresh, correlated reads count.
        session.send(FILE, &request.encode_to_vec())?;
        let after = session.observe(serial, now_us()?)?;
        archive(CopyStep::After, &after)?;
        permit.assess(&baseline, &after.capture()?)
    })
}

// Sparse Grid UPDATE. These types have no fields for a preset name,
// model ID, assignment, switch, routing or any other parameter.
// Required numeric fields encode zero even in the first row/column.
#[derive(Message)]
struct GridEdit {
    #[prost(uint32, tag = "1")]
    action: u32,
    #[prost(uint64, tag = "2")]
    id: u64,
    #[prost(message, required, tag = "3")]
    preset: EditedPreset,
}
#[derive(Message)]
struct EditedPreset {
    #[prost(message, required, tag = "11")]
    chain: EditedChain,
}
#[derive(Message)]
struct EditedChain {
    #[prost(message, required, tag = "5")]
    model: EditedModel,
    #[prost(uint32, required, tag = "14")]
    row: u32,
}
#[derive(Message)]
struct EditedModel {
    #[prost(message, required, tag = "2")]
    param: EditedParameter,
    #[prost(uint32, required, tag = "5")]
    column: u32,
}
#[derive(Message)]
struct EditedParameter {
    #[prost(message, required, tag = "5")]
    value: ScalarValue,
    #[prost(uint32, required, tag = "6")]
    index: u32,
}
#[derive(Message)]
struct ScalarValue {
    #[prost(float, required, tag = "2")]
    normalized: f32,
}

/// One unsaved continuous control. Never retry, recall, save or issue an
/// inverse automatically, including on an indeterminate transport error.
pub fn edit_control<T: Transport>(
    transport: &mut T,
    permit: EditPermit,
    mut archive: impl FnMut(CopyStep, &LiveSnapshot) -> Result<()>,
) -> Result<EditCheck> {
    connected(transport, |session, serial, start| {
        let before = session.snapshot(serial, start)?;
        let baseline = before.capture()?;
        let (row, column, index, normalized) = permit.scalar(&baseline)?;
        archive(CopyStep::Before, &before)?;
        session.revalidate(serial, &before)?;
        session.id += 1;
        let request = update_scalar(session.id, row, column, index, normalized);
        session.send(super::GRID, &request.encode_to_vec())?;
        session.wait_for_dirty_transition(&before)?;
        let after = session.observe(serial, now_us()?)?;
        archive(CopyStep::After, &after)?;
        permit.assess(&baseline, &after.capture()?)
    })
}

// Pure codecs shared with the offline receiver. They have no transport and
// cannot authorize an operation. Live calls continue to require permits.
fn create(id: u64, key: &str, index: u32, name: &str) -> Create {
    Create {
        action: Some(0),
        id,
        kind: Some(0),
        folder: NewFile {
            key: key.to_owned(),
            factory: Some(false),
            record: Target {
                index: Some(index as i32),
                name: name.to_owned(),
            },
        },
    }
}

pub(in crate::qc) fn save_request(id: u64, key: &str, index: u8, name: &str) -> Result<Vec<u8>> {
    let body = create(id, key, u32::from(index), name).encode_to_vec();
    ensure!(
        id != 0 && !key.is_empty() && body.len() <= PAYLOAD - 8,
        "invalid QC CREATE size or identity"
    );
    super::check_report(FILE, &body)
}

pub(in crate::qc) fn read_save(body: &[u8], id: u64, key: &str) -> Result<(u8, String)> {
    let msg = Create::decode(body)?;
    let position = u8::try_from(msg.folder.record.index.context("missing QC destination")?)?;
    let name = msg.folder.record.name;
    ensure!(
        body == save_request(id, key, position, &name)?,
        "unexpected or noncanonical QC save request"
    );
    Ok((position, name))
}

fn update_scalar(id: u64, row: u32, column: u32, index: u32, normalized: f32) -> GridEdit {
    let param = EditedParameter {
        value: ScalarValue { normalized },
        index,
    };
    let model = EditedModel { param, column };
    let chain = EditedChain { model, row };
    GridEdit {
        action: UPDATE,
        id,
        preset: EditedPreset { chain },
    }
}

pub(in crate::qc) fn match_scalar(
    body: &[u8],
    id: u64,
    row: u8,
    column: u8,
    index: usize,
    normalized: f32,
) -> Result<()> {
    let expected = update_scalar(
        id,
        row.into(),
        column.into(),
        u32::try_from(index)?,
        normalized,
    );
    ensure!(
        expected.encode_to_vec() == body,
        "QC sparse and guarded scalar encoders disagree"
    );
    Ok(())
}

pub(in crate::qc) fn rehearse_scalar(
    id: u64,
    row: u8,
    column: u8,
    index: usize,
    normalized: f32,
) -> Result<f32> {
    ensure!(
        id > 0 && row < 4 && column < 8 && index < 128 && (0.0..=1.0).contains(&normalized),
        "invalid QC scalar"
    );
    let body = update_scalar(
        id,
        row.into(),
        column.into(),
        u32::try_from(index)?,
        normalized,
    )
    .encode_to_vec();
    ensure!(body.len() <= PAYLOAD - 8, "oversized QC scalar request");
    let msg = GridEdit::decode(body.as_slice())?;
    let chain = msg.preset.chain;
    ensure!(
        msg.id == id
            && msg.action == UPDATE
            && chain.row == u32::from(row)
            && chain.model.column == u32::from(column)
            && chain.model.param.index as usize == index
            && chain.model.param.value.normalized.to_bits() == normalized.to_bits(),
        "QC scalar payload changed"
    );
    Ok(chain.model.param.value.normalized)
}

fn connected<T: Transport, R>(
    transport: &mut T,
    operation: impl FnOnce(&mut Session<'_, T>, &str, u64) -> Result<R>,
) -> Result<R> {
    ensure!(
        transport.receive(Duration::from_millis(1500))?.is_none(),
        "QC traffic already present. Close other clients and wait for the session to expire"
    );
    // Distinguish runs in separate processes as well as consecutive sessions.
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let now = now_us()?;
    let start = SEQUENCE
        .update(Ordering::Relaxed, Ordering::Relaxed, |last| {
            last.max(now) + 128
        })
        .max(now);
    let mut session = Session {
        transport,
        id: start,
        heartbeat: Instant::now(),
        fragments: Fragments::default(),
        healthy: true,
    };
    session.beat()?;
    let serial = session.identity().context("QC initial identity check")?;
    session
        .announce()
        .context("QC compatibility confirmation")?;
    session.send(CONNECTION, &[16, 1])?;
    let result = operation(&mut session, &serial, start);
    if session.healthy {
        let close = session.send(CONNECTION, &[16, 0]);
        if result.is_ok() {
            close.context("could not end QC session")?
        }
    }
    result
}
