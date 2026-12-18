//! Offline reamp preparation, measurement and comparison. No audio device access.
mod meter;
#[cfg(test)]
mod tests;
mod wave;
pub use meter::Levels;

use crate::digest;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const RATE: usize = 48_000;
pub const MAX_WAV_BYTES: usize = 25 * 1024 * 1024;
const LEAD: usize = RATE;
const TAIL: usize = 3 * RATE;
pub const SEND_CHANNEL: usize = 5;
pub const RETURN_CHANNELS: [usize; 2] = [7, 8];
pub const MAX_PASSES: usize = 8;
const CEILING_DBTP: f64 = -3.0;

pub fn validate_labels(labels: &[String]) -> Result<()> {
    ensure!(
        (2..=MAX_PASSES).contains(&labels.len()),
        "provide 2 to 8 pass labels"
    );
    let mut seen = BTreeSet::new();
    for label in labels {
        ensure!(
            (1..=64).contains(&label.len())
                && label.trim() == label
                && !label.chars().any(char::is_control)
                && seen.insert(label.to_lowercase()),
            "use distinct, nonempty pass labels of up to 64 bytes without control characters or surrounding spaces"
        );
    }
    Ok(())
}

#[derive(Debug, Serialize)]
pub struct Plan {
    pub sample_rate_hz: usize,
    pub source_frames: usize,
    pub total_frames: usize,
    pub lead_frames: usize,
    pub tail_frames: usize,
    pub playback_channel: usize,
    pub return_channels: [usize; 2],
    pub attenuation_db: u8,
    pub reference_sha256: String,
    pub send_wav_sha256: String,
    pub source_lufs: f64,
    pub source_sections_lufs: Vec<Option<f64>>,
    pub send_peak_dbfs: f64,
}

/// Prepared once. Every pass plays these same mono samples, never the capture buffers.
pub struct Signal {
    samples: Vec<f32>,
    plan: Plan,
}

impl Signal {
    pub fn prepare(wav: &[u8], attenuation_db: u8) -> Result<Self> {
        ensure!(attenuation_db <= 48, "attenuation must be 0 through 48 dB");
        let mut samples = wave::decode(wav, 1)?;
        let n = samples.len();
        ensure!(
            (3 * RATE..=60 * RATE).contains(&n),
            "expected 3 to 60 seconds of mono DI"
        );
        let source_lufs = meter::loudness(&samples, 1)?
            .ok_or_else(|| anyhow::anyhow!("silent or unusable DI"))?;
        let source_sections_lufs = meter::sections(&samples, 1)?;
        let gain = 10f64.powf(-f64::from(attenuation_db) / 20.0) as f32;
        // Only taper the first and last 5 ms. Never normalize individual sections.
        let fade = RATE / 200;
        for (i, x) in samples.iter_mut().enumerate() {
            *x *= gain * (i.min(n - i - 1).min(fade) as f32 / fade as f32);
        }
        let peak = samples.iter().fold(0.0_f32, |a, b| a.max(b.abs()));
        let send_peak_dbfs = meter::db(peak.into()).unwrap_or(f64::NEG_INFINITY);
        ensure!(
            send_peak_dbfs <= -6.0,
            "send peak exceeds -6 dBFS, increase --attenuation-db"
        );
        ensure!(
            send_peak_dbfs >= -60.0,
            "signal after attenuation is too quiet"
        );
        samples.resize(n + LEAD + TAIL, 0.0);
        samples.copy_within(..n, LEAD);
        samples[..LEAD].fill(0.0);
        let plan = Plan {
            sample_rate_hz: RATE,
            source_frames: n,
            total_frames: samples.len(),
            lead_frames: LEAD,
            tail_frames: TAIL,
            playback_channel: SEND_CHANNEL,
            return_channels: RETURN_CHANNELS,
            attenuation_db,
            reference_sha256: digest(wav),
            send_wav_sha256: digest(&wave::encode(&samples, 1)),
            source_lufs,
            source_sections_lufs,
            send_peak_dbfs,
        };
        Ok(Self { samples, plan })
    }

    pub fn plan(&self) -> &Plan {
        &self.plan
    }
    pub fn samples(&self) -> &[f32] {
        &self.samples
    }
    pub fn send_wav(&self) -> Vec<u8> {
        wave::encode(&self.samples, 1)
    }

    pub fn stereo_wav(&self, samples: &[f32]) -> Result<Vec<u8>> {
        ensure!(
            samples.len() == 2 * self.samples.len()
                && samples.iter().all(|x| x.is_finite() && x.abs() <= 1.0),
            "invalid or incomplete stereo capture"
        );
        Ok(wave::encode(samples, 2))
    }

    pub fn measure(&self, wav: &[u8]) -> Result<Measurement> {
        let stereo = wave::decode(wav, 2)?;
        ensure!(
            stereo.len() == self.samples.len() * 2,
            "stereo return must span the entire send WAV including lead and tail ({} frames)",
            self.samples.len()
        );
        Ok(Measurement {
            send_sha256: self.plan.send_wav_sha256.clone(),
            return_sha256: digest(wav),
            levels: meter::measure(&stereo, &self.plan.source_sections_lufs)?,
        })
    }
}

/// A synthetic test tone for exercising the entire offline path.
pub fn demo_reference() -> Vec<u8> {
    let samples = (0..RATE * 3)
        .map(|i| 0.25 * (std::f32::consts::TAU * (i % 48) as f32 / 48.0).sin())
        .collect::<Vec<_>>();
    wave::encode(&samples, 1)
}

pub struct Measurement {
    send_sha256: String,
    return_sha256: String,
    levels: Levels,
}

impl Measurement {
    pub fn levels(&self) -> &Levels {
        &self.levels
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    QcUsb,
    Imported,
    Synthetic,
}

#[derive(Serialize, Debug)]
pub struct Pass {
    pub label: String,
    pub return_sha256: String,
    #[serde(flatten)]
    pub levels: Levels,
    pub suggested_trim_db: Option<f64>,
}

#[derive(Serialize, Debug)]
pub struct Difference {
    pub from: String,
    pub to: String,
    pub change_lu: Option<f64>,
    pub change_peak_db: Option<f64>,
    pub sections_change_lu: Vec<Option<f64>>,
}

#[derive(Serialize, Debug)]
pub struct Comparison {
    pub format: &'static str,
    pub version: u8,
    pub origin: Origin,
    pub labels_verified_on_device: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sweep: Option<Box<crate::qc::sweep::audit::Audit>>,
    pub signal: Plan,
    pub passes: Vec<Pass>,
    pub differences: Vec<Difference>,
    pub target_lufs: Option<f64>,
    pub ceiling_dbtp: f64,
    pub trim_blockers: Vec<&'static str>,
}

impl Comparison {
    pub fn summary(&self) -> serde_json::Value {
        use serde_json::json;
        let passes = self
            .passes
            .iter()
            .map(|p| {
                json!({
                    "label":p.label, "integrated_lufs":p.levels.integrated_lufs,
                    "true_peak_dbtp":p.levels.true_peak_dbtp, "warnings":p.levels.warnings,
                    "suggested_trim_db":p.suggested_trim_db,
                })
            })
            .collect::<Vec<_>>();
        let mut summary = json!({
            "origin":self.origin, "labels_verified_on_device":self.labels_verified_on_device,
            "passes":passes, "differences":self.differences,
            "target_lufs":self.target_lufs, "trim_blockers":self.trim_blockers,
        });
        if let Some(sweep) = &self.sweep {
            summary["sweep"] = json!(sweep);
        }
        summary
    }
}

fn delta(from: Option<f64>, to: Option<f64>) -> Option<f64> {
    from.zip(to).map(|(a, b)| b - a)
}

/// Compare verified, equal-length passes on a common stimulus. Differences
/// remain useful for fault isolation even when a level match is inadvisable.
pub fn compare(
    signal: Signal,
    origin: Origin,
    takes: Vec<(String, Measurement)>,
) -> Result<Comparison> {
    validate_labels(&takes.iter().map(|t| t.0.clone()).collect::<Vec<_>>())?;
    ensure!(
        takes
            .iter()
            .all(|(_, m)| m.send_sha256 == signal.plan.send_wav_sha256),
        "measurements must share the exact same send signal"
    );
    let mut passes = takes
        .into_iter()
        .map(|(label, m)| Pass {
            label,
            return_sha256: m.return_sha256,
            levels: m.levels,
            suggested_trim_db: None,
        })
        .collect::<Vec<_>>();
    let mut differences = Vec::new();
    for (i, a) in passes.iter().enumerate() {
        for b in &passes[i + 1..] {
            let x = &a.levels;
            let y = &b.levels;
            differences.push(Difference {
                from: a.label.clone(),
                to: b.label.clone(),
                change_lu: delta(x.integrated_lufs, y.integrated_lufs),
                change_peak_db: delta(x.true_peak_dbtp, y.true_peak_dbtp),
                sections_change_lu: x
                    .sections_lufs
                    .iter()
                    .zip(&y.sections_lufs)
                    .map(|(&u, &v)| delta(u, v))
                    .collect(),
            });
        }
    }
    let mut trim_blockers = Vec::new();
    if passes.iter().any(|p| !p.levels.warnings.is_empty()) {
        trim_blockers.push("review_return_warnings");
    }
    if differences
        .iter()
        .any(|d| d.change_lu.is_some_and(|v| v.abs() > 12.0))
    {
        trim_blockers.push("large_difference_check_routing_and_loop_before_matching");
    }
    // Pick the highest common level that needs only cuts and leaves headroom
    // for every measured transient. Never compensate a missing return with gain.
    let target_lufs = if trim_blockers.is_empty() {
        passes
            .iter()
            .filter_map(|p| {
                let levels = &p.levels;
                Some(levels.integrated_lufs? - (levels.true_peak_dbtp? - CEILING_DBTP).max(0.0))
            })
            .reduce(f64::min)
    } else {
        None
    };
    for p in &mut passes {
        p.suggested_trim_db = delta(p.levels.integrated_lufs, target_lufs);
    }
    Ok(Comparison {
        format: "rigzen.audio-comparison",
        version: 1,
        origin,
        labels_verified_on_device: false,
        sweep: None,
        signal: signal.plan,
        passes,
        differences,
        target_lufs,
        ceiling_dbtp: CEILING_DBTP,
        trim_blockers,
    })
}
