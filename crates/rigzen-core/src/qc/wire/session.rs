//! Experimental single-owner QC read session. No generic outbound command API.
use super::{
    CONNECTION, DEVICE, DIRTY, ERROR, FILE, FIRST, Fragments, HOST, KEEP_ALIVE, LAST, PAYLOAD,
    POSITION, PRESET, SCENE, VERSION, directory, directory::Directory,
};
use anyhow::{Context, Result, bail, ensure};
use prost::Message;
use serde::Serialize;
use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const READ: u32 = 3;
const UPDATE: u32 = 1;
const MODEL_REPO: u16 = 51;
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
}

// Minimal wire projections. Outbound messages never carry a preset,
// selection, file operation, or a dirty flag.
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
#[derive(Message, PartialEq)]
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

struct Session<'a, T> {
    transport: &'a mut T,
    id: u64,
    heartbeat: Instant,
    fragments: Fragments,
    healthy: bool,
}

impl<T: Transport> Session<'_, T> {
    // Session messages and READ requests always fit one report.
    fn send(&mut self, command: u16, body: &[u8]) -> Result<()> {
        ensure!(body.len() <= PAYLOAD - 8, "QC request too long");
        let mut packet = [0u8; 129];
        packet[..3].copy_from_slice(&[HOST, (body.len() + 8) as u8, FIRST | LAST]);
        let end = 3 + body.len();
        packet[3..end].copy_from_slice(body);
        packet[end..end + 2].copy_from_slice(&command.to_le_bytes());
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
            compatibility: "4.1.0".into(),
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
        select: impl Fn(&[u8]) -> Result<Option<M>>,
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
            let Some(report) = report else { continue };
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
            if let Some(result) = select(&msg.payload)? {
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
        // Some versions place the release string in the git hash field.
        let dotted = |s: &str| {
            let s = s.strip_prefix('v').unwrap_or(s);
            s.contains('.') && s.split('.').all(|n| n.parse::<u32>().is_ok())
        };
        let fw = if dotted(&version.version) {
            version.version
        } else {
            version.app
        };
        ensure!(
            matches!(fw.as_str(), "4.1.0" | "v4.1.0"),
            "only CorOS 4.1.0 is supported"
        );
        Ok(version.serial)
    }

    fn selection(&mut self) -> Result<(Position, u32, bool)> {
        let p: Position = self.request(POSITION)?;
        ensure!(
            !p.folder.is_empty()
                && p.index.is_some_and(|i| i < 256)
                && !p.factory
                && !p.downloads
                && !p.plugin,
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

    fn snapshot(&mut self, serial: &str, observed_us: u64) -> Result<LiveSnapshot> {
        // A ModelRepo READ enables the QC's state stream. It responds with
        // an untagged catalog. Do not use this as a preset or state response.
        self.send(MODEL_REPO, &[8, READ as u8])?;
        self.receive(MODEL_REPO, 0, |payload| {
            let catalog = Catalog::decode(payload)?;
            Ok((!catalog.payload.is_empty()).then_some(()))
        })?;
        ensure!(
            self.identity()? == serial,
            "QC identity changed during handshake"
        );
        let before = self.selection()?;
        let position = before.0.index.context("missing position")?;
        let listing = self.directory(&before.0.folder)?;
        ensure!(
            self.selection()? == before,
            "QC selection or dirty state changed"
        );
        let a: Grid = self.request(PRESET)?;
        let name = PresetName::decode(a.preset.as_slice())?.name;
        let (directory, binding) =
            Directory::checked(&listing, position, &name, serial, observed_us)?;
        ensure!(
            self.selection()? == before,
            "QC selection or dirty state changed"
        );
        let b: Grid = self.request(PRESET)?;
        ensure!(a.preset == b.preset, "QC working preset changed");
        ensure!(
            self.directory(&before.0.folder)? == listing,
            "QC directory changed"
        );
        ensure!(
            self.selection()? == before,
            "QC selection or dirty state changed"
        );
        ensure!(self.identity()? == serial, "QC identity changed");
        Ok(LiveSnapshot {
            device: "Quad Cortex",
            firmware: "4.1.0".into(),
            position,
            binding,
            directory,
            active_scene: before.1 as usize,
            dirty: before.2,
            preset: a.preset,
        })
    }
}

/// Read a working preset without recall. Does not reset communication buffers
/// or use an existing session. The quiet check supplements exclusive ownership.
pub fn read_snapshot(transport: &mut impl Transport) -> Result<LiveSnapshot> {
    ensure!(
        transport.receive(Duration::from_millis(1500))?.is_none(),
        "QC traffic already present. Close other clients and wait for the session to expire"
    );
    // Distinguish runs in separate processes as well as consecutive sessions.
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_micros() as u64;
    let start = SEQUENCE
        .update(Ordering::Relaxed, Ordering::Relaxed, |last| {
            last.max(now) + 32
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
    let result = session.snapshot(&serial, start);
    if session.healthy {
        let close = session.send(CONNECTION, &[16, 0]);
        if result.is_ok() {
            close.context("could not end QC session")?
        }
    }
    result
}
