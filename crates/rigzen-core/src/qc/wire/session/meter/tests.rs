use super::*;
use crate::qc::{
    meter::{measure, measure_with},
    wire::{
        CONNECTION, KEEP_ALIVE, VERSION,
        session::{MODEL_REPO, READ},
    },
};
use std::collections::VecDeque;

#[derive(Default, PartialEq)]
enum Fault {
    #[default]
    None,
    Drift,
    BriefSwitch,
    BadFrame,
    SubscribeFailure,
}

#[derive(Default)]
struct Device {
    input: VecDeque<[u8; 129]>,
    subscribed: bool,
    stopped: bool,
    closed: bool,
    sends: usize,
    reads: usize,
    fault: Fault,
}

impl Device {
    fn enqueue(&mut self, cmd: u16, mut payload: Vec<u8>) {
        payload.extend(cmd.to_le_bytes());
        payload.extend([0u8; 6]);
        // Split deliberately in the middle of a float or protobuf length.
        for (i, part) in payload.chunks(13).enumerate() {
            let mut packet = [0; 129];
            packet[0] = 1;
            packet[1] = part.len() as u8;
            if i == 0 {
                packet[2] |= 0x40
            }
            if (i + 1) * 13 >= payload.len() {
                packet[2] |= 0x80
            }
            packet[3..3 + part.len()].copy_from_slice(part);
            self.input.push_back(packet);
        }
    }
}

fn frame(input: f32) -> Vec<u8> {
    let mut data = vec![8, 1];
    for (tag, level) in [
        (3, input),
        (7, 0.5),
        (8, 1.0),
        (9, 0.125),
        (13, 0.25),
        (18, 0.125),
        (36, 0.5),
        (37, 0.875),
        (38, 0.625),
        (39, 0.0),
    ] {
        prost::encoding::encode_varint(tag * 8 + 5, &mut data);
        data.extend(level.to_le_bytes());
    }
    data
}

impl Transport for Device {
    fn receive(&mut self, timeout: Duration) -> Result<Option<[u8; 129]>> {
        self.reads += 1;
        if self.subscribed && self.input.is_empty() {
            std::thread::sleep(timeout);
        }
        Ok(self.input.pop_front())
    }

    fn send(&mut self, report: &[u8; 129]) -> Result<()> {
        self.sends += 1;
        let end = 3 + usize::from(report[1]) - 8;
        let command = u16::from_le_bytes([report[end], report[end + 1]]);
        let bytes = &report[3..end];
        if command == KEEP_ALIVE {
            return Ok(());
        }
        if command == CONNECTION {
            self.closed = bytes == [16, 0];
            return Ok(());
        }
        let header = Request::decode(bytes)?;
        let mut reply = Request {
            action: UPDATE,
            id: header.id,
        }
        .encode_to_vec();
        if command == IO_METER {
            assert!(header.id > 0);
            assert_eq!(bytes, header.encode_to_vec());
            match header.action {
                SUBSCRIBE => {
                    assert!(!self.subscribed && !self.stopped);
                    ensure!(
                        self.fault != Fault::SubscribeFailure,
                        "synthetic send failed"
                    );
                    self.subscribed = true;
                    // A pre-window reading must not affect the reported peak.
                    self.enqueue(IO_METER, frame(1.0));
                }
                UNSUBSCRIBE => {
                    assert!(self.subscribed);
                    self.subscribed = false;
                    self.stopped = true;
                }
                _ => panic!("unexpected meter action"),
            }
            return Ok(());
        }
        // The announce exchange is the only other allowed non-READ action.
        if command == VERSION && header.action == UPDATE {
            reply.extend([112, 1]);
        } else {
            assert_eq!(header.action, READ);
            match command {
                VERSION => reply.extend(b"\x22\x054.1.0\x4a\x04demo\x60\x00"),
                MODEL_REPO => reply.extend([26, 1, 0]),
                POSITION => reply.extend(b"\x1a\x04test\x20\x02"),
                SCENE => reply.extend([24, 1]),
                DIRTY => reply.extend([24, 1]),
                PRESET => {
                    // A stable, untitled working grid. No directory dependency.
                    let tempo = if self.stopped && self.fault == Fault::Drift {
                        110
                    } else {
                        120
                    };
                    reply.extend([26, 2, 80, tempo]);
                }
                _ => panic!("unapproved command {command}"),
            }
        }
        self.enqueue(command, reply);
        if self.subscribed && command == DIRTY {
            self.enqueue(IO_METER, vec![8, 1, 16, 42]); // tagged receipt
            self.enqueue(26, vec![8, 1]); // unrelated CPU telemetry
            for _ in 0..4 {
                self.enqueue(IO_METER, frame(0.75));
            }
            match self.fault {
                Fault::BriefSwitch => self.enqueue(SCENE, vec![8, 1, 24, 2]),
                Fault::BadFrame => self.enqueue(IO_METER, vec![8, 1, 29, 1]),
                _ => {}
            }
        }
        Ok(())
    }
}

#[test]
fn bounded_window_collects_fresh_levels_and_releases_the_stream() -> Result<()> {
    let mut device = Device::default();
    let mut updates = vec![];
    let result = measure_with(&mut device, 1, |frame| updates.push(frame.copied()))?;
    assert!(device.closed && device.stopped);
    assert_eq!(updates.len(), 5);
    assert_eq!(updates[0], None);
    assert_eq!(
        updates[1],
        Some([-10., -5., -15., -20., -30., -35.].map(Some))
    );
    assert_eq!(result.position, 2);
    assert_eq!(result.scene, 'B');
    assert!(result.preset.is_empty() && result.dirty);
    assert_eq!(result.status, "ok");
    assert_eq!(result.frames, 4);
    assert_eq!(result.taps.grid12.peak_db, Some(-5.0));
    assert_eq!(result.taps.headphones.median_db, Some(-35.0));
    Ok(())
}

#[test]
fn drift_even_with_the_same_dirty_flag_invalidates_a_take() {
    let mut device = Device {
        fault: Fault::Drift,
        ..Device::default()
    };
    assert!(
        measure(&mut device, 1)
            .unwrap_err()
            .to_string()
            .contains("changed during")
    );
    assert!(device.stopped && device.closed);
}

#[test]
fn transient_scene_change_or_corrupt_message_closes_without_returning_levels() {
    for fault in [Fault::BriefSwitch, Fault::BadFrame] {
        let mut device = Device {
            fault,
            ..Device::default()
        };
        assert!(measure(&mut device, 1).is_err());
        assert!(device.stopped && device.closed);
    }
}

#[test]
fn invalid_window_or_busy_device_never_sends_and_uncertain_send_is_not_retried() {
    let mut device = Device::default();
    for n in [0, 31, u32::MAX] {
        assert!(measure(&mut device, n).is_err());
    }
    assert_eq!(device.reads, 0);
    device.enqueue(IO_METER, frame(0.25));
    assert!(measure(&mut device, 1).is_err());
    assert_eq!(device.sends, 0);
    let mut failed = Device {
        fault: Fault::SubscribeFailure,
        ..Device::default()
    };
    assert!(measure(&mut failed, 1).is_err());
    assert!(!failed.stopped && !failed.closed);
}
