//! Explicit, single-device QC sessions. No side effects at initialization.
use anyhow::{Context, Result, ensure};
use hidapi::{DeviceInfo, HidApi};
use rigzen_core::qc::wire::{self, LiveSnapshot, Transport};
use std::{sync::mpsc, time::Duration};

fn protocol(vid: u16, pid: u16, interface: i32) -> bool {
    vid == 0x152a && pid == 0x880a && interface == 5
}

#[cfg(windows)]
fn windows_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let Some((hardware, _)) = lower
        .strip_prefix(r"\\?\hid#")
        .and_then(|s| s.split_once('#'))
    else {
        return false;
    };
    hardware.split('&').any(|token| token == "mi_05")
}

fn candidates(api: &HidApi) -> impl Iterator<Item = &DeviceInfo> {
    let mut paths = std::collections::HashSet::new();
    api.device_list().filter(move |info| {
        let matches = protocol(info.vendor_id(), info.product_id(), info.interface_number());
        #[cfg(windows)]
        let matches = matches && info.path().to_str().is_ok_and(windows_path);
        matches && paths.insert(info.path())
    })
}

pub(super) fn count() -> Result<usize> {
    rigzen_core::device_profile::require_live()?;
    let api = HidApi::new()?;
    Ok(candidates(&api).count())
}

fn unique<T>(mut matches: impl Iterator<Item = T>) -> Result<T> {
    let first=matches.next().context("no full-size QC protocol interface found. Close Cortex Control and other clients, then check USB")?;
    ensure!(
        matches.next().is_none(),
        "multiple QC interfaces found. Connect one full-size Quad Cortex"
    );
    Ok(first)
}

pub(super) fn created(position: u8) -> Result<wire::CreatedGrid> {
    exclusive_session(move |queue| wire::read_created(queue, position))
}

pub(super) fn vacant(position: u8) -> Result<wire::VacantGrid> {
    exclusive_session(move |queue| wire::read_vacant(queue, position))
}

fn refresh_if_absent(
    mut present: impl FnMut(bool) -> Result<bool>,
    mut wait: impl FnMut(Duration),
) -> Result<()> {
    if !present(false)? {
        // On Windows a just-closed QC can remain absent for over a
        // second, even between two read-only observations. Bound the
        // discovery window and never retry opening or sending a request.
        for delay in [100, 250, 500, 900, 1500, 2000] {
            wait(Duration::from_millis(delay));
            if present(true)? {
                break;
            }
        }
    }
    Ok(())
}

pub(super) fn read() -> Result<LiveSnapshot> {
    exclusive_session(wire::read_snapshot)
}

pub(crate) fn model_repo() -> Result<rigzen_core::qc::Catalog> {
    exclusive_session(rigzen_core::qc::Catalog::capture)
}

pub(crate) fn verification_status() -> Result<serde_json::Value> {
    exclusive_session(wire::verification_status)
}

pub(crate) fn asset_inventory() -> Result<rigzen_core::qc::AssetLibrary> {
    exclusive_session(wire::read_asset_inventory)
}

#[cfg(windows)]
pub(crate) fn verify_models(
    permit: wire::VerificationPermit,
    journal: impl FnMut(serde_json::Value, Option<&[u8]>) -> Result<()> + Send,
) -> Result<serde_json::Value> {
    exclusive_session(move |queue| wire::verify_models(queue, permit, journal))
}

pub(crate) fn inspect_sweep() -> Result<(rigzen_core::qc::sweep::Inventory, Vec<u8>)> {
    exclusive_session(wire::inspect_sweep)
}

#[cfg(windows)]
pub(crate) fn sweep(
    permit: rigzen_core::qc::sweep::Permit,
    io: &mut impl wire::SweepIo,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Result<wire::SweepReport> {
    exclusive_session(move |queue| wire::run_sweep(queue, permit, io, cancel))
}

pub(super) fn leave(
    permit: &wire::LeavePermit<'_>,
    journal: impl FnMut(wire::LeaveStep<'_>) -> Result<()> + Send,
) -> Result<serde_json::Value> {
    exclusive_session(move |queue| wire::leave_created(queue, permit, journal))
}

pub(super) fn save(
    permit: &wire::SavePermit<'_>,
    journal: impl FnMut(wire::SaveStep<'_>) -> Result<()> + Send,
) -> Result<serde_json::Value> {
    exclusive_session(move |queue| wire::save_working(queue, permit, journal))
}

pub(super) fn build_working(
    permit: wire::WorkingPermit,
    journal: impl FnMut(wire::WorkingStep<'_>) -> Result<()> + Send,
) -> Result<serde_json::Value> {
    exclusive_session(move |queue| wire::build_working(queue, permit, journal))
}

pub(super) fn discard(
    permit: rigzen_core::capture::DiscardPermit,
    journal: impl FnMut(wire::DiscardStep<'_>) -> Result<()> + Send,
) -> Result<serde_json::Value> {
    exclusive_session(move |queue| wire::discard_trial(queue, permit, journal))
}

pub(super) fn select(
    permit: rigzen_core::capture::SelectionPermit,
    journal: impl FnMut(wire::SelectionStep<'_>) -> Result<()> + Send,
) -> Result<serde_json::Value> {
    exclusive_session(move |queue| wire::select_position(queue, permit, journal))
}

pub(super) fn edit(
    permit: rigzen_core::capture::EditPermit,
    journal: impl FnMut(wire::CopyStep, &LiveSnapshot) -> Result<()> + Send,
) -> Result<rigzen_core::capture::EditCheck> {
    exclusive_session(move |queue| wire::edit_control(queue, permit, journal))
}

pub(super) fn copy(
    permit: rigzen_core::capture::CopyPermit,
    journal: impl FnMut(wire::CopyStep, &LiveSnapshot) -> Result<()> + Send,
) -> Result<rigzen_core::capture::CopyCheck> {
    exclusive_session(move |queue| wire::copy_to_empty(queue, permit, journal))
}

pub(crate) fn exclusive_session<T: Send>(
    run: impl FnOnce(&mut Queue) -> Result<T> + Send,
) -> Result<T> {
    // Windows can report no interface immediately after closing a write
    // handle. Refresh enumeration only, before opening a handle or sending
    // any request. Never retry a connection, protocol operation or write.
    rigzen_core::device_profile::require_live()?;
    let mut api = HidApi::new()?;
    refresh_if_absent(
        |refresh| {
            if refresh {
                api.refresh_devices()?;
            }
            Ok(candidates(&api).next().is_some())
        },
        std::thread::sleep,
    )?;
    with_api(&api, run)
}

fn with_api<T: Send>(api: &HidApi, run: impl FnOnce(&mut Queue) -> Result<T> + Send) -> Result<T> {
    let selected = unique(candidates(api))?;
    let io = platform::open(api, selected)
        .context("could not open QC exclusively. Close all other clients")?;
    buffered(io, 8192, run)
}

type Packet = [u8; 129];
type Inbox = mpsc::SyncSender<Packet>;

/// A single device owner keeps collecting while the codec parses larger replies.
trait Driver {
    fn send(&mut self, report: &Packet, inbox: &Inbox) -> Result<()>;
    fn receive(&mut self, wait: Duration) -> Result<Option<Packet>>;
    fn close(self) -> Result<()>
    where
        Self: Sized,
    {
        Ok(())
    }
}

pub(crate) struct Queue {
    input: mpsc::Receiver<Packet>,
    output: mpsc::SyncSender<Packet>,
    ack: mpsc::Receiver<()>,
}

impl Transport for Queue {
    fn send(&mut self, report: &Packet) -> Result<()> {
        // Single producer, one in flight. Never enqueue twice after a timeout.
        self.output
            .try_send(*report)
            .map_err(|_| anyhow::anyhow!("QC I/O unavailable"))?;
        self.ack
            .recv_timeout(Duration::from_secs(3))
            .context("no QC write acknowledgement")
    }

    fn receive(&mut self, wait: Duration) -> Result<Option<Packet>> {
        match self.input.recv_timeout(wait) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(mpsc::RecvTimeoutError::Timeout) => Ok(None),
            Err(mpsc::RecvTimeoutError::Disconnected) => anyhow::bail!("QC input stopped"),
        }
    }
}

fn enqueue(inbox: &Inbox, bytes: Packet) -> Result<()> {
    match inbox.try_send(bytes) {
        Err(mpsc::TrySendError::Full(_)) => {
            anyhow::bail!("QC input queue overflow. Discarding snapshot")
        }
        // The session has finished. Its command channel also closes.
        Err(mpsc::TrySendError::Disconnected(_)) | Ok(()) => Ok(()),
    }
}

fn buffered<T: Send>(
    io: impl Driver,
    capacity: usize,
    run: impl FnOnce(&mut Queue) -> Result<T> + Send,
) -> Result<T> {
    let (inbox, input) = mpsc::sync_channel(capacity);
    let (output, commands) = mpsc::sync_channel(1);
    let (done, ack) = mpsc::sync_channel(1);
    std::thread::scope(|scope| {
        let codec = scope.spawn(move || run(&mut Queue { input, output, ack }));
        // The closure owns both result channels so every early exit wakes the
        // codec. Keep the native file and its runtime on their original thread.
        let pump = move |io: &mut dyn Driver| -> Result<()> {
            let (inbox, done) = (inbox, done);
            loop {
                match commands.try_recv() {
                    Ok(report) => {
                        io.send(&report, &inbox)?;
                        if done.send(()).is_err() {
                            return Ok(());
                        }
                    }
                    Err(mpsc::TryRecvError::Empty) => {}
                    Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
                }
                if let Some(bytes) = io.receive(Duration::from_millis(5))? {
                    enqueue(&inbox, bytes)?
                }
            }
        };
        let mut io = io;
        let result = pump(&mut io);
        let closed = io.close();
        let snapshot = codec
            .join()
            .map_err(|_| anyhow::anyhow!("QC reader thread failed"))?;
        result?;
        let snapshot = snapshot?;
        closed?;
        Ok(snapshot)
    })
}

#[cfg(any(target_os = "macos", test))]
fn normalize_mac(data: &[u8]) -> Result<Packet> {
    ensure!(
        (3..=129).contains(&data.len()) && data[0] == 1 && data.len() >= 3 + usize::from(data[1]),
        "invalid or truncated macOS QC report"
    );
    let mut report = [0; 129];
    report[..data.len()].copy_from_slice(data);
    Ok(report)
}

#[cfg(windows)]
mod platform {
    use super::*;
    use compio::{
        BufResult,
        fs::{File, OpenOptions},
        io::{AsyncReadAt, AsyncWriteAt},
        runtime::Runtime,
        time::timeout,
    };
    use std::{future::Future, pin::Pin};

    type Pending = Pin<Box<dyn Future<Output = BufResult<usize, [u8; 129]>>>>;
    struct Windows {
        // Drop pending operations and the file before their runtime.
        pending: Option<Pending>,
        file: File,
        rt: Runtime,
    }

    pub(super) fn open(_api: &HidApi, info: &DeviceInfo) -> Result<impl Driver> {
        // hidapi opens a shared handle on Windows. Use only its discovery
        // result here. Compio supplies an overlapped, non-sharing handle.
        exclusive(info.path().to_str()?.as_ref())
    }

    fn exclusive(path: &std::path::Path) -> Result<Windows> {
        let rt = Runtime::new()?;
        let file = rt.block_on(
            OpenOptions::new()
                .read(true)
                .write(true)
                .share_mode(0)
                .open(path),
        )?;
        Ok(Windows {
            rt,
            file,
            pending: None,
        })
    }

    fn check_write(outcome: std::io::Result<usize>) -> Result<()> {
        match outcome {
            // ERROR_GEN_FAILURE was observed on transfers that still arrived.
            // Indeterminate delivery must never trigger a resend. Each state
            // query separately requires a response with the matching ID.
            Err(e) if e.raw_os_error() == Some(31) => Ok(()),
            Err(e) => Err(e.into()),
            Ok(129) => Ok(()),
            Ok(_) => anyhow::bail!("short QC HID write"),
        }
    }

    async fn read_one(file: &File, pending: &mut Option<Pending>) -> Result<Packet> {
        // Dropping this outer future does not drop the underlying pending read.
        let BufResult(outcome, bytes) = pending
            .get_or_insert_with(|| {
                let file = file.clone();
                Box::pin(async move { file.read_at([0_u8; 129], 0).await })
            })
            .as_mut()
            .await;
        *pending = None;
        ensure!(outcome? == 129, "short QC HID read or disconnected device");
        Ok(bytes)
    }

    impl Driver for Windows {
        fn send(&mut self, report: &Packet, inbox: &Inbox) -> Result<()> {
            let mut writer = self.file.clone();
            self.rt.block_on(async {
                // Continue draining IOCP while a write awaits completion.
                let write = timeout(Duration::from_secs(2), writer.write_at(*report, 0));
                tokio::pin!(write);
                loop {
                    tokio::select! {
                        biased;
                        result=&mut write=>{
                            let BufResult(outcome,_)=result.context("QC HID write timed out")?;
                            return check_write(outcome)
                        }
                        read=read_one(&self.file,&mut self.pending)=>enqueue(inbox,read?)?,
                    }
                }
            })
        }
        fn receive(&mut self, wait: Duration) -> Result<Option<Packet>> {
            self.rt
                .block_on(timeout(wait, read_one(&self.file, &mut self.pending)))
                .ok()
                .transpose()
        }

        fn close(self) -> Result<()> {
            let Self { pending, file, rt } = self;
            // Dropping the read requests cancellation. Keep polling IOCP until
            // its handle is released, or the next preflight can miss the QC.
            rt.block_on(async move {
                drop(pending);
                timeout(Duration::from_secs(3), file.close())
                    .await
                    .context("timed out closing exclusive QC handle")??;
                Ok(())
            })
        }
    }

    #[test]
    fn exclusive_io_keeps_the_pending_read_across_heartbeat_intervals() -> Result<()> {
        use std::{
            cell::Cell,
            rc::Rc,
            task::Poll,
            time::{SystemTime, UNIX_EPOCH},
        };
        let path = std::env::temp_dir().join(format!(
            "rigzen-check-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
        ));
        std::io::Write::write_all(&mut std::fs::File::create_new(&path)?, &[8; 129])?;
        let mut io = exclusive(&path)?;
        assert_eq!(
            std::fs::File::open(&path).unwrap_err().raw_os_error(),
            Some(32)
        );
        let (sink, _receiver) = mpsc::sync_channel(64);
        io.send(&[8; 129], &sink)?;
        assert_eq!(io.receive(Duration::from_secs(2))?, Some([8; 129]));
        // A pending read must survive a heartbeat tick, delivering its own
        // bytes instead of losing that fragment and starting a different read.
        let ready = Rc::new(Cell::new(false));
        let trigger = ready.clone();
        io.pending = Some(Box::pin(std::future::poll_fn(move |_| {
            if ready.get() {
                Poll::Ready(BufResult(Ok(129), [9; 129]))
            } else {
                Poll::Pending
            }
        })));
        assert!(io.receive(Duration::from_millis(5))?.is_none());
        trigger.set(true);
        assert_eq!(io.receive(Duration::from_secs(2))?, Some([9; 129]));
        let held = io.file.clone();
        io.pending = Some(Box::pin(async move {
            let _held = held;
            std::future::pending().await
        }));
        assert!(io.receive(Duration::from_millis(5))?.is_none());
        io.close()?;
        std::fs::File::open(&path)?;
        std::fs::remove_file(&path)?;
        Ok(())
    }

    #[test]
    fn indeterminate_delivery_is_not_a_retry_and_other_errors_fail() {
        assert!(check_write(Err(std::io::Error::from_raw_os_error(31))).is_ok());
        assert!(check_write(Err(std::io::Error::from_raw_os_error(1167))).is_err());
        assert!(check_write(Ok(128)).is_err());
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    struct Mac(hidapi::HidDevice);

    pub(super) fn open(api: &HidApi, info: &DeviceInfo) -> Result<impl Driver> {
        ensure!(api.get_open_exclusive(), "shared HID access is unsupported");
        let device = api.open_path(info.path())?;
        ensure!(
            device.is_open_exclusive()?,
            "expected exclusive access to the QC"
        );
        Ok(Mac(device))
    }

    impl Driver for Mac {
        fn send(&mut self, report: &Packet, _inbox: &Inbox) -> Result<()> {
            match self.0.write(report) {
                // IOKit counterpart to Windows code 31, surfaced as text by
                // hidapi. Any other failure stops the session immediately.
                Err(hidapi::HidError::HidApiError { message })
                    if message.starts_with("IOHIDDeviceSetReport failed: (0xE0005000)") =>
                {
                    Ok(())
                }
                Err(e) => Err(e.into()),
                Ok(129) => Ok(()),
                Ok(_) => anyhow::bail!("short QC HID write"),
            }
        }
        fn receive(&mut self, wait: Duration) -> Result<Option<[u8; 129]>> {
            let ms = i32::try_from(wait.as_millis().max(1))?;
            let mut data = [0; 129];
            match self.0.read_timeout(&mut data, ms)? {
                0 => Ok(None),
                n => Ok(Some(normalize_mac(&data[..n])?)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_mac_report_requires_its_entire_declared_chunk() {
        let packet = normalize_mac(&[1, 2, 192, 11, 12]).unwrap();
        assert_eq!(packet[..6], [1, 2, 192, 11, 12, 0]);
        for invalid in [&[1, 2, 192, 11][..], &[2, 1, 192, 11], &[1, 2]] {
            assert!(normalize_mac(invalid).is_err())
        }
    }

    struct Burst {
        remaining: Option<u8>,
        drained: Option<mpsc::Sender<()>>,
    }
    impl Driver for Burst {
        fn send(&mut self, _: &Packet, _: &Inbox) -> Result<()> {
            ensure!(self.remaining.replace(80).is_none(), "duplicate command");
            Ok(())
        }
        fn receive(&mut self, wait: Duration) -> Result<Option<Packet>> {
            if let Some(count) = &mut self.remaining {
                if *count > 0 {
                    *count -= 1;
                    return Ok(Some([*count; 129]));
                }
                if let Some(signal) = self.drained.take() {
                    signal.send(())?
                }
            }
            std::thread::sleep(wait);
            Ok(None)
        }
    }

    #[test]
    fn drains_during_parsing_and_invalidates_even_a_late_overflow() -> Result<()> {
        for capacity in [80, 16] {
            let (signal, drained) = mpsc::channel();
            let result = buffered(
                Burst {
                    remaining: None,
                    drained: Some(signal),
                },
                capacity,
                move |queue| {
                    queue.send(&[2; 129])?;
                    // Stall the codec until the I/O owner has drained a full burst,
                    // or until an overflow closes both channels.
                    let finished = drained.recv_timeout(Duration::from_secs(1));
                    if capacity == 16 {
                        return Ok(());
                    }
                    finished?;
                    for i in (0..80).rev() {
                        assert_eq!(queue.receive(Duration::from_secs(1))?, Some([i; 129]));
                    }
                    Ok(())
                },
            );
            if capacity == 16 {
                assert!(result.unwrap_err().to_string().contains("overflow"))
            } else {
                result?;
            }
        }
        Ok(())
    }

    #[test]
    fn waits_for_exclusive_close_and_preserves_the_operation_error() {
        struct Closing<'a>(&'a std::cell::Cell<bool>);
        impl Driver for Closing<'_> {
            fn send(&mut self, _: &Packet, _: &Inbox) -> Result<()> {
                anyhow::bail!("send failed")
            }
            fn receive(&mut self, wait: Duration) -> Result<Option<Packet>> {
                std::thread::sleep(wait);
                Ok(None)
            }
            fn close(self) -> Result<()> {
                self.0.set(true);
                anyhow::bail!("close failed")
            }
        }

        for expected in ["close failed", "codec failed", "send failed"] {
            let closed = std::cell::Cell::new(false);
            let result = buffered(Closing(&closed), 1, |queue| match expected {
                "codec failed" => anyhow::bail!("codec failed"),
                "send failed" => queue.send(&[1; 129]),
                _ => Ok(()),
            });
            assert!(closed.get());
            assert_eq!(result.unwrap_err().to_string(), expected);
        }
    }

    #[test]
    fn discovery_only_waits_for_a_missing_interface_and_is_bounded() -> Result<()> {
        for (found, delays) in [(0, 0), (2, 2), (4, 4), (usize::MAX, 6)] {
            let mut checks = 0;
            let mut paused = 0;
            let mut elapsed = Duration::ZERO;
            refresh_if_absent(
                |refresh| {
                    assert_eq!(refresh, checks > 0);
                    checks += 1;
                    Ok(checks > found)
                },
                |delay| {
                    paused += 1;
                    elapsed += delay;
                },
            )?;
            assert_eq!(paused, delays);
            assert_eq!(checks, delays + 1);
            assert!(elapsed <= Duration::from_millis(5250));
        }
        assert!(refresh_if_absent(|_| anyhow::bail!("enumeration failed"), |_| panic!()).is_err());
        Ok(())
    }

    #[test]
    fn rejects_mini_unidentified_interfaces_and_ambiguous_matches() {
        assert!(protocol(0x152a, 0x880a, 5));
        assert!(!protocol(0x152a, 0x892f, 5));
        assert!(!protocol(0x1234, 0x880a, 5));
        assert!(!protocol(0x152a, 0x880a, -1));
        assert!(unique(std::iter::empty::<u8>()).is_err());
        assert!(unique([1, 2].into_iter()).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn mi_token_must_match_the_windows_hardware_id() {
        assert!(windows_path(r"\\?\HID#VID_152a&PID_880a&MI_05#example"));
        assert!(!windows_path(r"\\?\hid#vid_152a&pid_880a&mi_050#example"));
        assert!(!windows_path(r"\\?\hid#vid_152a&pid_880a#mi_05"));
    }
}
