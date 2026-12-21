//! Compare what the QC's level meters showed while the player performed.
//! These are estimates from meter updates, not samples of the audio waveform.
use super::wire::{self, Transport};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[cfg(test)]
mod tests;

const FORMAT: &str = "rigzen.qc.meter";
const MIN_READINGS: usize = 4;
pub(super) const MAX_REPORTS: usize = crate::MAX_INPUT_BYTES / 129;
const INPUT_TOLERANCE_DB: f64 = 1.0;

pub fn validate_seconds(seconds: u32) -> Result<()> {
    ensure!(
        (1..=30).contains(&seconds),
        "choose a QC meter window of 1 to 30 seconds"
    );
    Ok(())
}

/// Capture one bounded window on the current selection. This never selects a
/// preset, plays or records audio, changes a setting or saves a preset.
pub fn measure<T: Transport>(device: &mut T, seconds: u32) -> Result<Take> {
    measure_with(device, seconds, |_| {})
}

/// The callback runs on the reader. Return promptly to preserve the heartbeat.
/// None announces the start. Each subsequent frame gives estimated dB for
/// input 1, grid 1/2, grid 3/4, XLR 1/2, out 3/4 and headphones, respectively.
/// An absent channel or reading at the meter floor has no numeric estimate.
pub fn measure_with<T: Transport>(
    device: &mut T,
    seconds: u32,
    update: impl FnMut(Option<&[Option<f64>; 6]>),
) -> Result<Take> {
    validate_seconds(seconds)?;
    wire::read_meter(device, seconds, update)
}

/// One stable working selection. A clean flag is not evidence of a saved sound.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Take {
    pub format: String,
    pub version: u8,
    pub firmware: String,
    pub seconds: u32,
    /// Zero-based position within the current setlist.
    pub position: u32,
    pub preset: String,
    pub scene: char,
    pub dirty: bool,
    pub frames: usize,
    pub status: String,
    pub input_signal: bool,
    pub output_signal: bool,
    pub taps: Taps,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Taps {
    pub input1: Level,
    pub grid12: Level,
    pub grid34: Level,
    pub out12: Level,
    pub out34: Level,
    pub headphones: Level,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Level {
    /// Present readings including those at the meter floor.
    pub readings: usize,
    pub peak_db: Option<f64>,
    pub median_db: Option<f64>,
}

impl Level {
    fn validate(&self, frames: usize) -> Result<()> {
        let good = |v: f64| v > -40.0 && v <= 0.0;
        ensure!(
            self.readings <= frames
                && self.peak_db.is_none_or(|v| self.readings > 0 && good(v))
                && self
                    .median_db
                    .is_none_or(|v| good(v) && self.peak_db.is_some_and(|p| v <= p))
                && (self.readings != 1 || self.peak_db == self.median_db),
            "invalid QC meter readings"
        );
        Ok(())
    }

    fn usable(&self) -> bool {
        self.readings >= MIN_READINGS && self.peak_db.is_some()
    }
}

impl Taps {
    fn ordered(&self) -> [&Level; 6] {
        [
            &self.input1,
            &self.grid12,
            &self.grid34,
            &self.out12,
            &self.out34,
            &self.headphones,
        ]
    }

    fn signals(&self, frames: usize) -> (bool, bool, &'static str) {
        let taps = self.ordered();
        let input = self.input1.peak_db.is_some();
        let output = taps[1..].iter().any(|t| t.peak_db.is_some());
        let status = if frames == 0 {
            "no_frames"
        } else if taps.iter().any(|t| t.peak_db.is_some_and(|v| v >= 0.0)) {
            "full_scale"
        } else if frames < MIN_READINGS {
            "too_few_frames"
        } else if !input {
            "no_input"
        } else if !output {
            "no_output"
        } else if !self.input1.usable() || !taps[1..].iter().any(|t| t.usable()) {
            "too_few_frames"
        } else {
            "ok"
        };
        (input, output, status)
    }
}

impl Take {
    /// Recheck values and derived flags before using a private report offline.
    pub fn validate(&self) -> Result<()> {
        validate_seconds(self.seconds)?;
        ensure!(
            self.format == FORMAT
                && self.version == 1
                && self.firmware == crate::firmware::COROS
                && self.position < 256
                && ('A'..='H').contains(&self.scene)
                && self.preset.len() <= 1024
                && !self.preset.chars().any(char::is_control)
                && self.frames <= MAX_REPORTS,
            "invalid QC meter report"
        );
        for tap in self.taps.ordered() {
            tap.validate(self.frames)?;
        }
        ensure!(
            self.taps.signals(self.frames)
                == (self.input_signal, self.output_signal, self.status.as_str()),
            "inconsistent QC meter signal flags"
        );
        Ok(())
    }
}

/// Candidate minus reference. Suppress absent and floor-censored readings.
/// The input check is a prompt to play again, never an automatic correction.
pub fn compare(reference: &Take, candidate: &Take) -> Result<Value> {
    for take in [reference, candidate] {
        take.validate()?;
        ensure!(
            take.status == "ok",
            "QC meter take is unsuitable for comparison ({})",
            take.status
        );
    }
    ensure!(
        reference.seconds == candidate.seconds,
        "use equal QC meter windows"
    );
    let a = reference.taps.ordered();
    let b = candidate.taps.ordered();
    ensure!(
        (1..6).any(|i| a[i].usable() && b[i].usable()),
        "no shared QC output meter has enough signal to compare"
    );
    let mut taps = serde_json::Map::new();
    let names = ["input1", "grid12", "grid34", "out12", "out34", "headphones"];
    let round = |db: f64| (db * 10.0).round() / 10.0;
    for ((name, x), y) in names.into_iter().zip(a).zip(b) {
        let delta = |r: Option<f64>, c: Option<f64>| {
            if !x.usable() || !y.usable() {
                return None;
            }
            Some(round(c? - r?))
        };
        taps.insert(
            name.into(),
            json!({
                "peak_delta_db": delta(x.peak_db, y.peak_db),
                "median_delta_db": delta(x.median_db, y.median_db)
            }),
        );
    }
    let (Some(first), Some(second)) = (a[0].peak_db, b[0].peak_db) else {
        anyhow::bail!("missing QC input signal");
    };
    let attack = round(second - first);
    let mismatch = attack.abs() > INPUT_TOLERANCE_DB;
    Ok(json!({
        "format":"rigzen.qc.meter-comparison","version":1,
        "reference":reference,"candidate":candidate,
        "input_peak_delta_db":attack,"input_peak_mismatch":mismatch,
        "input_peak_tolerance_db":INPUT_TOLERANCE_DB,
        "guidance": if mismatch {
            "Input peaks differ by more than 1 dB. Repeat with the same guitar volume, pickup and attack before judging the output."
        } else {
            "Compare the same output tap. Positive values mean the candidate metered higher. These estimates do not measure perceived loudness."
        },
        "taps":taps
    }))
}

// The reported value is already logarithmic. Zero includes everything at
// or below the display floor. Overrange taps are reported at full scale.
fn db(level: f64) -> Option<f64> {
    let estimate = (level.min(1.0) - 1.0) * 40.0;
    (estimate > -40.0).then_some(estimate)
}

#[derive(Default)]
pub(super) struct Samples {
    frames: usize,
    readings: [Vec<f32>; 6],
}

impl Samples {
    pub(super) fn push(&mut self, channels: [[Option<f32>; 2]; 6]) -> Result<[Option<f64>; 6]> {
        // The supported display range extends to +12 dB (1 + 12/40).
        // Validate both sides before choosing the louder one.
        ensure!(
            channels
                .iter()
                .flatten()
                .flatten()
                .all(|v| (0.0..=1.3).contains(v)),
            "invalid QC meter value"
        );
        let mut current = [None; 6];
        for (i, pair) in channels.into_iter().enumerate() {
            if let Some(louder) = pair.into_iter().flatten().reduce(f32::max) {
                self.readings[i].push(louder.min(1.0));
                current[i] = db(f64::from(louder));
            }
        }
        self.frames += 1;
        Ok(current)
    }

    pub(super) fn finish(
        self,
        seconds: u32,
        position: u32,
        preset: String,
        scene: char,
        dirty: bool,
    ) -> Result<Take> {
        let [input1, grid12, grid34, out12, out34, headphones] = self.readings.map(|mut values| {
            values.sort_unstable_by(f32::total_cmp);
            let n = values.len();
            // If either middle value is censored, their mean is unknown.
            let median_db = if n > 0 && values[(n - 1) / 2] > 0.0 {
                db((f64::from(values[(n - 1) / 2]) + f64::from(values[n / 2])) / 2.0)
            } else {
                None
            };
            Level {
                readings: n,
                peak_db: values.last().and_then(|v| db(f64::from(*v))),
                median_db,
            }
        });
        let taps = Taps {
            input1,
            grid12,
            grid34,
            out12,
            out34,
            headphones,
        };
        let (input_signal, output_signal, status) = taps.signals(self.frames);
        let take = Take {
            format: FORMAT.into(),
            version: 1,
            firmware: crate::firmware::COROS.into(),
            seconds,
            position,
            preset,
            scene,
            dirty,
            frames: self.frames,
            status: status.into(),
            input_signal,
            output_signal,
            taps,
        };
        take.validate()?;
        Ok(take)
    }
}
