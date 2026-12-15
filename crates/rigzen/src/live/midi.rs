//! H90 live MIDI boundary. Only the read protocol creates outgoing bytes.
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

pub(super) fn read(playlist: bool) -> Result<(Collection, Vec<u8>)> {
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
    let mut sender = output
        .connect(destination, "Rigzen query")
        .map_err(|e| anyhow::anyhow!("cannot open H90 output: {e}"))?;
    inbox.quiet(Duration::from_millis(250))?;
    let mut capture = Vec::new();
    let mut calls = 0;
    let exchange = |query: &[u8]| -> Result<Vec<u8>> {
        inbox.quiet(Duration::ZERO)?;
        sender.send(query)?;
        let response = inbox.receive(Duration::from_secs(5))?;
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
    Ok((collection, capture))
}

#[cfg(test)]
mod tests {
    use super::*;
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
