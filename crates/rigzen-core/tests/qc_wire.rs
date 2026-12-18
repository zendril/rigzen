//! Synthetic replay of the HID exchange. No hardware, fixtures or private data.
#[path = "support/qc.rs"]
mod qc;
use anyhow::Result;
use flate2::{Compression, write::GzEncoder};
use rigzen_core::qc::wire::{Transport, inspect, read_snapshot};
use rigzen_core::{
    Rig,
    capture::{CopyPermit, Qc, check_copy},
    qc::wire::{LiveSnapshot, copy_to_empty},
};
use std::{collections::VecDeque, io::Write, time::Duration};

fn reports(direction: u8, cmd: u16, payload: &[u8]) -> Vec<[u8; 129]> {
    let mut data = payload.to_vec();
    data.extend(cmd.to_le_bytes());
    data.extend([0; 6]);
    let mut output = Vec::new();
    for (i, chunk) in data.chunks(126).enumerate() {
        let mut report = [0; 129];
        report[0] = direction;
        report[1] = chunk.len() as u8;
        if i == 0 {
            report[2] |= 64
        }
        if (i + 1) * 126 >= data.len() {
            report[2] |= 128
        }
        report[3..3 + chunk.len()].copy_from_slice(chunk);
        output.push(report);
    }
    output
}

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut writer = GzEncoder::new(Vec::new(), Compression::fast());
    writer.write_all(data).unwrap();
    writer.finish().unwrap()
}

#[test]
fn two_independent_fragment_streams_and_an_unknown_command() {
    let mut capture = reports(1, 15, &[0; 315]);
    capture.insert(1, reports(2, 10, &[8, 3, 16, 1])[0]);
    capture.extend(reports(1, 800, &gzip(&[0; 300])));
    let summary = inspect(&capture.concat()).unwrap();
    assert_eq!(summary.reports, 5);
    assert_eq!(summary.messages.len(), 3);
    assert_eq!(summary.messages[0].direction, "to_device");
    assert_eq!(summary.messages[1].direction, "from_device");
    assert_eq!(summary.messages[1].name, Some("RecallPreset"));
    assert_eq!(summary.messages[1].payload_bytes, 315);
    assert_eq!(summary.messages[2].name, None);
    assert_eq!(summary.messages[2].command, 800);
    assert!(summary.messages[2].compressed);
    assert_eq!(summary.messages[2].payload_bytes, 300);
}

#[test]
fn rejects_lost_or_invalid_fragments_and_overlapping_starts() {
    let stream = reports(1, 15, &[0; 300]);
    assert!(inspect(&stream[0]).is_err());
    assert!(inspect(&stream[1..].concat()).is_err());
    assert!(inspect(&[stream[0], stream[0], stream[2]].concat()).is_err());
    let packet = reports(1, 10, &[])[0];
    assert!(inspect(&packet[..128]).is_err());
    for (index, bad) in [(0, 0), (1, 7), (1, 127), (2, 0xc1)] {
        let mut damaged = packet;
        damaged[index] = bad;
        assert!(inspect(&damaged).is_err());
    }
}

#[test]
fn enforces_total_expansion_and_crc_and_rejects_hidden_members() {
    let large = gzip(&vec![0; rigzen_core::MAX_INPUT_BYTES / 2 + 1]);
    let frames = reports(1, 1, &large);
    assert!(inspect(&[frames.clone(), frames].concat().concat()).is_err());
    let mut compressed = gzip(b"test");
    compressed.pop();
    assert!(inspect(&reports(1, 1, &compressed).concat()).is_err());
    let mut corrupt = gzip(b"test");
    let crc = corrupt.len() - 8;
    corrupt[crc] ^= 1;
    assert!(inspect(&reports(1, 1, &corrupt).concat()).is_err());
    let joined = [gzip(b"one"), gzip(b"two")].concat();
    assert!(inspect(&reports(1, 1, &joined).concat()).is_err());
}

// A length-delimited protobuf field. All test payloads are <16 KiB.
fn field(tag: u8, bytes: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    if bytes.len() < 128 {
        out.push(bytes.len() as u8)
    } else {
        out.extend([(bytes.len() as u8) | 128, (bytes.len() >> 7) as u8]);
    }
    out.extend(bytes);
    out
}

#[derive(Default, PartialEq, Clone, Copy, Debug)]
enum Fault {
    #[default]
    None,
    Mini,
    Unsupported,
    ChangedSerial,
    ChangedScene,
    ChangedSlot,
    ChangedDirty,
    ChangedPreset,
    ChangedDirectory,
    BadIndex,
    Indexed,
    DuplicateKey,
    NameMismatch,
    StaleOnly,
    NoIdPosition,
    NoIdCompatibility,
    Incompatible,
    EmptyCatalog,
    Disconnect,
    Silent,
}

#[derive(Copy, Clone, Debug, PartialEq)]
enum CopyCase {
    Normal,
    Collision,
    BeforeDirectory,
    BeforePointer,
    BeforeGrid,
    BeforeDirty,
    Uncertain,
    Unchanged,
    OtherRecord,
    SourceRecord,
    PostDirty,
    DelayedDirty,
    DelayedClean,
    PartialEq,
    Opaque,
    ChangedMidi,
    PostPointer,
}
// Synthetic blocks on unrelated rows, including a repeated amp. The
// active scene is H. Only the EQ is shared across all eight scenes.
const ADDRESSES: [(u8, u8, u8); 3] = [(0, 0, 6), (1, 4, 2), (2, 2, 1)];
const START: [f32; 3] = [0.6, 0.4, 0.3];

#[derive(Clone, Copy)]
struct Tone {
    values: [f32; 3],
    expected: usize,
    expression: bool,
    wrong_family: bool,
    partial_eq: bool,
}

impl Default for Tone {
    fn default() -> Self {
        Self {
            values: START,
            expected: 0,
            expression: false,
            wrong_family: false,
            partial_eq: false,
        }
    }
}

impl Tone {
    fn grid(&self) -> Vec<u8> {
        qc::grid_with_extra(0.6, 8, &[], false, |row, column| {
            let duplicate = (row, column) == (0, 1);
            let i = if duplicate {
                0
            } else {
                ADDRESSES
                    .iter()
                    .position(|&(r, c, _)| row == r && column == c)?
            };
            let model = if self.wrong_family && i == 2 {
                5005
            } else {
                [1183, 46, 4003][i]
            };
            let mut block = qc::value(1, model);
            for _ in 0..ADDRESSES[i].2 {
                block.extend(qc::bytes(2, &[]));
            }
            let mut param = qc::value(4, u32::from(i != 2));
            if self.expression && i == 1 {
                param.extend(qc::value(1, 1));
            }
            for j in 0..8 {
                let value = if duplicate || (i != 2 && j != 7) {
                    0.5
                } else if i == 2 && self.partial_eq && j != 0 {
                    START[i]
                } else {
                    self.values[i]
                };
                let scalar = [vec![21], value.to_le_bytes().to_vec()].concat();
                param.extend(qc::bytes(5, &scalar));
            }
            block.extend(qc::bytes(2, &param));
            Some(block)
        })
    }
}

#[derive(Default)]
struct Replay {
    selecting: bool,
    switches: usize,
    named: bool,
    vacant: bool,
    tone: Option<Tone>,
    case: Option<CopyCase>,
    creates: usize,
    editing: Option<CopyCase>,
    level: Option<f32>,
    edits: usize,
    inbox: VecDeque<[u8; 129]>,
    sent: Vec<u16>,
    fault: Fault,
    requests: Vec<Vec<u8>>,
}

impl Replay {
    fn copying(case: CopyCase) -> Self {
        Self {
            case: Some(case),
            ..Self::default()
        }
    }

    fn editing(case: CopyCase) -> Self {
        Self {
            creates: 1,
            editing: Some(case),
            ..Self::copying(CopyCase::Normal)
        }
    }

    fn simulation(&self, case: CopyCase, cmd: u16) -> Option<Vec<u8>> {
        use CopyCase::*;
        let saved = (self.creates != 0 || self.switches != 0) && case != Unchanged;
        let case = match self.editing {
            Some(fault)
                if self.edits != 0
                    || matches!(
                        fault,
                        BeforePointer | BeforeDirty | BeforeDirectory | BeforeGrid
                    ) =>
            {
                fault
            }
            _ => case,
        };
        let last_guard = self.sent.iter().filter(|&&n| n == 4).count() >= 3
            && ((!saved && self.creates == 0) || (self.editing.is_some() && self.edits == 0));
        Some(match cmd {
            2 => {
                let pos = if (last_guard && case == BeforePointer) || (saved && case == PostPointer)
                {
                    2
                } else {
                    u8::from(saved)
                };
                vec![26, 1, b'q', 32, pos]
            }
            34 => vec![
                24,
                u8::from(if self.vacant && !saved {
                    !(last_guard && case == BeforeDirty)
                } else if self.editing.is_some() {
                    let first = self
                        .sent
                        .iter()
                        .rev()
                        .take_while(|&&v| v != 1)
                        .filter(|&&v| v == 34)
                        .count()
                        == 1;
                    (self
                        .tone
                        .map_or(self.level.is_some(), |t| t.values != START)
                        && case != PostDirty
                        && !(case == DelayedDirty && first)
                        && (case != DelayedClean || first))
                        || (last_guard && case == BeforeDirty)
                } else {
                    (saved && case == PostDirty) || (last_guard && case == BeforeDirty)
                }),
            ],
            4 => {
                let mut folder = [field(10, b"q"), field(26, b"Test")].concat();
                for i in 0..256 {
                    let mut record = vec![16];
                    prost::encoding::encode_varint(i, &mut record);
                    if i == 0 && !self.vacant {
                        record.extend(field(
                            10,
                            if case == Collision {
                                b"q/TRIAL.pb"
                            } else {
                                b"q/Example.pb"
                            },
                        ));
                        record.extend(field(26, b"Example"));
                    } else if i == 1 && (self.named || (saved && !self.selecting)) {
                        record.extend(field(10, b"q/Trial.pb"));
                        record.extend(field(26, b"Trial"));
                    }
                    record.extend([0x98, 1, 0]);
                    if (last_guard && case == BeforeDirectory && i == 1)
                        || (saved
                            && ((case == OtherRecord && i == 214)
                                || (case == SourceRecord && i == 0)))
                    {
                        record.extend(field(90, b"opaque"));
                    }
                    folder.extend(field(58, &record));
                }
                [vec![24, 0], field(34, &folder)].concat()
            }
            15 => {
                let mut grid = self
                    .tone
                    .map_or_else(|| qc::grid(self.level.unwrap_or(0.6), 8), |t| t.grid());
                if saved {
                    let mut renamed = field(18, b"Trial");
                    renamed.extend(qc::value(3, 42));
                    renamed.extend(qc::bytes(4, b"now"));
                    renamed.extend_from_slice(&grid[field(18, b"Example").len()..]);
                    grid = renamed;
                } else if self.vacant {
                    grid.drain(..field(18, b"Example").len());
                }
                grid.extend(qc::bytes(
                    16,
                    &qc::value(5, if saved && case == ChangedMidi { 9 } else { 2 }),
                ));
                if (saved && case == Opaque) || (last_guard && case == BeforeGrid) {
                    grid.extend(qc::bytes(400, b"unrelated"));
                }
                field(26, &grid)
            }
            _ => return None,
        })
    }

    fn reply(&self, cmd: u16, again: bool) -> Vec<u8> {
        if let Some(reply) = self.case.and_then(|case| self.simulation(case, cmd)) {
            return reply;
        }
        let fault = self.fault;
        match cmd {
            10 => {
                let release = if fault == Fault::Unsupported {
                    b"4.0.0"
                } else {
                    b"4.1.0"
                };
                let serial = if fault == Fault::ChangedSerial && again {
                    b"two"
                } else {
                    b"one"
                };
                [
                    field(34, release),
                    field(74, serial),
                    vec![96, u8::from(fault == Fault::Mini)],
                ]
                .concat()
            }
            2 => vec![
                26,
                1,
                b'q',
                32,
                u8::from(fault == Fault::ChangedSlot && again),
            ],
            13 => vec![
                24,
                if fault == Fault::ChangedScene && again {
                    5
                } else {
                    7
                },
            ],
            34 => {
                if fault == Fault::ChangedDirty && again {
                    vec![24, 1]
                } else {
                    vec![]
                }
            }
            4 => {
                let mut folder = [field(10, b"q"), field(26, b"Setlist")].concat();
                let mut current = [field(10, b"private-key"), field(26, b"Mock")].concat();
                if self.vacant {
                    current.clear();
                    if fault == Fault::Indexed {
                        current.extend([0xa0, 1, 0]);
                    }
                }
                if fault == Fault::ChangedDirectory && again {
                    current.extend(field(90, b"opaque change"));
                }
                folder.extend(field(58, &current));
                for index in 1..256 {
                    let data = match (fault, index) {
                        (Fault::DuplicateKey, 2) => field(10, b"private-key"),
                        (Fault::BadIndex, 3) => vec![16, 2],
                        (Fault::Indexed, i) => {
                            let mut raw = vec![16];
                            prost::encoding::encode_varint(i as u64, &mut raw);
                            // Optional boolean 19, explicitly false.
                            if i != 1 {
                                raw.extend([0x98, 1, 0]);
                            }
                            match i {
                                2 => raw.extend([0x98, 1, 0]),     // duplicate false
                                3 => raw.extend([0xA0, 1, 0]), // unknown field, even though zero
                                4 => *raw.last_mut().unwrap() = 1, // read-only
                                5 => raw.extend(field(82, b"cloud")),
                                6 => raw.extend(field(26, b"")),
                                7 => raw.extend(field(10, b"key")),
                                8 => raw.extend([0x98, 1, 1, 0x98, 1, 0]), // last flag wins when decoded
                                _ => {}
                            }
                            raw
                        }
                        (_, 5) => field(90, b"opaque"),
                        _ => vec![],
                    };
                    folder.extend(field(58, &data));
                }
                [vec![24, 0], field(34, &folder)].concat()
            }
            15 => {
                let mut grid = field(
                    18,
                    if fault == Fault::NameMismatch {
                        b"Wrong"
                    } else {
                        b"Mock"
                    },
                );
                if self.vacant {
                    grid = qc::grid(0.6, 8);
                }
                if fault == Fault::ChangedPreset && again {
                    grid.extend([24, 1]);
                }
                field(26, &grid)
            }
            _ => panic!("unexpected request {cmd}"),
        }
    }
}

impl Transport for Replay {
    fn receive(&mut self, timeout: Duration) -> Result<Option<[u8; 129]>> {
        assert!(!timeout.is_zero());
        if self.fault == Fault::Disconnect && self.sent.contains(&15) {
            anyhow::bail!("disconnected")
        }
        Ok(self.inbox.pop_front())
    }
    fn send(&mut self, r: &[u8; 129]) -> Result<()> {
        assert_eq!(r[0], 2);
        assert_eq!(r[2], 192);
        let end = 3 + usize::from(r[1]) - 8;
        let cmd = u16::from_le_bytes([r[end], r[end + 1]]);
        let again = self.sent.contains(&cmd);
        self.sent.push(cmd);
        let body = &r[3..end];
        match cmd {
            32 => assert_eq!(body, &[8, 1, 24, 1]),
            51 => {
                assert!(!again);
                assert_eq!(body, &[8, 3]);
                assert!(self.sent.contains(&49));
                self.inbox.extend(reports(1, cmd, &[8, 3]));
                if self.fault == Fault::EmptyCatalog {
                    self.inbox.extend(reports(1, cmd, &[8, 1, 26, 0]));
                } else {
                    let mut body = vec![8, 1];
                    body.extend(field(26, &[7; 300]));
                    self.inbox.extend(reports(1, cmd, &body));
                }
            }
            49 => assert_eq!(body, &[16, u8::from(!again)]),
            10 if body.starts_with(&[8, 1]) => {
                let prefix = body.strip_suffix(b"\x5a\x054.1.0").unwrap();
                assert!(prefix.starts_with(&[8, 1, 16]));
                let mut reply = if self.fault == Fault::NoIdCompatibility {
                    vec![8, 1]
                } else {
                    prefix.to_vec()
                };
                reply.extend([112, u8::from(self.fault != Fault::Incompatible)]);
                self.inbox.extend(reports(1, cmd, &reply))
            }
            10 => {
                assert_eq!(body, &[8, 3]);
                if self.fault != Fault::Silent {
                    let mut reply = vec![8, 1];
                    reply.extend(self.reply(10, again));
                    self.inbox.extend(reports(1, cmd, &reply));
                    self.inbox.extend(reports(1, cmd, &[8, 3]));
                }
            }
            2 if self.selecting && body.starts_with(&[8, 1, 16]) => {
                self.switches += 1;
                assert_eq!(self.switches, 1);
                assert_eq!(self.sent.iter().filter(|&&c| c == 4).count(), 3);
                assert_eq!(self.sent.iter().filter(|&&c| c == 15).count(), 3);
                let end = body[3..].iter().position(|n| *n < 128).unwrap() + 4;
                assert!(!self.requests.iter().any(|v| v == &body[3..end]));
                self.requests.push(body[3..end].to_vec());
                assert_eq!(&body[end..], &[26, 1, b'q', 32, 1, 40, 0]);
                if self.case == Some(CopyCase::Uncertain) {
                    anyhow::bail!("lost connection");
                }
                // An echo alone is not a correlated selection read.
                self.inbox.extend(reports(1, cmd, body));
            }
            1 if self.editing.is_some() => {
                self.edits += 1;
                assert_eq!(self.edits, 1);
                assert_eq!(body[..3], [8, 1, 16]);
                let n = body[3..].iter().position(|&v| v < 128).unwrap() + 4;
                assert_ne!(&body[3..n], &[0]);
                assert!(!self.requests.iter().any(|old| old == &body[3..n]));
                self.requests.push(body[3..n].to_vec());
                // Decode against independent wire bytes. Exactly one float,
                // explicit parameter, column and row, no assignment.
                let (row, col, index) = self.tone.map_or((3, 6, 0), |t| ADDRESSES[t.expected]);
                let data = &body[n..];
                let float = f32::from_le_bytes(data[11..15].try_into().unwrap());
                let scalar = [vec![21], float.to_le_bytes().to_vec()].concat();
                let param = [field(42, &scalar), vec![48, index]].concat();
                let block = [field(18, &param), vec![40, col]].concat();
                let chain = [field(42, &block), vec![112, row]].concat();
                assert_eq!(data, field(26, &field(90, &chain)));
                if self.editing == Some(CopyCase::Uncertain) {
                    anyhow::bail!("delivery unknown")
                }
                if self.editing != Some(CopyCase::Unchanged) {
                    if let Some(tone) = &mut self.tone {
                        tone.values[tone.expected] = float;
                        tone.partial_eq = self.editing == Some(CopyCase::PartialEq);
                    } else {
                        self.level = Some(float)
                    }
                }
            }
            4 if self.case.is_some() && body.starts_with(&[8, 0, 16]) => {
                self.creates += 1;
                assert_eq!(self.creates, 1);
                let n = body[3..].iter().position(|&v| v < 128).unwrap() + 4;
                assert!(!self.requests.iter().any(|id| id == &body[3..n]));
                self.requests.push(body[3..n].to_vec());
                // Explicit preset kind 0, local folder, position 1 and name.
                // No preset data or any other fields are permitted.
                let record = [vec![16, 1], field(26, b"Trial")].concat();
                let folder = [field(10, b"q"), vec![32, 0], field(58, &record)].concat();
                assert_eq!(&body[n..], [vec![24, 0], field(34, &folder)].concat());
                if self.case == Some(CopyCase::Uncertain) {
                    anyhow::bail!("delivery unknown")
                }
            }
            2 | 4 | 13 | 15 | 34 => {
                // Permit only READ plus a request ID and, for File, omit_factory_content.
                assert_eq!(body[..3], [8, 3, 16]);
                let id = if cmd == 4 {
                    body[3..].strip_suffix(&[88, 1]).unwrap()
                } else {
                    &body[3..]
                };
                assert!(id[..id.len() - 1].iter().all(|x| *x >= 128));
                assert!(*id.last().unwrap() < 128);
                assert!(!self.requests.iter().any(|old| old == id));
                self.requests.push(id.to_vec());
                if self.fault == Fault::Silent {
                    return Ok(());
                }
                // Stale ID, then matching bare READ ack, neither is state.
                self.inbox.extend(reports(1, cmd, &[8, 1, 16, 1]));
                self.inbox.extend(reports(1, cmd, body));
                if self.fault == Fault::StaleOnly && cmd == 34 {
                    return Ok(());
                }
                if cmd == 2 && self.fault == Fault::NoIdPosition {
                    let mut untagged = vec![8, 1];
                    untagged.extend(self.reply(cmd, again));
                    self.inbox.extend(reports(1, cmd, &untagged));
                    return Ok(());
                }
                let mut header = vec![8, 1, 16];
                header.extend(id);
                if cmd == 4 {
                    let mut other = header.clone();
                    other.extend([24, 0, 34, 3, 10, 1, b'x']);
                    self.inbox.extend(reports(1, cmd, &other));
                }
                header.extend(self.reply(cmd, again));
                self.inbox.extend(reports(1, cmd, &header));
            }
            _ => panic!("forbidden command {cmd}"),
        }
        Ok(())
    }
}

fn archive_snapshot(s: &LiveSnapshot) -> Result<Qc> {
    let bytes = serde_json::to_vec_pretty(&s.report(true)?)?;
    Qc::decode(rigzen_core::digest(&bytes), &bytes, &s.preset)
}

#[test]
fn vacant_directory_evidence_is_never_a_saved_identity_or_a_clean_grid_claim() -> Result<()> {
    use rigzen_core::qc::wire::{VacantGrid, read_vacant};
    let blank = || Replay {
        vacant: true,
        ..Replay::default()
    };
    let mut replay = blank();
    let result = read_vacant(&mut replay, 0)?;
    let summary = result.report(false)?;
    assert_eq!(summary["directory_record_blank"], true);
    assert_eq!(summary["occupied_working_cells"], 1);
    assert_eq!(summary["clean_blank_proven"], false);
    assert_eq!(summary["write_allowed"], false);
    assert!(summary.get("binding").is_none());
    assert_eq!(replay.sent.iter().filter(|&&cmd| cmd == 15).count(), 2);
    assert_eq!(replay.sent.iter().filter(|&&cmd| cmd == 4).count(), 2);
    assert_eq!(replay.sent.iter().filter(|&&cmd| cmd == 51).count(), 1);
    assert!(!replay.sent.contains(&1));
    let (listing, repo) = result.target_data();
    let report = serde_json::to_vec_pretty(&result.report(true)?)?;
    let grid = result.working_grid();
    let other = VacantGrid::decode(&report, grid, listing, repo)?;
    assert_eq!(other.report(false)?, summary);
    assert!(Qc::decode(rigzen_core::digest(&report), &report, grid).is_err());
    assert!(VacantGrid::decode(&report, grid, listing, b"different").is_err());
    assert!(VacantGrid::decode(&report, &qc::grid(0.8, 8), listing, repo).is_err());
    assert!(read_snapshot(&mut blank()).is_err());
    assert!(read_vacant(&mut blank(), 1).is_err());
    assert!(read_vacant(&mut Replay::default(), 0).is_err());
    for fault in [
        Fault::ChangedSlot,
        Fault::ChangedScene,
        Fault::ChangedDirty,
        Fault::ChangedPreset,
        Fault::ChangedDirectory,
        Fault::BadIndex,
        Fault::Indexed,
    ] {
        let mut failed = Replay { fault, ..blank() };
        assert!(read_vacant(&mut failed, 0).is_err(), "{fault:?}");
        assert!(!failed.sent.contains(&1));
        assert_eq!(failed.sent.last(), Some(&49));
    }
    Ok(())
}

#[test]
fn target_retains_the_stable_private_listing_and_single_catalog_only() -> Result<()> {
    let mut replay = Replay::copying(CopyCase::Normal);
    let s = read_snapshot(&mut replay)?;
    let (directory, repo) = s.target_data()?;
    assert_eq!(repo, &[7; 300]);
    assert_eq!(replay.sent.iter().filter(|&&n| n == 51).count(), 1);
    archive_snapshot(&s)?.with_target(directory, repo)?;
    let mut altered = directory.to_vec();
    // Unknown directory fields must still change the bound directory.
    altered.extend([0x80, 0x03, 0]);
    assert!(archive_snapshot(&s)?.with_target(&altered, repo).is_err());
    assert!(archive_snapshot(&s)?.with_target(directory, &[]).is_err());
    let public = s.report(false)?.to_string();
    assert!(!public.contains("model_repo") && !public.contains("listing"));
    Ok(())
}

fn paired_selection(
    case: CopyCase,
    named: bool,
) -> Result<(Replay, rigzen_core::capture::SelectionPermit)> {
    let fixture = || Replay {
        selecting: true,
        named,
        ..Replay::copying(case)
    };
    let get = || -> Result<Qc> {
        let sample = read_snapshot(&mut fixture())?;
        let (dir, catalog) = sample.target_data()?;
        archive_snapshot(&sample)?.with_target(dir, catalog)
    };
    let first = get()?;
    let title = named.then_some("Trial");
    assert!(first.plan_selection(get()?, 0, None).is_err());
    assert!(first.plan_selection(get()?, 1, Some("Wrong")).is_err());
    assert!(
        first
            .plan_selection(get()?, 1, (!named).then_some("Trial"))
            .is_err()
    );
    let plan = first.plan_selection(get()?, 1, title)?;
    let id = serde_json::to_value(&plan)?["selection_id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        first
            .plan_selection(get()?, 2, None)?
            .authorize(&id)
            .is_err()
    );
    Ok((fixture(), plan.authorize(&id)?))
}

#[test]
fn one_position_update_after_backup_independent_of_file_and_grid_modes() -> Result<()> {
    use rigzen_core::qc::wire::{SelectionStep, select_position};
    for named in [true, false] {
        let (mut t, permit) = paired_selection(CopyCase::Normal, named)?;
        let mut steps = vec![];
        let summary = select_position(&mut t, permit, |obs| {
            match obs {
                SelectionStep::Before(initial) => {
                    assert_eq!(initial.position, 0);
                    steps.push("before");
                }
                SelectionStep::Named(after) => {
                    assert_eq!(after.position, 1);
                    steps.push("named");
                }
                SelectionStep::Vacant(after) => {
                    assert_eq!(after.report(false)?["position"], 1);
                    steps.push("vacant");
                }
            }
            Ok(())
        })?;
        assert_eq!(steps, ["before", if named { "named" } else { "vacant" }]);
        assert_eq!(t.switches, 1);
        assert_eq!((t.creates, t.edits), (0, 0));
        assert_eq!(t.sent.iter().filter(|&&cmd| cmd == 15).count(), 5);
        assert_eq!(summary["position_verified"], true);
        assert_eq!(summary["save_sent"], false);
        assert_eq!(summary["all_directory_records_unchanged"], 256);
        if !named {
            // A vacant directory position can still expose a populated grid.
            assert_eq!(summary["observed"]["structural_checks_passed"], false);
            assert_eq!(summary["observed"]["write_allowed"], false);
        }
    }
    Ok(())
}

#[test]
fn selection_cannot_lose_a_dirty_source_or_retry_uncertain_delivery() -> Result<()> {
    use CopyCase::*;
    use rigzen_core::qc::wire::select_position;
    for (case, sends) in [
        (BeforePointer, 0),
        (BeforeDirty, 0),
        (BeforeGrid, 0),
        (BeforeDirectory, 0),
        (Uncertain, 1),
        (PostPointer, 1),
        (OtherRecord, 1),
    ] {
        let (mut t, permit) = paired_selection(case, false)?;
        assert!(
            select_position(&mut t, permit, |_| Ok(())).is_err(),
            "{case:?}"
        );
        assert_eq!((t.switches, t.creates, t.edits), (sends, 0, 0));
    }
    let (mut t, permit) = paired_selection(Normal, false)?;
    assert!(select_position(&mut t, permit, |_| anyhow::bail!("no backup")).is_err());
    assert_eq!(t.switches, 0);
    let (mut t, permit) = paired_selection(Normal, false)?;
    t.level = Some(0.7);
    assert!(select_position(&mut t, permit, |_| Ok(())).is_err());
    assert_eq!(t.switches, 0);
    Ok(())
}

#[test]
fn discard_binds_exact_trial_and_checks_last_guard_before_one_switch() -> Result<()> {
    use CopyCase::*;
    use rigzen_core::qc::wire::{DiscardStep, discard_trial, read_vacant};
    let build = |case| Replay {
        selecting: true,
        named: true,
        vacant: true,
        ..Replay::copying(case)
    };
    let capture = || read_vacant(&mut build(Normal), 0);
    let trial = capture()?;
    let earlier = capture()?;
    assert!(earlier.plan_discard(capture()?, 1, "Other").is_err());
    assert!(earlier.plan_discard(capture()?, 0, "Trial").is_err());
    assert!(earlier.plan_discard(capture()?, 2, "Trial").is_err());
    assert!(earlier.plan_discard(trial, 1, "Trial").is_err());
    let changed = || Replay {
        level: Some(0.7),
        ..build(Normal)
    };
    assert!(
        earlier
            .plan_discard(read_vacant(&mut changed(), 0)?, 1, "Trial")
            .is_err()
    );
    let plan = || earlier.plan_discard(capture()?, 1, "Trial");
    let id = |p: &rigzen_core::capture::DiscardPlan| -> Result<String> {
        let value = serde_json::to_value(p)?;
        assert_eq!(value["review"]["discards_unsaved_changes"], true);
        Ok(value["discard_id"].as_str().unwrap().to_owned())
    };
    let old_id = id(&plan()?)?;
    assert!(plan()?.authorize(&old_id).is_err());
    let permit = || {
        let p = plan()?;
        let id = id(&p)?;
        p.authorize(&id)
    };

    let mut run = build(Normal);
    let mut steps = vec![];
    let result = discard_trial(&mut run, permit()?, |s| {
        steps.push(match s {
            DiscardStep::Before(v) => {
                assert_eq!(v.working_grid(), earlier.working_grid());
                "backup"
            }
            DiscardStep::Intent => "intent",
            DiscardStep::After(s) => {
                assert_eq!(s.position, 1);
                "named"
            }
        });
        Ok(())
    })?;
    assert_eq!(steps, ["backup", "intent", "named"]);
    assert_eq!((run.switches, run.creates, run.edits), (1, 0, 0));
    assert_eq!(result["all_directory_records_unchanged"], 256);
    assert_eq!(result["saved_bytes_verified"], false);
    for (case, sends) in [
        (BeforePointer, 0),
        (BeforeDirty, 0),
        (BeforeGrid, 0),
        (BeforeDirectory, 0),
        (Uncertain, 1),
        (OtherRecord, 1),
        (PostPointer, 1),
        (PostDirty, 1),
    ] {
        let mut t = build(case);
        assert!(
            discard_trial(&mut t, permit()?, |_| Ok(())).is_err(),
            "{case:?}"
        );
        assert_eq!((t.switches, t.creates, t.edits), (sends, 0, 0));
    }
    let mut t = changed();
    assert!(discard_trial(&mut t, permit()?, |_| Ok(())).is_err());
    assert_eq!(t.switches, 0);
    for fail_at in 0..2 {
        let mut t = build(Normal);
        let mut entries = 0;
        assert!(
            discard_trial(&mut t, permit()?, |_| {
                if entries == fail_at {
                    anyhow::bail!("archive unavailable")
                }
                entries += 1;
                Ok(())
            })
            .is_err()
        );
        assert_eq!(t.switches, 0);
    }
    Ok(())
}

fn reviewed(case: CopyCase) -> Result<(CopyPermit, String)> {
    let before = archive_snapshot(&read_snapshot(&mut Replay::copying(case))?)?;
    let check = archive_snapshot(&read_snapshot(&mut Replay::copying(case))?)?;
    let rig = Rig::from_captures(vec![before], None, None)?;
    let plan = rig.plan_qc_copy(&check, 1, "Trial")?;
    let id = plan.copy_id.clone();
    assert!(
        rig.plan_qc_copy(&check, 1, "Different")?
            .authorize(&id)
            .is_err()
    );
    assert!(
        rig.plan_qc_copy(&check, 2, "Trial")?
            .authorize(&id)
            .is_err()
    );
    Ok((plan.authorize(&id)?, id))
}

#[test]
fn one_native_create_and_pinned_offline_reconciliation() -> Result<()> {
    use CopyCase::*;
    for case in [Normal, Unchanged] {
        let (permit, id) = reviewed(case)?;
        let record = permit.record()?;
        let mut replay = Replay::copying(case);
        let mut journal = vec![];
        let outcome = copy_to_empty(&mut replay, permit, |_, snapshot| {
            journal.push(archive_snapshot(snapshot)?);
            Ok(())
        })?;
        assert_eq!(replay.creates, 1);
        assert_eq!(journal.len(), 2);
        assert_eq!(outcome.working_copy_observed, case == Normal);
        assert_eq!(
            outcome.unchanged_records,
            if case == Normal { 255 } else { 256 }
        );
        assert!(
            outcome.source_record_unchanged
                && !outcome.retry_allowed
                && !outcome.independent_saved_bytes_verified
        );
        assert_eq!(
            check_copy(&record, &id, &journal[0], &journal[1])?.working_copy_observed,
            case == Normal
        );
        assert!(check_copy(&record, "wrong", &journal[0], &journal[1]).is_err());
        assert!(check_copy(&record, &id, &journal[0], &journal[0]).is_err());
    }
    Ok(())
}

#[test]
fn stop_on_disagreement_and_never_retry_or_recall() -> Result<()> {
    use CopyCase::*;
    for case in [
        Collision,
        BeforeDirectory,
        BeforePointer,
        BeforeGrid,
        BeforeDirty,
        Uncertain,
        OtherRecord,
        SourceRecord,
        PostDirty,
        Opaque,
        ChangedMidi,
        PostPointer,
    ] {
        let (permit, _) = reviewed(case)?;
        let mut replay = Replay::copying(case);
        let saved = copy_to_empty(&mut replay, permit, |_, _| Ok(()));
        assert!(saved.is_err(), "{case:?}");
        let expected = usize::from(!matches!(
            case,
            Collision | BeforeDirectory | BeforePointer | BeforeGrid | BeforeDirty
        ));
        assert_eq!(replay.creates, expected, "{case:?}");
    }
    let (permit, _) = reviewed(Normal)?;
    let mut replay = Replay::copying(Normal);
    assert!(copy_to_empty(&mut replay, permit, |_, _| anyhow::bail!("disk full")).is_err());
    assert_eq!(replay.creates, 0);
    Ok(())
}

fn tone_plan(
    tone: Tone,
    change: impl FnOnce(&mut rigzen_core::recipe::Recipe),
) -> Result<rigzen_core::capture::EditPlan> {
    use CopyCase::Normal;
    let source = || -> Result<Qc> {
        archive_snapshot(&read_snapshot(&mut Replay {
            tone: Some(tone),
            ..Replay::copying(Normal)
        })?)
    };
    let copy =
        Rig::from_captures(vec![source()?], None, None)?.plan_qc_copy(&source()?, 1, "Trial")?;
    let copy_id = copy.copy_id.clone();
    let record = copy.authorize(&copy_id)?.record()?;
    let before = source()?;
    let baseline = read_snapshot(&mut Replay {
        tone: Some(tone),
        ..Replay::editing(Normal)
    })?;
    let rig = Rig::from_captures(vec![archive_snapshot(&baseline)?], None, None)?;
    let mut recipe = rigzen_core::recipe::Recipe::draft(&rig)?;
    let rows = &mut recipe.qc.as_mut().unwrap().controls;
    rows.retain(|s| {
        matches!(
            s.address.as_str(),
            "R1C1.param[6]" | "R2C5.param[2]" | "R3C3.param[1]"
        ) && s.scene.is_none_or(|s| s == 'H')
    });
    assert_eq!(rows.len(), 3);
    for (row, target) in rows.iter_mut().zip([5.5, 3.5, 120.]) {
        row.value = target
    }
    if tone.wrong_family {
        rows[2].value = 4.;
    }
    change(&mut recipe);
    rigzen_core::capture::plan_qc_edit(
        &record,
        &copy_id,
        &before,
        archive_snapshot(&baseline)?,
        &recipe,
    )
}

#[test]
fn static_and_scene_edits_require_verified_prefix_and_reverse_in_order() -> Result<()> {
    use rigzen_core::qc::wire::edit_control;
    let mut tone = Tone::default();
    let mut plan = tone_plan(tone, |_| {})?;
    let mut inverses = vec![];
    for step in 0..3 {
        tone.expected = step;
        let id = plan.edit_id.clone();
        let permit = plan.clone().authorize(&id)?;
        let record = permit.record()?;
        let review: serde_json::Value = serde_json::from_slice(&record)?;
        assert_eq!(
            review["control"]["scope"],
            if step == 2 {
                "all_scenes"
            } else {
                "active_scene"
            }
        );
        assert_eq!(review["control"]["step"], step + 1);
        assert_eq!(review["control"]["index"], ADDRESSES[step].2);
        if step > 0 {
            // Dirty alone is insufficient. A small unrelated edit blocks the next send.
            let mut changed = tone;
            changed.values[0] += 0.02;
            let mut invalid = Replay {
                tone: Some(changed),
                ..Replay::editing(CopyCase::Normal)
            };
            assert!(
                edit_control(&mut invalid, plan.clone().authorize(&id)?, |_, _| Ok(())).is_err()
            );
            assert_eq!(invalid.edits, 0);
        }
        if step == 2 {
            let mut partial = Replay {
                tone: Some(tone),
                ..Replay::editing(CopyCase::Normal)
            };
            partial.editing = Some(CopyCase::PartialEq);
            assert!(
                edit_control(&mut partial, plan.clone().authorize(&id)?, |_, _| Ok(())).is_err()
            );
            assert_eq!(partial.edits, 1);
        }
        let mut replay = Replay {
            tone: Some(tone),
            ..Replay::editing(CopyCase::Normal)
        };
        let mut journal = Vec::new();
        let result = edit_control(&mut replay, permit, |_, s| {
            journal.push(archive_snapshot(s)?);
            Ok(())
        })?;
        assert_eq!(replay.edits, 1);
        assert!(result.dirty);
        tone = replay.tone.unwrap();
        assert_eq!(
            tone.values[step],
            [0.55, 0.35, ((120f64 - 20.) / 19980.).powf(0.3) as f32][step]
        );
        let mut altered = record.clone();
        altered.push(b' ');
        assert!(
            plan.clone()
                .advance(&altered, &journal[0], &journal[1])
                .is_err()
        );
        assert!(
            plan.clone()
                .advance(&record, &journal[1], &journal[0])
                .is_err()
        );
        inverses.push(plan.clone().undo(&record, &journal[0], &journal[1])?);
        if step < 2 {
            plan = plan.advance(&record, &journal[0], &journal[1])?;
            assert!(plan.clone().authorize(&id).is_err());
        } else {
            assert!(
                plan.clone()
                    .advance(&record, &journal[0], &journal[1])
                    .is_err()
            );
        }
    }
    for (step, inverse) in inverses.into_iter().enumerate().rev() {
        let id = inverse.edit_id.clone();
        tone.expected = step;
        let mut replay = Replay {
            tone: Some(tone),
            ..Replay::editing(CopyCase::Normal)
        };
        let result = edit_control(&mut replay, inverse.authorize(&id)?, |_, _| Ok(()))?;
        assert_eq!(result.dirty, step != 0);
        assert_eq!(replay.edits, 1);
        tone = replay.tone.unwrap();
        assert_eq!(tone.values[step], START[step]);
    }
    assert_eq!(tone.values, START);
    Ok(())
}

#[test]
fn reject_unsafe_rows_before_the_first_tone_edit() {
    for tone in [
        Tone {
            expression: true,
            ..Tone::default()
        },
        Tone {
            wrong_family: true,
            ..Tone::default()
        },
    ] {
        assert!(tone_plan(tone, |_| {}).is_err());
    }
    assert!(
        tone_plan(Tone::default(), |r| r.qc.as_mut().unwrap().controls[2]
            .scene = Some('H'))
        .is_err()
    );
    assert!(
        tone_plan(Tone::default(), |r| r.qc.as_mut().unwrap().controls[2]
            .value = 25_000.)
        .is_err()
    );
    assert!(
        tone_plan(Tone::default(), |r| {
            let c = &mut r.qc.as_mut().unwrap().controls[1];
            c.value = c.base;
        })
        .is_err()
    );
}

fn edit_plan(
    change: impl FnOnce(&mut rigzen_core::recipe::Recipe),
) -> Result<rigzen_core::capture::EditPlan> {
    use CopyCase::Normal;
    let (copy, id) = reviewed(Normal)?;
    let source = archive_snapshot(&read_snapshot(&mut Replay::copying(Normal))?)?;
    let baseline = read_snapshot(&mut Replay::editing(Normal))?;
    let rig = Rig::from_captures(vec![archive_snapshot(&baseline)?], None, None)?;
    let mut recipe = rigzen_core::recipe::Recipe::focused(&rig, Some("R4C7"), Some('H'))?;
    recipe.qc.as_mut().unwrap().controls[0].value = 1.0;
    change(&mut recipe);
    rigzen_core::capture::plan_qc_edit(
        &copy.record()?,
        &id,
        &source,
        archive_snapshot(&baseline)?,
        &recipe,
    )
}

#[test]
fn one_unsaved_level_then_separately_reviewed_inverse() -> Result<()> {
    use CopyCase::Normal;
    use rigzen_core::{capture::check_edit, qc::wire::edit_control};
    let plan = edit_plan(|_| {})?;
    let id = plan.edit_id.clone();
    let original = plan.clone();
    let mut live = Replay::editing(CopyCase::DelayedDirty);
    let permit = plan.authorize(&id)?;
    let record = permit.record()?;
    let mut journal = Vec::new();
    let result = edit_control(&mut live, permit, |_, s| {
        journal.push(archive_snapshot(s)?);
        Ok(())
    })?;
    assert!(result.dirty && result.working_bytes_match && !result.saved_bytes_verified);
    assert_eq!((live.edits, live.creates), (1, 1));
    assert!(check_edit(&record, "wrong", &journal[0], &journal[1]).is_err());
    assert!(check_edit(&record, &id, &journal[0], &journal[0]).is_err());
    assert_eq!(
        check_edit(&record, &id, &journal[0], &journal[1])?.unchanged_records,
        256
    );
    assert_ne!(live.level, Some(0.6));
    let inverse = original.undo(&record, &journal[0], &journal[1])?;
    let inverse_id = inverse.edit_id.clone();
    assert_ne!(id, inverse_id);
    assert!(inverse.clone().authorize(&id).is_err());
    for mut invalid in [
        Replay::copying(Normal),
        Replay {
            level: Some(0.9),
            ..Replay::editing(Normal)
        },
        Replay {
            level: live.level,
            ..Replay::editing(CopyCase::BeforePointer)
        },
    ] {
        let check = inverse.clone().authorize(&inverse_id)?;
        assert!(edit_control(&mut invalid, check, |_, _| Ok(())).is_err());
        assert_eq!(invalid.edits, 0);
    }
    // The first reply may still say dirty while the original value
    // takes effect. Also accept an exact restoration that stays dirty.
    for (case, dirty) in [(CopyCase::DelayedClean, false), (Normal, true)] {
        let mut undo = Replay {
            level: live.level,
            ..Replay::editing(case)
        };
        let reverse = inverse.clone().authorize(&inverse_id)?;
        let result = edit_control(&mut undo, reverse, |_, _| Ok(()))?;
        assert_eq!(result.dirty, dirty);
        assert!(result.working_bytes_match);
        assert_eq!(undo.level, Some(0.6));
        assert_eq!(undo.edits, 1);
    }
    for case in [
        CopyCase::PostPointer,
        CopyCase::ChangedMidi,
        CopyCase::Uncertain,
    ] {
        let mut undo = Replay {
            level: live.level,
            ..Replay::editing(case)
        };
        let reverse = inverse.clone().authorize(&inverse_id)?;
        assert!(edit_control(&mut undo, reverse, |_, _| Ok(())).is_err());
        assert_eq!(undo.edits, 1);
    }
    Ok(())
}

#[test]
fn edit_requires_one_current_scene_and_a_matching_review() -> Result<()> {
    assert!(edit_plan(|r| r.qc.as_mut().unwrap().controls[0].scene = Some('A')).is_err());
    assert!(edit_plan(|r| r.qc.as_mut().unwrap().controls[0].scene = None).is_err());
    assert!(edit_plan(|r| r.qc.as_mut().unwrap().controls[0].value = 18.0).is_err());
    assert!(edit_plan(|r| r.qc.as_mut().unwrap().controls[0].base = -40.0).is_err());
    assert!(
        edit_plan(|r| {
            let v = &mut r.qc.as_mut().unwrap().controls;
            v.push(v[0].clone());
        })
        .is_err()
    );
    assert!(edit_plan(|_| {})?.authorize("wrong").is_err());
    Ok(())
}

#[test]
fn edit_refuses_drift_and_never_retries_or_undoes_automatically() -> Result<()> {
    use CopyCase::*;
    use rigzen_core::qc::wire::edit_control;
    let plan = edit_plan(|_| {})?;
    let id = plan.edit_id.clone();
    for case in [
        Normal,
        BeforeDirty,
        BeforeGrid,
        BeforePointer,
        BeforeDirectory,
        Uncertain,
        Unchanged,
        PostDirty,
        PostPointer,
        Opaque,
        ChangedMidi,
        SourceRecord,
        OtherRecord,
    ] {
        let mut replay = Replay::editing(case);
        let mut archived = 0;
        let result = edit_control(&mut replay, plan.clone().authorize(&id)?, |_, _| {
            if case == Normal {
                anyhow::bail!("disk full")
            }
            archived += 1;
            Ok(())
        });
        assert!(result.is_err(), "{case:?}");
        let sent = usize::from(!matches!(
            case,
            Normal | BeforeDirty | BeforeGrid | BeforePointer | BeforeDirectory
        ));
        assert_eq!(replay.edits, sent, "{case:?}");
        assert_eq!(replay.creates, 1);
        // An unexpected pointer to an empty slot cannot produce a valid
        // second capture. Retain only the verified baseline in that case.
        let expected = match case {
            Normal => 0,
            Uncertain | PostPointer => 1,
            _ => 1 + sent,
        };
        assert_eq!(archived, expected, "{case:?} {:#?}", result.err());
    }
    for mut replay in [
        Replay::copying(Normal),
        Replay {
            level: Some(0.6),
            ..Replay::editing(Normal)
        },
    ] {
        assert!(edit_control(&mut replay, plan.clone().authorize(&id)?, |_, _| Ok(())).is_err());
        assert_eq!(replay.edits, 0);
    }
    Ok(())
}

#[test]
fn accepts_only_canonical_unmarked_index_records_including_explicit_false() {
    let session = read_snapshot(&mut Replay {
        fault: Fault::Indexed,
        ..Replay::default()
    })
    .unwrap();
    let binding = serde_json::to_value(&session.binding).unwrap();
    let expected: Vec<u32> = std::iter::once(1).chain(9..256).collect();
    assert_eq!(binding["blank_records"], serde_json::json!(expected));
    assert!(session.directory.slots[4].is_readonly);
    assert!(session.directory.slots[5].has_cloud_id);
}

#[test]
fn checks_fresh_working_state_against_local_directory_without_disclosing_ids() {
    let mut replay = Replay::default();
    let result = read_snapshot(&mut replay).unwrap();
    assert_eq!(result.position, 0);
    assert_eq!(result.active_scene, 7);
    assert!(!result.dirty);
    assert_eq!(result.directory.slots.len(), 256);
    assert_eq!(result.directory.slots[0].name, "Mock");
    let binding = serde_json::to_value(&result.binding).unwrap();
    let blank = binding["blank_records"].as_array().unwrap();
    assert!(blank.contains(&serde_json::json!(4)));
    assert!(!blank.contains(&serde_json::json!(0)) && !blank.contains(&serde_json::json!(5)));
    assert!(!binding.to_string().contains("private-key"));
    let second = read_snapshot(&mut Replay::default()).unwrap();
    let later = serde_json::to_value(second.binding).unwrap();
    for key in ["device", "setlist", "preset", "directory"] {
        assert_eq!(binding[key], later[key]);
    }
    assert!(binding["observed_us"].as_u64().unwrap() < later["observed_us"].as_u64().unwrap());
    let summary = serde_json::to_string(&result).unwrap();
    assert!(!summary.contains("binding") && !summary.contains(binding["device"].as_str().unwrap()));
    assert!(
        !summary.contains("private-key")
            && !summary.contains("\"preset\"")
            && !summary.contains("\"one\"")
    );
    assert_eq!(replay.sent.iter().filter(|&&cmd| cmd == 15).count(), 2);
    assert_eq!(replay.sent.last(), Some(&49));
    let catalog = replay.sent.iter().position(|&n| n == 51).unwrap();
    let first_pointer = replay.sent.iter().position(|&n| n == 2).unwrap();
    assert!(catalog < first_pointer);
}

#[test]
fn catalog_read_never_requests_a_grid_or_directory() -> Result<()> {
    let mut replay = Replay::default();
    assert_eq!(
        rigzen_core::qc::wire::read_model_repo(&mut replay)?,
        vec![7; 300]
    );
    assert!(
        replay
            .sent
            .iter()
            .all(|cmd| matches!(cmd, 10 | 32 | 49 | 51))
    );
    assert_eq!(replay.sent.last(), Some(&49));
    assert_eq!(replay.sent.iter().filter(|&&n| n == 51).count(), 1);
    for fault in [
        Fault::Mini,
        Fault::Unsupported,
        Fault::ChangedSerial,
        Fault::EmptyCatalog,
    ] {
        let mut bad = Replay {
            fault,
            ..Default::default()
        };
        assert!(rigzen_core::qc::wire::read_model_repo(&mut bad).is_err());
    }
    Ok(())
}

#[test]
fn rejects_unsupported_devices_and_conflicting_reads() {
    for fault in [
        Fault::Mini,
        Fault::Unsupported,
        Fault::ChangedSerial,
        Fault::ChangedScene,
        Fault::ChangedSlot,
        Fault::ChangedDirty,
        Fault::ChangedPreset,
        Fault::ChangedDirectory,
        Fault::BadIndex,
        Fault::DuplicateKey,
        Fault::NameMismatch,
    ] {
        let mut replay = Replay {
            fault,
            ..Default::default()
        };
        assert!(read_snapshot(&mut replay).is_err(), "{fault:?}");
        if matches!(fault, Fault::Mini | Fault::Unsupported) {
            assert_eq!(replay.sent, [32, 10]);
        } else {
            assert_eq!(replay.sent.last(), Some(&49));
        }
    }
}

#[test]
fn leaves_busy_sessions_alone_stops_on_disconnect_and_never_retries_stale_reads() {
    let mut busy = Replay::default();
    busy.inbox.push_back([0; 129]);
    assert!(read_snapshot(&mut busy).is_err());
    assert!(busy.sent.is_empty());
    for fault in [Fault::Silent, Fault::StaleOnly, Fault::Disconnect] {
        let mut replay = Replay {
            fault,
            ..Default::default()
        };
        assert!(read_snapshot(&mut replay).is_err());
        match fault {
            Fault::Silent => assert_eq!(replay.sent.iter().filter(|&&cmd| cmd == 10).count(), 1),
            Fault::StaleOnly => assert_eq!(replay.sent.iter().filter(|&&cmd| cmd == 34).count(), 1),
            Fault::Disconnect => assert_eq!(replay.sent.last(), Some(&15)),
            _ => unreachable!(),
        }
    }
}

#[test]
fn untagged_identity_and_catalog_never_relax_state_or_compatibility_checks() {
    for (fault, forbidden) in [
        (Fault::NoIdCompatibility, 49),
        (Fault::Incompatible, 49),
        (Fault::EmptyCatalog, 2),
        (Fault::NoIdPosition, 13),
    ] {
        let mut replay = Replay {
            fault,
            ..Default::default()
        };
        let error = read_snapshot(&mut replay)
            .err()
            .expect("unverified state accepted");
        assert!(!replay.sent.contains(&forbidden), "{fault:?}");
        if fault == Fault::NoIdPosition {
            let message = error.to_string();
            assert!(message.contains("SetlistPosition") && message.contains("1 missing IDs"));
        }
    }
}
