//! H90 MIDI boundary. No public sender. A checked creation permit is the
//! only source of an import request, separate from the fixed read calls.
use anyhow::{Context, Result, bail, ensure};
use midir::{Ignore, MidiInput, MidiInputPort, MidiOutput, MidiOutputPort};
use rigzen_core::h90::sysex::{self, Collection, ReplyBuffer};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel},
    },
    time::{Duration, Instant},
};

const PORT: &str = "H90 Pedal";

// This operation uses an input only. In particular it never creates the
// paired H90 query ports or forwards anything to an output.
pub(super) fn monitor(name: Option<&str>, seconds: u8) -> Result<serde_json::Value> {
    use rigzen_core::monitor::Recorder;
    use std::sync::OnceLock;
    let mut input = MidiInput::new("Rigzen monitor")?;
    let ports = input.ports();
    let names = ports
        .iter()
        .map(|p| input.port_name(p))
        .collect::<Result<Vec<_>, _>>()?;
    let Some(name) = name else {
        return Ok(serde_json::json!({"inputs":names}));
    };
    let index = unique_input(&names, name)?;
    let source = &ports[index];
    let recorder = Recorder::new(seconds)?;
    let start = Arc::new(OnceLock::<Instant>::new());
    let window = Arc::clone(&start);
    input.ignore(Ignore::All);
    let connection = input
        .connect(
            source,
            "Rigzen PC and CC",
            move |_, bytes, recorder| {
                if let Some(since) = window.get() {
                    recorder.receive(since.elapsed().as_millis() as u64, bytes);
                }
            },
            recorder,
        )
        .map_err(|err| anyhow::anyhow!("cannot open MIDI input: {err}"))?;
    start.get_or_init(Instant::now);
    eprintln!("Listening for {seconds} seconds. Make one manual scene change now.");
    std::thread::sleep(Duration::from_secs(u64::from(seconds)));
    let (input, recorder) = connection.close();
    ensure!(
        input.port_name(source)? == name,
        "MIDI input changed during recording"
    );
    Ok(serde_json::to_value(recorder.finish()?)?)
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
    ) -> Result<()> {
        self.inbox.quiet(Duration::from_millis(100))?;
        self.sender.send(&request.into_bytes())?;
        // A Program Change has no acknowledgement. Do not accept queued
        // messages as fresh responses or resend on an uncertain transition.
        self.inbox.quiet(Duration::from_millis(1500))?;
        Ok(())
    }

    fn query(&mut self, bytes: &[u8]) -> Result<Vec<u8>> {
        self.inbox.quiet(Duration::ZERO)?;
        self.sender.send(bytes)?;
        self.inbox.receive(Duration::from_secs(5))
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
