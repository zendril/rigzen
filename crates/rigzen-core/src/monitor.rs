//! A bounded MIDI observation. Port names, SysEx, notes and other payloads
//! never enter the log. A silent input cannot establish silence on a cable.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

const MAX_EVENTS: usize = 512;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Log {
    schema: u8,
    duration_ms: u32,
    events: Vec<Event>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Event {
    ProgramChange {
        at_ms: u32,
        channel: u8,
        program: u8,
    },
    ControlChange {
        at_ms: u32,
        channel: u8,
        controller: u8,
        value: u8,
    },
}

impl Event {
    fn checked_time(&self) -> Result<u32> {
        let (at, channel, valid) = match *self {
            Self::ProgramChange {
                at_ms,
                channel,
                program,
            } => (at_ms, channel, program < 128),
            Self::ControlChange {
                at_ms,
                channel,
                controller,
                value,
            } => (at_ms, channel, controller < 128 && value < 128),
        };
        ensure!(
            (1..=16).contains(&channel) && valid,
            "invalid MIDI channel or data"
        );
        Ok(at)
    }
}

impl Log {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        ensure!(bytes.len() <= 128 * 1024, "MIDI log exceeds 128 KiB");
        let log: Self = serde_json::from_slice(bytes)?;
        ensure!(
            log.schema == 1
                && (1000..=60000).contains(&log.duration_ms)
                && log.events.len() <= MAX_EVENTS,
            "invalid MIDI log header or event count"
        );
        let mut last = 0;
        for event in &log.events {
            let time = event.checked_time()?;
            ensure!(
                (last..log.duration_ms).contains(&time),
                "invalid MIDI event time"
            );
            last = time;
        }
        Ok(log)
    }

    pub(crate) fn duration_ms(&self) -> u32 {
        self.duration_ms
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }
}

/// Counts refer only to the messages in this input window. A repeated
/// number can be a legitimate second send or an intermediate preset.
#[derive(Default, Serialize)]
pub struct ChannelActivity {
    programs: Vec<u8>,
    repeated_program_values: usize,
    control_changes: usize,
    bank_select_messages: usize,
}

#[derive(Serialize)]
pub struct Activity {
    pub channels: std::collections::BTreeMap<u8, ChannelActivity>,
    pub event_count: usize,
}

impl Log {
    pub(crate) fn activity(&self) -> Activity {
        let mut channels = std::collections::BTreeMap::<u8, ChannelActivity>::new();
        let mut seen = std::collections::BTreeSet::new();
        for e in &self.events {
            match *e {
                Event::ProgramChange {
                    channel, program, ..
                } => {
                    let group = channels.entry(channel).or_default();
                    group.programs.push(program);
                    group.repeated_program_values += usize::from(!seen.insert((channel, program)));
                }
                Event::ControlChange {
                    channel,
                    controller,
                    ..
                } => {
                    let group = channels.entry(channel).or_default();
                    group.control_changes += 1;
                    group.bank_select_messages += usize::from(matches!(controller, 0 | 32));
                }
            }
        }
        Activity {
            channels,
            event_count: self.len(),
        }
    }
}

impl Activity {
    /// Compare raw messages only. No assumption that the monitor spans
    /// the transition or that this port feeds the physical playlist.
    pub(crate) fn compare(&self, channel: u8, expected: u32) -> serde_json::Value {
        let empty = ChannelActivity::default();
        let target = self.channels.get(&channel).unwrap_or(&empty);
        let count = target
            .programs
            .iter()
            .filter(|&&pc| u32::from(pc) == expected)
            .count();
        let other = target.programs.len() - count;
        let foreign = self.event_count - target.programs.len() - target.control_changes;
        let status = if self.event_count == 0 {
            "no_pc_or_cc"
        } else if target.bank_select_messages > 0 {
            "bank_select_observed"
        } else if target.programs.is_empty() {
            "no_pc_on_channel"
        } else if count == 0 {
            "expected_pc_absent"
        } else if other != 0 {
            "multiple_program_values"
        } else if count > 1 {
            "repeated_expected_pc"
        } else if self.event_count > 1 {
            "expected_pc_with_other_traffic"
        } else {
            "single_expected_pc"
        };
        serde_json::json!({"status":status,"matching_pc_count":count,"other_pc_count":other,
            "other_channel_events":foreign,"channel_control_changes":target.control_changes,
            "channel_bank_select":target.bank_select_messages!=0,
            "last_pc_matches":target.programs.last().map(|&pc|u32::from(pc)==expected)})
    }
}

/// The callback delivers one message at a time. Reject the entire window on
/// overflow or malformed PC/CC instead of exposing a misleading partial log.
pub struct Recorder {
    log: Log,
    failed: bool,
}

impl Recorder {
    pub fn new(seconds: u8) -> Result<Self> {
        ensure!(
            (1..=60).contains(&seconds),
            "monitor duration must be 1–60 seconds"
        );
        Ok(Self {
            log: Log {
                schema: 1,
                duration_ms: u32::from(seconds) * 1000,
                events: Vec::with_capacity(MAX_EVENTS),
            },
            failed: false,
        })
    }

    pub fn receive(&mut self, at_ms: u64, msg: &[u8]) {
        if self.failed || at_ms >= u64::from(self.log.duration_ms) {
            return;
        }
        let at_ms = at_ms as u32;
        let channel = |status: u8| (status & 15) + 1;
        let event = match *msg {
            [s @ 0xc0..=0xcf, program] if program < 128 => Event::ProgramChange {
                at_ms,
                channel: channel(s),
                program,
            },
            [s @ 0xb0..=0xbf, controller, value] if controller < 128 && value < 128 => {
                Event::ControlChange {
                    at_ms,
                    channel: channel(s),
                    controller,
                    value,
                }
            }
            [0xb0..=0xcf, ..] | [] => {
                self.failed = true;
                return;
            }
            _ => return,
        };
        if self.log.len() == MAX_EVENTS {
            self.failed = true;
        } else {
            self.log.events.push(event);
        }
    }

    pub fn finish(self) -> Result<Log> {
        ensure!(
            !self.failed,
            "MIDI monitor overflow or malformed event. Discard this window"
        );
        Log::parse(&serde_json::to_vec(&self.log)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keeps_only_in_window_pc_and_cc_without_channel_or_program_offset_errors() {
        let mut r = Recorder::new(1).unwrap();
        for msg in [
            &[0x90, 60, 95][..],
            &[0xf0, 0x7e, 0xf7],
            &[0xf8],
            &[0xd0, 22],
        ] {
            r.receive(0, msg)
        }
        r.receive(10, &[0xcf, 0]);
        r.receive(999, &[0xb0, 127, 42]);
        r.receive(1000, &[0xc1, 24]);
        assert_eq!(
            json!(r.finish().unwrap()),
            json!({"schema":1,"duration_ms":1000,"events":[
                {"kind":"program_change","at_ms":10,"channel":16,"program":0},
                {"kind":"control_change","at_ms":999,"channel":1,"controller":127,"value":42}
            ]})
        );
        assert!(Recorder::new(1).unwrap().finish().unwrap().is_empty());
    }

    #[test]
    fn counts_repeats_per_channel_and_keeps_bank_and_zero_messages_distinct() {
        let mut recorder = Recorder::new(3).unwrap();
        for (at, message) in [
            &[0xc0, 0][..],
            &[0xc1, 0],
            &[0xc0, 2],
            &[0xc0, 0],
            &[0xb1, 32, 1],
            &[0xb0, 14, 42],
        ]
        .into_iter()
        .enumerate()
        {
            recorder.receive(at as u64, message);
        }
        let a = recorder.finish().unwrap().activity();
        assert_eq!(a.channels[&1].repeated_program_values, 1);
        assert_eq!(a.channels[&2].repeated_program_values, 0);
        assert_eq!(
            a.compare(1, 0),
            json!({"status":"multiple_program_values",
            "matching_pc_count":2,"other_pc_count":1,"last_pc_matches":true,
            "other_channel_events":2,"channel_control_changes":1,"channel_bank_select":false})
        );
        assert_eq!(a.compare(2, 0)["status"], "bank_select_observed");
        assert_eq!(a.compare(3, 0)["status"], "no_pc_on_channel");
        assert_eq!(a.compare(3, 0)["last_pc_matches"], json!(null));
        let empty = Recorder::new(1).unwrap().finish().unwrap().activity();
        assert_eq!(empty.compare(1, 0)["status"], "no_pc_or_cc");
        assert_eq!(empty.compare(1, 0)["last_pc_matches"], json!(null));
    }

    #[test]
    fn bad_or_excess_data_invalidates_the_whole_window() {
        for msg in [&[0xb0, 12][..], &[0xc1, 128], &[0xc0, 1, 0]] {
            let mut r = Recorder::new(2).unwrap();
            r.receive(0, &[0xc0, 5]);
            r.receive(1, msg);
            assert!(r.finish().is_err());
        }
        let mut r = Recorder::new(2).unwrap();
        for i in 0..=MAX_EVENTS {
            r.receive(i as u64, &[0xb0, 10, 64]);
        }
        assert!(r.finish().is_err());
        let mut r = Recorder::new(1).unwrap();
        r.receive(50, &[0xc1, 4]);
        r.receive(20, &[0xc1, 5]);
        assert!(r.finish().is_err());
        for (channel, program, time) in [(0, 2, 9), (17, 2, 9), (12, 128, 9), (12, 1, 1000)] {
            let log = json!({"schema":1,"duration_ms":1000,"events":[{"kind":"program_change","at_ms":time,"channel":channel,"program":program}]});
            assert!(Log::parse(&serde_json::to_vec(&log).unwrap()).is_err());
        }
    }
}
