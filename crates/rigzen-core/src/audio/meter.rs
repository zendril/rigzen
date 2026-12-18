use super::{LEAD, RATE, TAIL};
use anyhow::Result;
use ebur128::{EbuR128, Mode};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct Levels {
    pub integrated_lufs: Option<f64>,
    pub loudness_range_lu: Option<f64>,
    pub true_peak_dbtp: Option<f64>,
    pub sample_peak_dbfs: Option<f64>,
    pub rms_dbfs: Option<f64>,
    pub left_rms_dbfs: Option<f64>,
    pub right_rms_dbfs: Option<f64>,
    pub mono_loss_db: Option<f64>,
    pub before_rms_dbfs: Option<f64>,
    pub tail_rms_dbfs: Option<f64>,
    pub sections_lufs: Vec<Option<f64>>,
    pub bands_rms_dbfs: [Option<f64>; 3],
    pub warnings: Vec<&'static str>,
}

fn finite(n: f64) -> Option<f64> {
    n.is_finite().then_some(n)
}

pub(super) fn db(x: f64) -> Option<f64> {
    finite(20.0 * x.log10())
}

fn rms_db(samples: &[f32]) -> Option<f64> {
    let energy: f64 = samples.iter().map(|&x| f64::from(x).powi(2)).sum();
    db((energy / samples.len() as f64).sqrt())
}

pub(super) fn loudness(samples: &[f32], channels: u32) -> Result<Option<f64>> {
    let mut meter = EbuR128::new(channels, RATE as u32, Mode::I)?;
    meter.add_frames_f32(samples)?;
    Ok(finite(meter.loudness_global()?))
}

// Second-order Butterworth sections. The bands overlap at the cutoffs.
// These describe the returned audio, not the transfer function of a nonlinear rig.
#[derive(Clone, Copy)]
struct Filter {
    b: f64,
    sign: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Filter {
    fn new(hz: f64, high: bool) -> Self {
        let w = std::f64::consts::TAU * hz / RATE as f64;
        let alpha = w.sin() / std::f64::consts::SQRT_2;
        let sign = if high { -1.0 } else { 1.0 };
        Self {
            b: (1.0 - sign * w.cos()) / (2.0 * (1.0 + alpha)),
            sign,
            a1: -2.0 * w.cos() / (1.0 + alpha),
            a2: (1.0 - alpha) / (1.0 + alpha),
            z1: 0.0,
            z2: 0.0,
        }
    }

    fn process(&mut self, x: f64) -> f64 {
        let y = self.b * x + self.z1;
        self.z1 = self.sign * 2.0 * self.b * x - self.a1 * y + self.z2;
        self.z2 = self.b * x - self.a2 * y;
        y
    }
}

fn bands(samples: &[f32]) -> [Option<f64>; 3] {
    let mut energy = [0.0; 3];
    for channel in 0..2 {
        let mut low = Filter::new(250.0, false);
        let mut mid_hi = Filter::new(250.0, true);
        let mut mid_lo = Filter::new(2500.0, false);
        let mut high = Filter::new(2500.0, true);
        for &x in samples[channel..].iter().step_by(2) {
            let x = f64::from(x);
            energy[0] += low.process(x).powi(2);
            energy[1] += mid_lo.process(mid_hi.process(x)).powi(2);
            energy[2] += high.process(x).powi(2);
        }
    }
    energy.map(|e| db((e / samples.len() as f64).sqrt()))
}

pub(super) fn sections(samples: &[f32], channels: usize) -> Result<Vec<Option<f64>>> {
    samples
        .chunks(channels * RATE * 10)
        .map(|s| loudness(s, channels as u32))
        .collect()
}

pub(super) fn measure(samples: &[f32], reference_sections: &[Option<f64>]) -> Result<Levels> {
    // Allow 250 ms for round-trip latency. Keep most of the decay out of
    // the match, but include the entire return in the headroom check.
    let end = samples.len() - 2 * TAIL;
    let body = &samples[2 * LEAD..end + RATE / 2];
    let before = &samples[RATE / 2..2 * LEAD];
    let tail = &samples[end + RATE / 2..];
    let mut meter = EbuR128::new(2, RATE as u32, Mode::I | Mode::LRA)?;
    meter.add_frames_f32(body)?;
    let integrated_lufs = finite(meter.loudness_global()?);
    let loudness_range_lu = if integrated_lufs.is_some() && body.len() >= 2 * RATE * 6 {
        finite(meter.loudness_range()?)
    } else {
        None
    };
    // Keep the interpolator continuous across both boundaries and flush it
    // even if the last sample of the decay is the largest one.
    let mut peaks = EbuR128::new(2, RATE as u32, Mode::TRUE_PEAK)?;
    peaks.add_frames_f32(samples)?;
    peaks.add_frames_f32(&[0.0; 64])?;
    let peak = peaks.true_peak(0)?.max(peaks.true_peak(1)?);
    let sample_peak = peaks.sample_peak(0)?.max(peaks.sample_peak(1)?);
    let rms_dbfs = rms_db(body);
    let before_rms_dbfs = rms_db(before);
    let mut left = 0.0;
    let mut right = 0.0;
    let mut mono = 0.0;
    for pair in body.as_chunks::<2>().0 {
        let (l, r) = (f64::from(pair[0]), f64::from(pair[1]));
        left += l * l;
        right += r * r;
        mono += ((l + r) / 2.0).powi(2);
    }
    let channel_db = |energy: f64| db((energy * 2.0 / body.len() as f64).sqrt());
    let left_rms_dbfs = channel_db(left);
    let right_rms_dbfs = channel_db(right);
    let mono_loss_db = rms_dbfs.zip(channel_db(mono)).map(|(s, m)| s - m);
    let mut warnings = Vec::new();
    if integrated_lufs.is_none() || rms_dbfs.is_none_or(|v| v < -65.0) {
        warnings.push("no_usable_return");
    }
    if sample_peak >= 0.99996 {
        warnings.push("possible_clipping");
    } else if peak >= 1.0 {
        warnings.push("true_peak_over_full_scale");
    }
    if let Some((during, before)) = rms_dbfs.zip(before_rms_dbfs)
        && during - before < 10.0
    {
        warnings.push("low_signal_over_background");
    }
    if rms_dbfs.is_some() {
        if left_rms_dbfs
            .zip(right_rms_dbfs)
            .is_none_or(|(l, r)| (l - r).abs() > 12.0)
        {
            warnings.push("check_stereo_return");
        }
        if mono_loss_db.is_none_or(|loss| loss > 8.0) {
            warnings.push("check_mono_cancellation");
        }
    }
    let sections_lufs = sections(&samples[2 * LEAD..end], 2)?;
    if integrated_lufs.is_some()
        && reference_sections
            .iter()
            .zip(&sections_lufs)
            .any(|(di, wet)| di.is_some() && wet.is_none())
    {
        warnings.push("missing_return_section");
    }
    Ok(Levels {
        integrated_lufs,
        loudness_range_lu,
        true_peak_dbtp: db(peak),
        sample_peak_dbfs: db(sample_peak),
        rms_dbfs,
        left_rms_dbfs,
        right_rms_dbfs,
        mono_loss_db,
        before_rms_dbfs,
        tail_rms_dbfs: rms_db(tail),
        sections_lufs,
        bands_rms_dbfs: bands(body),
        warnings,
    })
}
