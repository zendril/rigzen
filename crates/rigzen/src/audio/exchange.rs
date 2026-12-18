//! One bounded, full-duplex pass. The callback never monitors the return,
//! changes gain, reads a file, logs, or allocates a new audio buffer.
use rigzen_core::audio::{RETURN_CHANNELS, SEND_CHANNEL};
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicU32, AtomicUsize, Ordering},
};

pub(super) const CHANNELS: usize = 8;
const MAIN_LIMIT: f32 = 0.005623413; // -45 dBFS

#[derive(Default)]
pub(super) struct Progress {
    pub frames: AtomicUsize,
    pub peaks: [AtomicU32; 3], // send, left return, right return
    pub failure: OnceLock<&'static str>,
    pub complete: OnceLock<Vec<f32>>,
}

pub(super) struct Exchange {
    playback: Vec<f32>,
    capture: Vec<f32>,
    progress: Arc<Progress>,
}

impl Exchange {
    pub fn new(samples: &[f32], progress: Arc<Progress>) -> Self {
        Self {
            playback: samples.to_vec(),
            capture: Vec::with_capacity(samples.len() * 2),
            progress,
        }
    }

    pub fn process<T: Copy>(
        &mut self,
        input: &[T],
        output: &mut [T],
        decode: impl Fn(T) -> f32,
        encode: impl Fn(f32) -> T,
    ) {
        let zero = encode(0.0);
        output.fill(zero);
        let state = &self.progress;
        if state.failure.get().is_some() || state.complete.get().is_some() {
            return;
        }
        if input.is_empty() || !input.len().is_multiple_of(CHANNELS) || input.len() != output.len()
        {
            let _ = state.failure.set("unexpected duplex buffer layout");
            return;
        }
        let cursor = self.capture.len() / 2;
        let mut peaks = [0.0_f32; 3];
        for frame in input
            .as_chunks::<CHANNELS>()
            .0
            .iter()
            .take(self.playback.len() - cursor)
        {
            // Check both pairs because the QC can swap dry and wet USB inputs.
            // This tripwire cannot establish that physical monitors are isolated.
            if frame[..4].iter().any(|&x| {
                let v = decode(x);
                !v.is_finite() || v.abs() >= MAIN_LIMIT
            }) {
                let _ = state.failure.set("signal on USB 1-4. Check speaker routing and quiet the analog inputs before trying again");
                return;
            }
            for (side, channel) in RETURN_CHANNELS.into_iter().enumerate() {
                let sample = decode(frame[channel - 1]);
                if !sample.is_finite() || sample.abs() > 1.0 {
                    let _ = state.failure.set("invalid stereo return sample");
                    return;
                }
                peaks[side + 1] = peaks[side + 1].max(sample.abs());
                self.capture.push(sample);
            }
        }
        // Only write a stimulus once this entire input buffer checks out.
        for (frame, &x) in output
            .as_chunks_mut::<CHANNELS>()
            .0
            .iter_mut()
            .zip(&self.playback[cursor..])
        {
            peaks[0] = peaks[0].max(x.abs());
            frame[SEND_CHANNEL - 1] = encode(x);
        }
        // Non-negative finite IEEE-754 floats sort in the same order as u32.
        for (meter, peak) in state.peaks.iter().zip(peaks) {
            meter.fetch_max(peak.to_bits(), Ordering::Relaxed);
        }
        let frames = self.capture.len() / 2;
        state.frames.store(frames, Ordering::Relaxed);
        if frames == self.playback.len() {
            let _ = state.complete.set(std::mem::take(&mut self.capture));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_send_only_on_five_stereo_return_only_from_seven_eight() {
        let state = Arc::new(Progress::default());
        let mut io = Exchange::new(&[0.125, -0.25, 0.0], state.clone());
        let frame = [0., 0., 0., 0., 0.9, 0.7, 0.3, -0.4];
        let mut output = [1.0; 16];
        for pair in [[0.125, -0.25], [0., 0.], [0., 0.]] {
            output.fill(1.);
            io.process(&frame.repeat(2), &mut output, |x| x, |x| x);
            for (chunk, value) in output.as_chunks::<8>().0.iter().zip(pair) {
                assert_eq!(*chunk, [0., 0., 0., 0., value, 0., 0., 0.]);
            }
        }
        assert_eq!(*state.complete.get().unwrap(), [0.3, -0.4].repeat(3));
        assert_eq!(state.frames.load(Ordering::Relaxed), 3);
        let levels = state
            .peaks
            .each_ref()
            .map(|v| f32::from_bits(v.load(Ordering::Relaxed)));
        assert_eq!(levels, [0.25, 0.3, 0.4]);
        assert!(state.failure.get().is_none());
    }

    #[test]
    fn delayed_integer_duplex_pass_preserves_stereo_and_padding() {
        use rigzen_core::audio::{Signal, demo_reference};
        let signal = Signal::prepare(&demo_reference(), 12).unwrap();
        let progress = Arc::new(Progress::default());
        let mut io = Exchange::new(signal.samples(), progress.clone());
        // One callback of latency. The right side is 6 dB below the left.
        let mut input = [0i16; 256 * CHANNELS];
        for block in signal.samples().chunks(256) {
            let mut output = [i16::MAX; 256 * CHANNELS];
            io.process(
                &input,
                &mut output,
                |v| f32::from(v) / 32768.,
                |x| (x * 32768.) as i16,
            );
            for (index, frame) in output.as_chunks::<CHANNELS>().0.iter().enumerate() {
                let sample = (block.get(index).copied().unwrap_or_default() * 32768.) as i16;
                assert_eq!(*frame, [0, 0, 0, 0, sample, 0, 0, 0]);
                input[CHANNELS * index + 6] = frame[4];
                input[CHANNELS * index + 7] = frame[4] / 2;
            }
        }
        assert!(progress.failure.get().is_none());
        let wav = signal.stereo_wav(progress.complete.get().unwrap()).unwrap();
        let measurement = signal.measure(&wav).unwrap();
        let levels = measurement.levels();
        assert!(levels.warnings.is_empty());
        let loss = levels.left_rms_dbfs.unwrap() - levels.right_rms_dbfs.unwrap();
        assert!((loss - 6.02).abs() < 0.02);
        assert!(levels.before_rms_dbfs.is_none() && levels.tail_rms_dbfs.is_none());
    }

    #[test]
    fn malformed_or_misrouted_buffers_silence_the_whole_block_and_latch_off() {
        for (index, value) in [
            (0, 0.1),
            (1, -0.01),
            (2, 0.5),
            (3, -0.1),
            (6, f32::NAN),
            (7, 1.1),
            (8, 0.),
        ] {
            let state = Arc::new(Progress::default());
            let mut io = Exchange::new(&[0.1; 3], state.clone());
            let mut data = vec![0.0; 16];
            if index == 8 {
                data.pop();
            } else {
                data[8 + index] = value;
            }
            for input in [data, vec![0.0; 16]] {
                let mut output = [1.0; 16];
                io.process(&input, &mut output, |x| x, |x| x);
                assert_eq!(output, [0.0; 16]);
                assert!(state.failure.get().is_some());
                assert!(state.complete.get().is_none());
            }
        }
    }
}
