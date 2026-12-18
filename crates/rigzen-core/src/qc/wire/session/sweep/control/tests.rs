//! All reports are generated here. No attached instrument or audio driver.
use super::super::{IO_SETTINGS, Phones, Port, Ports, Settings};
use super::*;
use crate::qc::{
    preset::{Block, Bypass, BypassRow, Chain, Flag, Param, Preset, Split},
    sweep::Isolation,
    wire::{
        CONNECTION, DEVICE, DIRTY, FILE, FIRST, HOST, KEEP_ALIVE, LAST, PAYLOAD, VERSION,
        inspect_sweep,
        session::{Catalog, Dirty, MODEL_REPO, READ, Request, Selected, Version},
    },
};
use serde_json::json;
use std::collections::VecDeque;

fn control(hash: u32, values: &[f32]) -> Block {
    Block {
        hash,
        params: values
            .iter()
            .map(|v| Param {
                param_values: vec![serde_json::from_value(json!({"float_value":v})).unwrap()],
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    }
}

fn preset(factory: bool) -> Preset {
    let mut p = Preset {
        name: if factory { "Sun" } else { "Oak" }.into(),
        default_scene: Some(0),
        scene_labels: vec![String::new(); 8],
        ..Default::default()
    };
    for r in 0..4 {
        let connected = r == 0 || (factory && r == 2);
        let mut models = (0..8).map(|_| Block::default()).collect::<Vec<_>>();
        if connected {
            models[3] = control(16005, &[0.5]);
        }
        p.chains.push(Chain {
            in_portid: u32::from(connected),
            out_portid: if factory && r == 0 { 16 } else { 19 },
            models,
            input_control: vec![control(28000, &[0., 0., 0., 0.5])],
            output_control: vec![control(23000, &[0.77, 0.5, 0., 0.])],
            ..Default::default()
        });
        p.bypass.push(BypassRow {
            columns: (0..8)
                .map(|_| Bypass {
                    scenes: (0..8).map(|_| Flag::default()).collect(),
                    scene_mode: Some(false),
                })
                .collect(),
        });
    }
    p
}

fn settings(muted: bool) -> Settings {
    Settings {
        xlr_linked: Some(true),
        trs_linked: Some(true),
        ports: Some(Ports {
            outputs: [4, 5, 1, 6, 7, 2, 8, 9]
                .map(|id| Port {
                    id: Some(id),
                    muted: Some(muted && id <= 2),
                    plugged: None,
                })
                .to_vec(),
            phones: Some(Phones {
                plugged: Some(false),
            }),
        }),
    }
}

#[derive(Clone, Message)]
struct Record {
    #[prost(string, tag = "1")]
    key: String,
    #[prost(string, tag = "3")]
    name: String,
}
#[derive(Message)]
struct Folder {
    #[prost(string, tag = "1")]
    key: String,
    #[prost(string, tag = "3")]
    name: String,
    #[prost(bool, tag = "4")]
    factory: bool,
    #[prost(message, repeated, tag = "7")]
    files: Vec<Record>,
}
#[derive(Message)]
struct Listing {
    #[prost(uint32, required, tag = "3")]
    kind: u32,
    #[prost(message, optional, tag = "4")]
    folder: Option<Folder>,
}

#[derive(Default, Clone, Copy, PartialEq)]
enum Fault {
    #[default]
    None,
    Unplug,
    ExtraEdit,
    Unmute,
    RefuseCheckpoint,
    Cancel,
    BadCapture,
    StickyDirty,
    Lag,
    WrongRecall,
    Directory,
    H90,
    Sidechain,
    UnmuteOnRecall,
    InvalidControl,
}

struct Device {
    pending: VecDeque<[u8; 129]>,
    factory: bool,
    scene: u32,
    dirty: bool,
    grid: Preset,
    fault: Fault,
    writes: Vec<(u32, Option<u32>, Option<u32>)>,
    recalls: usize,
    stale_dirty: Option<bool>,
    opened: bool,
}

impl Device {
    fn recalled_grid(&self) -> Preset {
        let mut p = preset(self.factory);
        if self.factory && self.fault == Fault::Sidechain {
            p.chains[0].models[3].sidechain_sink_flag = Some(true);
        }
        if self.factory && self.fault == Fault::InvalidControl {
            p.chains[0].models[3].params[0].param_values =
                vec![crate::qc::preset::ParamValue::decode(&[21, 0, 0, 192, 127][..]).unwrap()];
        }
        p
    }

    fn new() -> Self {
        Self {
            pending: VecDeque::new(),
            factory: false,
            scene: 1,
            dirty: false,
            grid: preset(false),
            fault: Fault::None,
            writes: vec![],
            recalls: 0,
            stale_dirty: None,
            opened: false,
        }
    }
    fn reply(&mut self, cmd: u16, id: u64, msg: impl Message) {
        let mut data = Request { action: UPDATE, id }.encode_to_vec();
        data.extend(msg.encode_to_vec());
        data.extend(cmd.to_le_bytes());
        data.extend([0; 6]);
        let count = data.len().div_ceil(PAYLOAD);
        for (i, chunk) in data.chunks(PAYLOAD).enumerate() {
            let mut packet = [0; 129];
            packet[0] = DEVICE;
            packet[1] = chunk.len() as u8;
            if i == 0 {
                packet[2] |= FIRST;
            }
            if i + 1 == count {
                packet[2] |= LAST;
            }
            packet[3..3 + chunk.len()].copy_from_slice(chunk);
            self.pending.push_back(packet);
        }
    }
    fn folder(&mut self, id: u64, factory: bool) {
        let mut files = vec![Record::default(); 256];
        let pos = if factory { 130 } else { 0 };
        files[pos] = Record {
            key: "slot".into(),
            name: preset(factory).name,
        };
        if self.fault == Fault::Directory && !self.writes.is_empty() {
            files[11] = Record {
                key: "changed".into(),
                name: "Other".into(),
            };
        }
        self.reply(
            FILE,
            id,
            Listing {
                kind: 0,
                folder: Some(Folder {
                    key: if factory { "f" } else { "u" }.into(),
                    name: if factory { "Factory" } else { "Test" }.into(),
                    factory,
                    files,
                }),
            },
        );
    }
}

impl Transport for Device {
    fn send(&mut self, packet: &[u8; 129]) -> Result<()> {
        assert_eq!(packet[0], HOST);
        assert_eq!(packet[2], FIRST | LAST);
        let end = 3 + packet[1] as usize - 8;
        let cmd = u16::from_le_bytes(packet[end..end + 2].try_into()?);
        let body = &packet[3..end];
        if cmd == KEEP_ALIVE {
            assert_eq!(body, [8, 1, 24, 1]);
            return Ok(());
        }
        if cmd == CONNECTION {
            self.opened = body == [16, 1];
            return Ok(());
        }
        let req = Request::decode(body)?;
        let id = req.id;
        match (cmd, req.action) {
            (VERSION, READ | UPDATE) => self.reply(
                VERSION,
                id,
                Version {
                    serial: "test-unit".into(),
                    version: "4.1.0".into(),
                    model: Some(0),
                    compatible: Some(true),
                    ..Default::default()
                },
            ),
            (MODEL_REPO, READ) => self.reply(cmd, id, Catalog { payload: vec![1] }),
            (IO_SETTINGS, READ) => self.reply(
                cmd,
                id,
                settings(
                    (self.fault != Fault::Unmute || self.writes.len() < 2)
                        && (self.fault != Fault::UnmuteOnRecall || !self.factory),
                ),
            ),
            (POSITION, READ) => self.reply(
                cmd,
                id,
                Position {
                    folder: if self.factory { "f" } else { "u" }.into(),
                    index: Some(if self.factory { 130 } else { 0 }),
                    factory: self.factory,
                    ..Default::default()
                },
            ),
            (SCENE, READ) => self.reply(
                cmd,
                id,
                Selected {
                    scene: Some(self.scene),
                },
            ),
            (DIRTY, READ) => {
                let dirty = self.stale_dirty.take().unwrap_or(self.dirty);
                self.reply(cmd, id, Dirty { dirty })
            }
            (PRESET, READ) => self.reply(
                cmd,
                id,
                Grid {
                    preset: self.grid.encode_to_vec(),
                },
            ),
            (FILE, READ) => {
                assert_eq!(req.encode_to_vec(), body);
                self.folder(id, false);
                self.folder(id, true);
                self.reply(
                    cmd,
                    id,
                    Listing {
                        kind: 1,
                        folder: None,
                    },
                );
            }
            (POSITION, UPDATE) => {
                let msg = Recall::decode(body)?;
                assert_eq!(msg.encode_to_vec(), body);
                assert_eq!(msg.folder, if msg.factory { "f" } else { "u" });
                assert_eq!(msg.position, if msg.factory { 130 } else { 0 });
                assert_eq!(
                    self.grid.encode_to_vec(),
                    self.recalled_grid().encode_to_vec(),
                    "recall would discard edits"
                );
                self.recalls += 1;
                self.factory = msg.factory;
                self.grid = self.recalled_grid();
                self.scene = 0;
                self.dirty = false;
                if self.fault == Fault::WrongRecall {
                    self.grid.name = "Wrong".into();
                }
            }
            (SCENE, UPDATE) => {
                let msg = Scene::decode(body)?;
                assert_eq!(msg.encode_to_vec(), body);
                self.scene = msg.scene;
            }
            (GRID, UPDATE) => {
                let msg = Patch::decode(body)?;
                assert_eq!(msg.encode_to_vec(), body, "unexpected extra grid fields");
                let e = msg.preset.chain;
                assert!(e.input.is_some() ^ e.output.is_some());
                assert_eq!(
                    e.row,
                    if e.output.is_some() && self.factory {
                        2
                    } else {
                        0
                    }
                );
                let lane = &mut self.grid.chains[e.row as usize];
                if let Some(port) = e.input {
                    lane.in_portid = port;
                }
                if let Some(port) = e.output {
                    lane.out_portid = port;
                }
                self.writes.push((e.row, e.input, e.output));
                if self.fault == Fault::Lag {
                    self.stale_dirty = Some(self.dirty);
                }
                self.dirty = self.fault == Fault::StickyDirty
                    || self.grid.encode_to_vec() != preset(self.factory).encode_to_vec();
                if self.writes.len() == 2 {
                    match self.fault {
                        Fault::Unplug => bail!("test disconnect"),
                        Fault::ExtraEdit => self.grid.tempo = Some(123),
                        _ => (),
                    }
                }
            }
            _ => panic!("unexpected command or write {cmd} {}", req.action),
        }
        Ok(())
    }
    fn receive(&mut self, _: Duration) -> Result<Option<[u8; 129]>> {
        Ok(self.pending.pop_front())
    }
}

#[derive(Default)]
struct Adapter {
    fault: Fault,
    captures: usize,
    checkpoints: Vec<Checkpoint>,
    grids: Vec<Vec<u8>>,
    cancel: Arc<AtomicBool>,
}
impl SweepIo for Adapter {
    fn checkpoint(&mut self, step: Checkpoint, data: &[u8]) -> Result<()> {
        self.grids.push(data.to_vec());
        self.checkpoints.push(step);
        if matches!(step, Checkpoint::Usb(_)) {
            if self.fault == Fault::RefuseCheckpoint {
                bail!("test disk error")
            }
            if self.fault == Fault::Cancel {
                self.cancel.store(true, Ordering::Release);
            }
        }
        Ok(())
    }
    fn verify_h90(&mut self, _: u8) -> Result<()> {
        ensure!(self.fault != Fault::H90, "test H90 changed");
        Ok(())
    }
    fn capture(&mut self, index: usize, guard: Arc<Watchdog>) -> Result<()> {
        assert_eq!(index, self.captures);
        assert!(guard.valid());
        self.captures += 1;
        ensure!(self.fault != Fault::BadCapture, "test ASIO error");
        Ok(())
    }
}

fn prepare(dev: &mut Device, rehearse: bool) -> Plan {
    let (inv, grid) = inspect_sweep(dev).unwrap();
    let signal = crate::audio::Signal::prepare(&crate::audio::demo_reference(), 12).unwrap();
    Plan::prepare(
        &serde_json::to_vec(&inv).unwrap(),
        &grid,
        &["Test:1A:B".into(), "Factory:17C:D".into()],
        signal.plan(),
        Isolation {
            h90_slot: Some(2),
            ..Default::default()
        },
        rehearse,
    )
    .unwrap()
}

fn execute(fault: Fault, rehearse: bool) -> (Device, Adapter, Result<SweepReport>) {
    let mut dev = Device::new();
    let plan = prepare(&mut dev, rehearse);
    let id = plan.preview()["plan_id"].as_str().unwrap().to_string();
    dev.fault = fault;
    let mut io = Adapter {
        fault,
        ..Default::default()
    };
    let cancel = io.cancel.clone();
    let result = run_sweep(&mut dev, plan.authorize(&id).unwrap(), &mut io, cancel);
    (dev, io, result)
}

#[test]
fn route_check_is_bound_separately_and_never_routes_or_captures() {
    let mut dev = Device::new();
    let rehearsal = prepare(&mut dev, true);
    let id = rehearsal.preview()["plan_id"].as_str().unwrap().to_owned();
    let check = rehearsal.check_routes_only().unwrap();
    assert_ne!(id, check.preview()["plan_id"]);
    assert_eq!(check.preview()["playback"], false);
    assert!(check.authorize(&id).is_err());
    assert!(prepare(&mut dev, false).check_routes_only().is_err());
    for fault in [
        Fault::None,
        Fault::Sidechain,
        Fault::InvalidControl,
        Fault::WrongRecall,
        Fault::H90,
        Fault::UnmuteOnRecall,
    ] {
        let mut dev = Device::new();
        let check = prepare(&mut dev, true).check_routes_only().unwrap();
        let id = check.preview()["plan_id"].as_str().unwrap().to_owned();
        dev.fault = fault;
        let mut io = Adapter {
            fault,
            ..Default::default()
        };
        let cancel = io.cancel.clone();
        let result = run_sweep(&mut dev, check.authorize(&id).unwrap(), &mut io, cancel);
        assert!(dev.writes.is_empty());
        assert_eq!(io.captures, 0);
        assert!(!dev.opened);
        if !matches!(
            fault,
            Fault::None | Fault::Sidechain | Fault::InvalidControl
        ) {
            assert!(result.is_err());
            continue;
        }
        let report = result.unwrap();
        assert!(report.restored && !report.rehearsal && report.passes.is_empty());
        assert!(!dev.factory && !dev.dirty && dev.scene == 1);
        let data = serde_json::to_value(report).unwrap();
        let routes = data["route_checks"].as_array().unwrap();
        assert_eq!(routes.len(), 2);
        assert_eq!(routes[0]["eligible"]["output_row"], 1);
        assert_eq!(routes[1]["observed_scene"], "A");
        assert_eq!(routes[1]["selected"]["scene"], "D");
        if fault == Fault::Sidechain {
            assert_eq!(routes[1]["unsupported"], "sidechain routing on row 1");
        } else if fault == Fault::InvalidControl {
            assert!(
                routes[1]["unsupported"]
                    .as_str()
                    .unwrap()
                    .contains("non-finite")
            );
        } else {
            assert_eq!(routes[1]["eligible"]["output_row"], 3);
        }
    }
}

#[test]
fn route_check_recovers_only_an_identical_clean_selection() {
    for mode in 0..4 {
        let mut dev = Device::new();
        let plan = prepare(&mut dev, true).check_routes_only().unwrap();
        let journal = serde_json::to_vec(&plan.preview()).unwrap();
        let start = dev.grid.encode_to_vec();
        dev.fault = Fault::InvalidControl;
        dev.factory = true;
        dev.grid = dev.recalled_grid();
        let unexpected = dev.grid.encode_to_vec();
        assert!(parse_binary(&unexpected).is_err());
        let recovery = plan.recovery(&journal, &start, 1, &unexpected).unwrap();
        let id = recovery.preview()["plan_id"].as_str().unwrap().to_owned();
        assert_eq!(recovery.preview()["format"], "rigzen.restore-selection.v1");
        dev.dirty = mode == 1;
        dev.scene = if mode == 2 { 4 } else { 3 };
        if mode == 3 {
            dev.grid.tempo = Some(137);
        }
        let mut io = Adapter::default();
        let cancel = io.cancel.clone();
        let result = run_sweep(&mut dev, recovery.authorize(&id).unwrap(), &mut io, cancel);
        assert!(dev.writes.is_empty());
        assert_eq!(io.captures, 0);
        if mode == 0 {
            assert!(result.unwrap().restored);
            assert_eq!(dev.grid.encode_to_vec(), start);
            assert!(!dev.factory && !dev.dirty && dev.scene == 1);
        } else {
            assert!(result.is_err());
            assert_eq!(dev.recalls, 0);
        }
    }
}

#[test]
fn routed_and_recalled_in_order_no_unmute_or_persistent_write() {
    for (rehearsal, fault) in [
        (true, Fault::None),
        (false, Fault::None),
        (false, Fault::StickyDirty),
        (true, Fault::Lag),
    ] {
        let (dev, io, result) = execute(fault, rehearsal);
        let report = result.unwrap();
        check_journal(&io, &report);
        assert!(report.restored);
        assert_eq!(report.start_grid_sha256, report.final_grid_sha256);
        assert_eq!(report.passes.len(), 2);
        assert_eq!(io.captures, if rehearsal { 0 } else { 2 });
        assert!(!dev.factory && !dev.dirty && !dev.opened);
        assert_eq!(dev.scene, 1);
        assert_eq!(dev.recalls, 2);
        assert_eq!(
            dev.writes,
            vec![
                (0, None, Some(15)),
                (0, Some(8), None),
                (0, Some(1), None),
                (0, None, Some(19)),
                (2, None, Some(15)),
                (0, Some(8), None),
                (0, Some(1), None),
                (2, None, Some(19)),
            ]
        );
        assert!(matches!(io.checkpoints.last(), Some(Checkpoint::End)));
    }
}

fn check_journal(io: &Adapter, report: &SweepReport) {
    use crate::audio;
    use crate::qc::sweep::audit;
    let plan = prepare(&mut Device::new(), report.rehearsal);
    let preview = serde_json::to_vec(&plan.preview()).unwrap();
    let control = serde_json::to_vec(report).unwrap();
    let mut comparison = if report.rehearsal {
        None
    } else {
        let signal = audio::Signal::prepare(&audio::demo_reference(), 12).unwrap();
        let stereo = signal
            .samples()
            .iter()
            .flat_map(|f| [*f, *f])
            .collect::<Vec<_>>();
        let wav = signal.stereo_wav(&stereo).unwrap();
        let takes = plan
            .labels()
            .into_iter()
            .map(|label| (label, signal.measure(&wav).unwrap()))
            .collect();
        Some(audio::compare(signal, audio::Origin::QcUsb, takes).unwrap())
    };
    let verify = |record: &[u8], swap: bool, audio: Option<&audio::Comparison>| {
        audit::verify(
            &preview,
            record,
            &io.grids[0],
            io.grids.last().unwrap(),
            |i| {
                let j = 1 + 3 * i;
                Ok(audit::Grids {
                    original: io.grids[j].clone(),
                    usb: io.grids[j + if swap { 2 } else { 1 }].clone(),
                    returned: io.grids[j + 2].clone(),
                })
            },
            audio,
        )
    };
    let checked = verify(&control, false, comparison.as_ref()).unwrap();
    assert_eq!(checked.passes[1].output_row, 3);
    assert!(verify(&control, true, comparison.as_ref()).is_err());
    let mut tamper = serde_json::to_value(report).unwrap();
    tamper["passes"][0]["route"]["output_db"] = json!(40.0);
    assert!(
        verify(
            &serde_json::to_vec(&tamper).unwrap(),
            false,
            comparison.as_ref()
        )
        .is_err()
    );
    if let Some(audio) = &mut comparison {
        audio.passes.swap(0, 1);
        assert!(verify(&control, false, Some(audio)).is_err());
    }
}

#[test]
fn errors_stop_and_return_only_owned_changes() {
    for fault in [Fault::BadCapture, Fault::RefuseCheckpoint, Fault::Cancel] {
        let (dev, io, result) = execute(fault, false);
        assert!(format!("{:#}", result.err().unwrap()).contains("Verified return"));
        assert_eq!(io.captures, usize::from(fault == Fault::BadCapture));
        assert!(matches!(io.checkpoints.last(), Some(Checkpoint::End)));
        assert_eq!(dev.writes.len(), 4);
        assert_eq!(dev.recalls, 0);
        assert!(!dev.factory && !dev.dirty && !dev.opened);
    }
    for fault in [
        Fault::ExtraEdit,
        Fault::Unplug,
        Fault::Unmute,
        Fault::WrongRecall,
        Fault::Directory,
    ] {
        let (dev, io, result) = execute(fault, false);
        assert!(format!("{:#}", result.err().unwrap()).contains("restoration unverified"));
        assert!(!io.checkpoints.iter().any(|c| matches!(c, Checkpoint::End)));
        if matches!(fault, Fault::ExtraEdit | Fault::Unplug) {
            assert_eq!(dev.writes.len(), 2);
            assert_eq!(dev.recalls, 0);
        }
        if fault == Fault::Unmute {
            assert_eq!(dev.writes.len(), 4);
            assert!(!dev.dirty);
        }
        if fault == Fault::WrongRecall {
            assert_eq!(dev.recalls, 1);
        }
        assert_eq!(
            io.captures,
            match fault {
                Fault::Directory => 2,
                Fault::WrongRecall => 1,
                _ => 0,
            }
        );
    }
    let (dev, io, result) = execute(Fault::H90, false);
    assert!(result.is_err());
    assert!(dev.writes.is_empty() && dev.recalls == 0 && io.captures == 0);
}

#[test]
fn changed_inventory_and_wrong_permit_stop_before_mutation() {
    let mut dev = Device::new();
    assert!(prepare(&mut dev, false).authorize("wrong").is_err());
    let plan = prepare(&mut dev, false);
    let id = plan.preview()["plan_id"].as_str().unwrap().to_string();
    assert!(prepare(&mut dev, true).authorize(&id).is_err());
    dev.dirty = true;
    let mut io = Adapter::default();
    let cancel = io.cancel.clone();
    assert!(run_sweep(&mut dev, plan.authorize(&id).unwrap(), &mut io, cancel).is_err());
    assert!(dev.writes.is_empty() && dev.recalls == 0 && io.captures == 0);
    assert!(io.checkpoints.is_empty());
}

#[test]
fn stale_or_cancelled_watchdog_is_never_valid() {
    let halt = Arc::new(AtomicBool::new(false));
    let mut w = Watchdog::new(halt.clone());
    assert!(!w.valid());
    w.renew();
    assert!(w.valid());
    w.epoch -= Duration::from_secs(1);
    assert!(!w.valid());
    w.renew();
    halt.store(true, Ordering::Release);
    assert!(!w.valid());
}

#[test]
fn reject_ambiguous_routes_controls_and_send_blocks() {
    let plan = |p: &Preset| Route::plan(&p.encode_to_vec(), 'A', Isolation::default());
    for id in [13000, 13002, 13004, 13006, 13008, 22000, 27000, 99000] {
        let mut grid = preset(false);
        grid.chains[0].models[3].hash = id;
        assert!(plan(&grid).is_err());
    }
    for case in 0..8 {
        let mut grid = preset(false);
        match case {
            0 => grid.chains[1].in_portid = 1,
            1 => grid.chains[2].models[0] = control(16005, &[0.5]),
            2 => grid.chains[0].out_portid = 1,
            3 => grid.chains[0]
                .split_control_points
                .push(Split { split: 2, mix: 5 }),
            4 => grid.chains[0].output_control[0] = control(23000, &[0.7, 0.5, 1., 0.]),
            5 => grid.chains[2].output_control[0] = control(23000, &[0.7, 0.5, 0., 1.]),
            6 => grid.chains[0].models[3].sidechain_sink_flag = Some(true),
            _ => grid.chains[0].output_control[0].params[0].expression = Some(1),
        }
        assert!(plan(&grid).is_err(), "case {case}");
    }
    let mut grid = preset(false);
    grid.chains[0].models[3].hash = 13008;
    let route = Route::plan(
        &grid.encode_to_vec(),
        'A',
        Isolation {
            h90_slot: Some(1),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(route.loop_active, Some(true));
    assert_eq!(
        route
            .usb
            .iter()
            .zip(&route.original)
            .filter(|(a, b)| a != b)
            .count(),
        2
    );
}

#[test]
fn physical_output_checks_are_fail_closed() {
    let mut dev = Device::new();
    let (mut inventory, _) = inspect_sweep(&mut dev).unwrap();
    let outputs = &mut inventory.outputs;
    let mut isolated = Isolation::default();
    assert!(outputs.guard(isolated).is_ok());
    outputs.headphones_plugged = Some(true);
    assert!(outputs.guard(isolated).is_err());
    isolated.headphones_off = true;
    assert!(outputs.guard(isolated).is_ok());
    outputs.ports[2].muted = Some(false);
    assert!(outputs.guard(isolated).is_err());
    isolated.xlr_disconnected = true;
    assert!(outputs.guard(isolated).is_ok());
    outputs.ports[0].plugged = Some(true);
    assert!(outputs.guard(isolated).is_err());
    outputs.ports[0].plugged = None;
    outputs.trs_linked = Some(false);
    assert!(outputs.guard(isolated).is_err());
    outputs.trs_linked = Some(true);
    for mute in [Some(false), None] {
        outputs.ports[5].muted = mute;
        assert!(outputs.guard(isolated).is_err());
    }
    outputs.ports[5].muted = Some(true);
    outputs.ports[7].id = Some(2);
    assert!(outputs.guard(isolated).is_err());
}

#[test]
fn gate_and_scene_doubler_require_the_exact_top_input_selection() {
    let scene = |p: &Preset| Route::plan(&p.encode_to_vec(), 'A', Isolation::default());
    let mut p = preset(true);
    p.side_chain_follow_exists = Some(true);
    p.chains[0].input_control[0].sidechain_source_flag = Some(true);
    for (r, hash, count, choice) in [(0, 16007, 3, 1), (2, 16011, 7, 4)] {
        let mut b = control(hash, &vec![0.; count]);
        b.sidechain_sink_flag = Some(true);
        b.sidechain_source_flag = Some(false);
        let menu = &mut b.params[choice];
        menu.dynamic_steps = (0..17).map(|i| format!("Source {i}")).collect();
        menu.dynamic_steps[0] = "Off".into();
        menu.dynamic_steps[1] = "Follow Input".into();
        menu.dynamic_steps[2] = "Input 1".into();
        menu.dynamic_steps[8] = "USB input 5".into();
        menu.param_values = (0..8)
            .map(|_| serde_json::from_value(json!({"float_value":0.0625})).unwrap())
            .collect();
        p.chains[r].models[5] = b;
    }
    p.bypass[2].columns[5].scene_mode = Some(true);
    p.bypass[2].columns[5].scenes[0].bypass = true;
    assert_eq!(scene(&p).unwrap().checked_blocks.len(), 2);
    assert!(Route::plan(&p.encode_to_vec(), 'B', Isolation::default()).is_err());
    for case in 0..11 {
        let mut changed = Preset::decode(p.encode_to_vec().as_slice()).unwrap();
        let gate = &mut changed.chains[0].models[5];
        match case {
            0 => gate.params[1].expression = Some(1),
            1 => gate.params[1].scene_mode = true,
            2 => gate.params[1].dynamic_steps[1] = "Other".into(),
            3 => gate.params[1].dynamic_steps.push("More".into()),
            4 => {
                gate.params[1].param_values[1] =
                    serde_json::from_value(json!({"float_value":0.125})).unwrap()
            }
            5 => changed.chains[0].input_control[0].sidechain_source_flag = None,
            6 => changed.chains[1].input_control[0].sidechain_source_flag = Some(true),
            7 => changed.chains[0].models[3].sidechain_source_flag = Some(true),
            8 => changed.chains[2].models[5].params[4].dynamic_steps.clear(),
            9 => changed.side_chain_follow_exists = None,
            _ => gate.sidechain_sink_flag = None,
        }
        assert!(scene(&changed).is_err(), "accepted case {case}");
    }
}

#[test]
fn only_bypassed_doubler_and_static_grid_looper_are_allowed() {
    let mut p = preset(true);
    let plan = |p: &Preset| Route::plan(&p.encode_to_vec(), 'D', Isolation::default());
    p.chains[2].models[0] = control(16011, &[0.; 7]);
    p.chains[2].models[0].sidechain_sink_flag = Some(true);
    assert!(plan(&p).is_err());
    for flag in &mut p.bypass[2].columns[0].scenes {
        flag.bypass = true;
    }
    p.chains[2].models[7] = control(27000, &[0.; 24]);
    assert_eq!(plan(&p).unwrap().checked_blocks.len(), 2);
    for i in [0, 1, 4, 17, 19, 20] {
        let mut values = [0.; 24];
        values[i] = 1.;
        p.chains[2].models[7] = control(27000, &values);
        assert!(plan(&p).is_err());
    }
    p.chains[2].models[7] = control(27000, &[0.; 24]);
    p.chains[2].models[7].params[17].expression = Some(1);
    assert!(plan(&p).is_err());
    p.chains[2].models[7].params[17].expression = None;
    p.chains[2].models[0].sidechain_source_flag = Some(true);
    assert!(plan(&p).is_err());
}

#[test]
fn recognize_only_the_two_firmware_stamps() {
    let mut p = preset(false);
    p.created_version = vec!["1.0.0".into()];
    p.modified_version = vec!["1.0.12-15-g012abcd".into()];
    p.oldest_compatible_version = vec!["1.0.1".into()];
    let bytes = p.encode_to_vec();
    p.modified_version = vec!["4.1.0".into()];
    assert!(!Route::matches(&bytes, &p.encode_to_vec()).unwrap());
    p.oldest_compatible_version = vec!["4.1.0".into()];
    assert!(Route::matches(&bytes, &p.encode_to_vec()).unwrap());
    p.created_version = vec!["4.1.0".into()];
    assert!(!Route::matches(&bytes, &p.encode_to_vec()).unwrap());
    p.created_version = vec!["1.0.0".into()];
    p.tempo = Some(135);
    assert!(!Route::matches(&bytes, &p.encode_to_vec()).unwrap());
}

#[test]
fn development_build_stamps_require_a_complete_version_and_exact_inverse() {
    let mut p = preset(false);
    p.modified_version = vec!["4.1.0".into()];
    p.oldest_compatible_version = p.modified_version.clone();
    let stamped = p.encode_to_vec();
    for old in [
        "2.1.3-dev",
        "2.1.3-dev-gabcdef0",
        "2.1.3-dev-2-gabc",
        "2.1.3-dev-2-gabcdef0-extra",
        "2.1.3-beta-2-gabcdef0",
        "4.1.1-dev-2-gabcdef0",
    ] {
        p.modified_version = vec![old.into()];
        p.oldest_compatible_version = p.modified_version.clone();
        assert!(!Route::matches(&p.encode_to_vec(), &stamped).unwrap());
    }
    p.modified_version = vec!["2.1.3-dev-2-gabcdef0".into()];
    p.oldest_compatible_version = p.modified_version.clone();
    assert!(Route::matches(&p.encode_to_vec(), &stamped).unwrap());
    p.chains[0].out_portid = 15;
    assert!(!Route::matches(&p.encode_to_vec(), &stamped).unwrap());
}

#[test]
fn recovery_can_only_remove_verified_temporary_routes() {
    for mode in 0..4 {
        let mut dev = Device::new();
        let plan = prepare(&mut dev, false);
        let journal = serde_json::to_vec(&plan.preview()).unwrap();
        let recovery = plan
            .recovery(
                &journal,
                &dev.grid.encode_to_vec(),
                1,
                &preset(true).encode_to_vec(),
            )
            .unwrap();
        let id = recovery.preview()["plan_id"].as_str().unwrap().to_owned();
        dev.factory = true;
        dev.scene = 3;
        dev.grid = preset(true);
        dev.dirty = mode != 3;
        dev.grid.chains[2].out_portid = 15;
        if mode == 1 {
            dev.grid.chains[0].in_portid = 8;
        }
        if mode == 2 {
            dev.grid.tempo = Some(123);
        }
        let mut io = Adapter::default();
        let cancel = io.cancel.clone();
        let result = run_sweep(&mut dev, recovery.authorize(&id).unwrap(), &mut io, cancel);
        assert_eq!(io.captures, 0);
        if mode < 2 {
            assert_eq!(result.unwrap().recovery_pass, Some(2));
            assert!(!dev.factory && !dev.dirty && dev.scene == 1);
            assert_eq!(dev.writes.len(), 1 + mode);
            assert_eq!(dev.writes.last(), Some(&(2, None, Some(19))));
        } else {
            assert!(result.is_err());
            assert!(dev.writes.is_empty() && dev.recalls == 0);
        }
    }
}
