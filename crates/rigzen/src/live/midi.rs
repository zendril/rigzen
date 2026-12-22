//! H90 MIDI boundary. No public sender. A checked creation permit is the
//! only source of an import request, separate from the fixed read calls.
use anyhow::{Context, Result, bail, ensure};
use midir::{Ignore, MidiInput, MidiInputPort, MidiOutput, MidiOutputPort};
use rigzen_core::h90::sysex::{self, Collection, ReplyBuffer};
use std::{
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel},
    },
    time::{Duration, Instant},
};

const PORT: &str = "H90 Pedal";

#[derive(Default)]
struct MonitorWindow {
    // A preflight PC or CC claims the cell with None. The input callback
    // and the request must agree on which arrived first.
    start: OnceLock<Option<Instant>>,
}

impl MonitorWindow {
    fn arm(&self) -> Result<()> {
        ensure!(
            self.start.set(Some(Instant::now())).is_ok(),
            "unexpected MIDI activity before the scene trial or monitor already started"
        );
        Ok(())
    }

    fn receive(&self, recorder: &mut rigzen_core::monitor::Recorder, bytes: &[u8], guard: bool) {
        if guard && matches!(bytes, [0xb0..=0xcf, ..] | []) {
            self.start.get_or_init(|| None);
        }
        if let Some(Some(since)) = self.start.get() {
            recorder.receive(since.elapsed().as_millis() as u64, bytes);
        }
    }

    fn remaining(&self, seconds: u8) -> Result<Duration> {
        let start = self
            .start
            .get()
            .copied()
            .flatten()
            .context("MIDI monitor did not start")?;
        let window = Duration::from_secs(u64::from(seconds));
        let elapsed = start.elapsed();
        ensure!(
            elapsed < window,
            "MIDI observation overran the requested window. Do not repeat a possible delivery"
        );
        Ok(window - elapsed)
    }
}

// This operation uses an input only. In particular it never creates the
// paired H90 query ports or forwards anything to an output.
pub(super) fn monitor(name: Option<&str>, seconds: u8) -> Result<serde_json::Value> {
    if let Some(name) = name {
        return Ok(monitor_input(name, seconds, false, |arm| {
            arm()?;
            eprintln!("Listening for {seconds} seconds. Make one manual scene change now.");
            Ok(())
        })?
        .1);
    }
    rigzen_core::device_profile::require_live()?;
    let input = MidiInput::new("Rigzen monitor")?;
    let names = input
        .ports()
        .iter()
        .map(|p| input.port_name(p))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(serde_json::json!({"inputs":names}))
}

/// Open only the selected input. Check its identity before and after the
/// observation. The requested operation must fit entirely within the window.
#[cfg(windows)]
pub(crate) fn monitor_during<T>(
    name: &str,
    seconds: u8,
    observe: impl FnOnce(&(dyn Fn() -> Result<()> + Sync)) -> Result<T>,
) -> Result<(T, serde_json::Value)> {
    monitor_input(name, seconds, true, observe)
}

fn monitor_input<T>(
    name: &str,
    seconds: u8,
    guard: bool,
    observe: impl FnOnce(&(dyn Fn() -> Result<()> + Sync)) -> Result<T>,
) -> Result<(T, serde_json::Value)> {
    use rigzen_core::monitor::Recorder;
    rigzen_core::device_profile::require_live()?;
    let mut input = MidiInput::new("Rigzen monitor")?;
    let ports = input.ports();
    let names = ports
        .iter()
        .map(|p| input.port_name(p))
        .collect::<Result<Vec<_>, _>>()?;
    let index = unique_input(&names, name)?;
    let source = &ports[index];
    let recorder = Recorder::new(seconds)?;
    let start = Arc::new(MonitorWindow::default());
    let window = Arc::clone(&start);
    input.ignore(Ignore::All);
    let connection = input
        .connect(
            source,
            "Rigzen PC and CC",
            move |_, bytes, recorder| window.receive(recorder, bytes, guard),
            recorder,
        )
        .map_err(|err| anyhow::anyhow!("cannot open MIDI input: {err}"))?;
    let observed = observe(&|| start.arm())?;
    std::thread::sleep(start.remaining(seconds)?);
    let (input, recorder) = connection.close();
    let current = input
        .ports()
        .iter()
        .map(|p| input.port_name(p))
        .collect::<Result<Vec<_>, _>>()?;
    ensure!(
        unique_input(&current, name)? == index && input.port_name(source)? == name,
        "MIDI input changed during recording"
    );
    Ok((observed, serde_json::to_value(recorder.finish()?)?))
}

fn unique_input(names: &[String], name: &str) -> Result<usize> {
    let mut matches = names.iter().enumerate().filter(|(_, s)| s.as_str() == name);
    let (index, _) = matches.next().context("no exact MIDI input name match")?;
    ensure!(
        matches.next().is_none(),
        "multiple MIDI inputs have that name"
    );
    Ok(index)
}

struct Ports {
    input: MidiInput,
    output: MidiOutput,
    sources: Vec<MidiInputPort>,
    destinations: Vec<MidiOutputPort>,
}

impl Ports {
    fn discover() -> Result<Self> {
        rigzen_core::device_profile::require_live()?;
        let input = MidiInput::new("Rigzen receive")?;
        let output = MidiOutput::new("Rigzen query")?;
        let mut sources = Vec::new();
        let mut destinations = Vec::new();
        for port in input.ports() {
            if input.port_name(&port)? == PORT {
                sources.push(port)
            }
        }
        for port in output.ports() {
            if output.port_name(&port)? == PORT {
                destinations.push(port)
            }
        }
        Ok(Self {
            input,
            output,
            sources,
            destinations,
        })
    }
}

pub(super) fn counts() -> Result<(usize, usize)> {
    let ports = Ports::discover()?;
    Ok((ports.sources.len(), ports.destinations.len()))
}

// WinMM can split one SysEx message into 1 KiB callbacks. CoreMIDI can
// deliver it whole. Bound both the message count and total queued payload
// across either backend before allocating any callback-owned copies.
const CHUNK_BYTES: usize = 1024;
const QUEUE_SLOTS: usize = rigzen_core::MAX_INPUT_BYTES / CHUNK_BYTES;

fn enqueue(send: &SyncSender<Vec<u8>>, failed: &AtomicBool, chunk: &[u8]) {
    if failed.load(Ordering::Acquire) {
        return;
    }
    if chunk.is_empty() || chunk.len() > rigzen_core::MAX_INPUT_BYTES {
        failed.store(true, Ordering::Release);
        return;
    }
    for piece in chunk.chunks(CHUNK_BYTES) {
        if send.try_send(piece.to_vec()).is_err() {
            failed.store(true, Ordering::Release);
            return;
        }
    }
}

struct Inbox {
    queue: Receiver<Vec<u8>>,
    failed: Arc<AtomicBool>,
}

impl Inbox {
    fn quiet(&self, wait: Duration) -> Result<()> {
        match self.queue.recv_timeout(wait) {
            Err(RecvTimeoutError::Timeout) if !self.failed.load(Ordering::Acquire) => Ok(()),
            _ => bail!("unexpected MIDI traffic, overflow or disconnect. Close other H90 clients"),
        }
    }

    /// Keep the full guard interval even when notifications arrive quickly.
    /// This queue is never used as input to a subsequent query.
    #[cfg(any(windows, test))]
    fn post_selection(&self, wait: Duration) -> Result<Vec<u8>> {
        self.notifications(wait, [0x17, 0x19], true)
    }

    #[cfg(any(windows, test))]
    fn notifications(&self, wait: Duration, kinds: [u8; 2], silence_ok: bool) -> Result<Vec<u8>> {
        let start = Instant::now();
        let mut events = Vec::new();
        let mut partial = None;
        let mut count = 0;
        loop {
            let left = wait.saturating_sub(start.elapsed());
            let chunk = match self.queue.recv_timeout(left) {
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => {
                    bail!("H90 disconnected during notifications")
                }
                Ok(data) => data,
            };
            ensure!(
                !self.failed.load(Ordering::Acquire),
                "H90 notification input overflow"
            );
            ensure!(!chunk.is_empty(), "empty H90 MIDI event");
            for piece in chunk.split_inclusive(|b| *b == 0xf7) {
                ensure!(count < 2, "unexpected extra H90 traffic");
                let packet = partial.get_or_insert_with(ReplyBuffer::default);
                if let Some(frame) = packet.push(piece)? {
                    let expected = kinds[count];
                    ensure!(
                        frame[6] == 0 && frame[7] == expected,
                        "unexpected H90 notification type"
                    );
                    events.extend_from_slice(&frame);
                    partial = None;
                    count += 1;
                }
            }
        }
        ensure!(
            !self.failed.load(Ordering::Acquire)
                && partial.is_none()
                && (count == 2 || (silence_ok && count == 0)),
            "incomplete or lost H90 notifications"
        );
        Ok(events)
    }

    fn receive(&self, limit: Duration) -> Result<Vec<u8>> {
        let start = Instant::now();
        let mut packet = ReplyBuffer::default();
        loop {
            let left = limit
                .checked_sub(start.elapsed())
                .context("H90 reply timed out")?;
            let chunk = self
                .queue
                .recv_timeout(left)
                .context("H90 input interrupted or timed out")?;
            ensure!(!self.failed.load(Ordering::Acquire), "MIDI input overflow");
            if let Some(bytes) = packet.push(&chunk)? {
                self.quiet(Duration::from_millis(30))?;
                return Ok(bytes);
            }
        }
    }
}

pub(super) struct MidiSession {
    inbox: Inbox,
    _receiver: midir::MidiInputConnection<()>,
    sender: midir::MidiOutputConnection,
}

pub(super) struct Observation {
    pub collection: Collection,
    pub snapshot: Vec<u8>,
    pub target: Option<rigzen_core::h90::install::TargetRead>,
}

impl MidiSession {
    pub(super) fn open() -> Result<Self> {
        let Ports {
            mut input,
            output,
            sources,
            destinations,
        } = Ports::discover()?;
        let ([source], [destination]) = (sources.as_slice(), destinations.as_slice()) else {
            bail!(
                "expected one exact H90 Pedal input and output, found {} and {}",
                sources.len(),
                destinations.len()
            )
        };
        let (send, queue) = sync_channel(QUEUE_SLOTS);
        let failed = Arc::new(AtomicBool::new(false));
        let inbox = Inbox {
            queue,
            failed: Arc::clone(&failed),
        };
        input.ignore(Ignore::Time | Ignore::ActiveSense);
        let _receiver = input
            .connect(
                source,
                "Rigzen receive",
                move |_, chunk, _| enqueue(&send, &failed, chunk),
                (),
            )
            .map_err(|e| anyhow::anyhow!("cannot open H90 input: {e}"))?;
        let sender = output
            .connect(destination, "Rigzen query")
            .map_err(|e| anyhow::anyhow!("cannot open H90 output: {e}"))?;
        inbox.quiet(Duration::from_millis(250))?;

        Ok(Self {
            inbox,
            _receiver,
            sender,
        })
    }

    #[cfg(windows)]
    pub(super) fn submit(
        &mut self,
        request: rigzen_core::h90::install::Submission<'_>,
    ) -> Result<Vec<u8>> {
        self.inbox.quiet(Duration::from_millis(100))?;
        self.sender.send(request.into_bytes())?;
        self.inbox.receive(Duration::from_secs(10))
    }

    #[cfg(windows)]
    pub(super) fn select_role(
        &mut self,
        request: rigzen_core::h90::install::ProgramChange,
    ) -> Result<Vec<u8>> {
        self.inbox.quiet(Duration::from_millis(100))?;
        self.sender.send(&request.into_bytes())?;
        // The pedal can publish two events here. Never treat these as
        // acknowledgments or substitute them for the independent queries.
        self.inbox.post_selection(Duration::from_millis(1500))
    }

    #[cfg(windows)]
    pub(super) fn edit_parameter(
        &mut self,
        request: rigzen_core::h90::install::ParameterWrite,
    ) -> Result<Vec<u8>> {
        self.inbox.quiet(Duration::from_millis(100))?;
        self.sender.send(&request.into_bytes())?;
        self.inbox
            .notifications(Duration::from_millis(1000), [0x19, 0x34], false)
    }

    #[cfg(windows)]
    pub(super) fn save_active(
        &mut self,
        request: rigzen_core::h90::install::ActiveSaveWrite,
    ) -> Result<Vec<u8>> {
        self.inbox.quiet(Duration::from_millis(100))?;
        self.sender.send(&request.into_bytes())?;
        self.inbox
            .notifications(Duration::from_millis(2000), [0x3e, 0x17], false)
    }

    fn query(&mut self, bytes: &[u8]) -> Result<Vec<u8>> {
        self.inbox.quiet(Duration::ZERO)?;
        self.sender.send(bytes)?;
        self.inbox.receive(Duration::from_secs(5))
    }

    /// Only the core library reader can construct this sequence of queries.
    pub(crate) fn read_library(
        &mut self,
        examples: usize,
        both_sides: bool,
    ) -> Result<(
        rigzen_core::h90::install::TargetRead,
        rigzen_core::h90::factory::Library,
    )> {
        use rigzen_core::h90::{factory, install::read_target};
        let first = read_target(|q| self.query(q))?;
        let before = self.read(false, false)?;
        let library =
            factory::read_library_selection(&first.profile()?, examples, both_sides, |q| {
                self.query(q)
            })?;
        let after = self.read(false, false)?;
        let last = read_target(|q| self.query(q))?;
        ensure!(
            first.effects == last.effects
                && first.identity == last.identity
                && before.snapshot == after.snapshot,
            "H90 identity, catalog, playlist or working state changed during library read"
        );
        Ok((first, library))
    }

    pub(super) fn read(&mut self, playlist: bool, target: bool) -> Result<Observation> {
        use rigzen_core::h90::install::read_target;
        ensure!(!target || playlist, "target read requires a playlist");
        let first = if target {
            Some(read_target(|q| self.query(q))?)
        } else {
            None
        };
        let mut capture = Vec::new();
        let mut calls = 0;
        let exchange = |query: &[u8]| -> Result<Vec<u8>> {
            let response = self.query(query)?;
            if calls < 2 {
                ensure!(
                    capture.len() + response.len() <= rigzen_core::MAX_INPUT_BYTES,
                    "H90 snapshot too large"
                );
                capture.extend_from_slice(&response);
            }
            calls += 1;
            Ok(response)
        };
        let collection = if playlist {
            sysex::read_playlist(exchange)?
        } else {
            Collection {
                report: sysex::read_snapshot(exchange)?,
                programs: Default::default(),
            }
        };

        if let Some(before) = &first {
            let after = read_target(|q| self.query(q))?;
            ensure!(
                before.identity == after.identity && before.effects == after.effects,
                "H90 identity or effect catalog changed during read"
            );
        }
        Ok(Observation {
            collection,
            snapshot: capture,
            target: first,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trial_window_rejects_activity_before_arm_and_cannot_be_reused() -> Result<()> {
        use rigzen_core::monitor::Recorder;
        for event in [&[0xc0, 98][..], &[0xb7, 32, 0], &[0xc0], &[]] {
            let window = MonitorWindow::default();
            let mut log = Recorder::new(30)?;
            window.receive(&mut log, event, true);
            assert!(window.arm().is_err());
            assert!(window.remaining(30).is_err());
        }
        let window = MonitorWindow::default();
        let mut log = Recorder::new(20)?;
        assert!(window.remaining(20).is_err());
        window.receive(&mut log, &[0xf8], true);
        window.receive(&mut log, &[0x90, 64, 12], true);
        window.arm()?;
        assert!(window.arm().is_err());
        window.receive(&mut log, &[0xc0, 98], true);
        assert_eq!(log.finish()?.len(), 1);
        assert!(window.remaining(20).is_ok());
        assert!(window.remaining(0).is_err());
        Ok(())
    }

    #[test]
    fn ordinary_monitor_still_ignores_unstarted_input() -> Result<()> {
        let window = MonitorWindow::default();
        let mut log = rigzen_core::monitor::Recorder::new(1)?;
        window.receive(&mut log, &[0xc0, 9], false);
        window.arm()?;
        assert!(log.finish()?.is_empty());
        Ok(())
    }

    #[test]
    fn monitor_requires_one_exact_port_name() {
        let names = vec!["Tap".into(), "Tap 1".into(), "Tap".into()];
        assert!(unique_input(&names, "Tap").is_err());
        assert!(unique_input(&names, "tap 1").is_err());
        assert_eq!(unique_input(&names, "Tap 1").unwrap(), 1);
    }

    #[test]
    fn whole_and_fragmented_sysex_share_a_bounded_queue() {
        let mut frame = vec![0xf0, 0x1c, 0x77, 0];
        frame.resize(CHUNK_BYTES * 3 + 42, 1);
        frame.push(0xf7);
        for callback_size in [frame.len(), 1024, 513] {
            let (tx, queue) = sync_channel(10);
            let inbox = Inbox {
                queue,
                failed: Default::default(),
            };
            for chunk in frame.chunks(callback_size) {
                enqueue(&tx, &inbox.failed, chunk);
            }
            assert_eq!(inbox.receive(Duration::from_secs(1)).unwrap(), frame);
        }
    }

    #[test]
    fn overflow_is_terminal_even_after_the_queue_drains() {
        let (tx, queue) = sync_channel(1);
        let failed = AtomicBool::new(false);
        enqueue(&tx, &failed, &[1; CHUNK_BYTES + 1]);
        assert!(failed.load(Ordering::Acquire));
        assert_eq!(queue.try_recv().unwrap().len(), CHUNK_BYTES);
        enqueue(&tx, &failed, &[0xf7]);
        assert!(queue.try_recv().is_err());
    }

    #[test]
    fn selection_window_accepts_only_silence_or_a_complete_ordered_pair() {
        let frame = |kind| vec![0xf0, 0x1c, 0x77, 0, 1, 0, 0, kind, 1, 2, 0xf7];
        let first = frame(0x17);
        let second = frame(0x19);
        let paired = [first.as_slice(), second.as_slice()].concat();
        let window = |chunks: Vec<Vec<u8>>, lost: bool| {
            let (tx, queue) = sync_channel(64);
            let inbox = Inbox {
                queue,
                failed: Default::default(),
            };
            for chunk in chunks {
                tx.send(chunk).unwrap();
            }
            inbox.failed.store(lost, Ordering::Release);
            let messages = inbox.post_selection(Duration::ZERO);
            drop(tx);
            messages
        };
        assert!(window(vec![], false).unwrap().is_empty());
        for size in [1, 5, first.len(), paired.len()] {
            assert_eq!(
                window(paired.chunks(size).map(Vec::from).collect(), false).unwrap(),
                paired
            );
        }
        for bad in [
            vec![first.clone()],
            vec![second.clone(), first.clone()],
            vec![first.clone(), first.clone()],
            vec![frame(0x15), second.clone()],
            vec![vec![0xc0, 1]],
            vec![paired.clone(), vec![0xf0]],
            vec![paired.clone(), second.clone()],
            vec![paired[..paired.len() - 1].to_vec()],
            vec![vec![]],
        ] {
            assert!(window(bad, false).is_err());
        }
        assert!(window(vec![paired], true).is_err());
        assert!(window(vec![], true).is_err());
        let (tx, queue) = sync_channel(1);
        let inbox = Inbox {
            queue,
            failed: Default::default(),
        };
        drop(tx);
        assert!(inbox.post_selection(Duration::ZERO).is_err());
    }

    #[test]
    fn mix_needs_a_complete_separate_ordered_pair() {
        let (tx, queue) = sync_channel(10);
        let inbox = Inbox {
            queue,
            failed: Default::default(),
        };
        let read = || inbox.notifications(Duration::ZERO, [0x19, 0x34], false);
        assert!(read().is_err());
        let frames = [0x19, 0x34]
            .into_iter()
            .flat_map(|k| [0xf0, 0x1c, 0x77, 0, 1, 0, 0, k, 1, 2, 0xf7])
            .collect::<Vec<u8>>();
        for chunk in frames.chunks(5) {
            tx.send(chunk.to_vec()).unwrap();
        }
        assert_eq!(read().unwrap(), frames);
        tx.send(frames[..11].to_vec()).unwrap();
        assert!(read().is_err());
    }

    #[test]
    fn interrupted_and_unsolicited_messages_are_not_replies() {
        let (tx, queue) = sync_channel(4);
        let inbox = Inbox {
            queue,
            failed: Default::default(),
        };
        tx.send(vec![0xf0, 0x1c, 0x77, 0]).unwrap();
        assert!(inbox.quiet(Duration::ZERO).is_err());
        tx.send(vec![0xf0, 0x1c, 0x77, 0]).unwrap();
        assert!(inbox.receive(Duration::from_millis(5)).is_err());
        drop(tx);
        assert!(inbox.quiet(Duration::ZERO).is_err());
    }
}
