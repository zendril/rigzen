//! Windows only. Resolve registry metadata without probing ASIO devices.
//! Bind exactly one driver by ID only after the user confirms each pass.
use super::exchange::{CHANNELS, Exchange, Progress};
use anyhow::{Context, Result, bail, ensure};
use cpal::{
    BufferSize, Device, DeviceId, DuplexStreamConfig, FromSample, HostId, SampleFormat,
    SizedSample,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use rigzen_core::audio::{RATE, Signal};
use rigzen_core::qc::wire::Watchdog;
use std::{
    sync::{Arc, atomic::Ordering},
    thread,
    time::{Duration, Instant},
};

pub(super) struct Driver {
    pub name: String,
    id: DeviceId,
}

fn eligible(name: &str) -> bool {
    if name.chars().any(char::is_control) {
        return false;
    }
    let key = name
        .to_ascii_lowercase()
        .replace(|c: char| !c.is_ascii_alphanumeric(), "");
    let key = key.strip_prefix("asio").unwrap_or(&key);
    // The full-size v5.74 driver registers as "NeuralDSP Quad Cortex".
    let model = key.strip_prefix("neuraldsp").unwrap_or(key);
    matches!(
        model,
        "quadcortex"
            | "quadcortexasio"
            | "quadcortexasiodriver"
            | "quadcortexusbaudio"
            | "quadcortexusbasiodriver"
    )
}

pub(super) fn drivers() -> Result<Vec<Driver>> {
    rigzen_core::device_profile::require_live()?;
    let installed = azo::driver::Metadata::enumerate()
        .context("cannot read installed ASIO drivers. Install the Neural DSP Quad Cortex driver")?;
    Ok(installed
        .into_iter()
        .filter_map(|metadata| {
            let name = metadata.description.to_string_lossy();
            eligible(&name).then(|| Driver {
                name,
                id: DeviceId::new(HostId::AsioNew, format!("{:?}", metadata.clsid)),
            })
        })
        .collect())
}

pub(super) fn select(requested: Option<&str>) -> Result<Driver> {
    let mut choices = drivers()?
        .into_iter()
        .filter(|d| requested.is_none_or(|s| d.name == s));
    let driver = choices
        .next()
        .context("no matching Quad Cortex ASIO driver. Check 'rigzen audio drivers' and the Quad Cortex Windows installer at https://neuraldsp.com/downloads")?;
    ensure!(
        choices.next().is_none(),
        "ambiguous QC driver. Use --device with one exact name from rigzen audio drivers"
    );
    Ok(driver)
}

impl Driver {
    pub fn capture(&self, signal: &Signal) -> Result<Vec<u8>> {
        self.capture_guarded(signal, None)
    }

    pub fn capture_guarded(
        &self,
        signal: &Signal,
        guard: Option<Arc<Watchdog>>,
    ) -> Result<Vec<u8>> {
        ensure!(
            guard.as_ref().is_none_or(|w| w.valid()),
            "QC check expired before opening ASIO"
        );
        // Never fall back to a default device or iterate over open drivers.
        rigzen_core::device_profile::require_live()?;
        let host = cpal::host_from_id(HostId::AsioNew)?;
        let device = host
            .device_by_id(&self.id)
            .context("cannot open selected ASIO driver")?;
        let input = device.default_input_config()?;
        let output = device.default_output_config()?;
        ensure!(
            device.id()? == self.id
                && [input, output].iter().all(|cfg| {
                    cfg.channels() as usize == CHANNELS && cfg.sample_rate() as usize == RATE
                })
                && input.sample_format() == output.sample_format(),
            "expected the QC 8-in/8-out 48 kHz ASIO driver"
        );
        match input.sample_format() {
            SampleFormat::I16 => record::<i16>(&device, signal, guard),
            SampleFormat::I24 => record::<cpal::I24>(&device, signal, guard),
            SampleFormat::I32 => record::<i32>(&device, signal, guard),
            SampleFormat::F32 => record::<f32>(&device, signal, guard),
            _ => bail!("unsupported QC sample format"),
        }
    }
}

fn record<T>(device: &Device, signal: &Signal, guard: Option<Arc<Watchdog>>) -> Result<Vec<u8>>
where
    T: SizedSample + FromSample<f32>,
    f32: FromSample<T>,
{
    let config = DuplexStreamConfig {
        input_channels: CHANNELS as u16,
        output_channels: CHANNELS as u16,
        sample_rate: RATE as u32,
        buffer_size: BufferSize::Default,
    };
    let progress = Arc::new(Progress::default());
    let mut io = Exchange::new(signal.samples(), progress.clone());
    let errors = progress.clone();
    let callback_guard = guard.clone();
    let callback_status = progress.clone();
    let stream = device.build_duplex_stream::<T, T, _, _>(
        config,
        move |input, output, _| {
            if callback_guard.as_ref().is_some_and(|watch| !watch.valid()) {
                output.fill(T::from_sample(0.0_f32));
                let _ = callback_status
                    .failure
                    .set("QC guard lost or cancelled. Send stopped");
                return;
            }
            io.process(input, output, |x| x.to_sample::<f32>(), T::from_sample);
        },
        move |_| {
            let _ = errors
                .failure
                .set("ASIO stream error. Check the driver and routing");
        },
        Some(Duration::from_secs(2)),
    )?;
    ensure!(
        guard.as_ref().is_none_or(|watch| watch.valid()),
        "QC guard lost during ASIO preparation"
    );
    stream.start()?;
    let start = Instant::now();
    let seconds = signal.samples().len() as f64 / RATE as f64;
    while progress.failure.get().is_none() && progress.complete.get().is_none() {
        if guard.as_ref().is_some_and(|watch| !watch.valid()) {
            let _ = progress.failure.set("QC guard lost or cancelled");
            break;
        }
        if start.elapsed().as_secs_f64() > seconds + 5.0 {
            let _ = progress.failure.set("ASIO stream timed out");
            break;
        }
        thread::sleep(Duration::from_millis(200));
        let frames = progress.frames.load(Ordering::Relaxed);
        let [send, left, right] = progress.peaks.each_ref().map(|v| {
            let peak = f32::from_bits(v.swap(0, Ordering::Relaxed));
            if peak > 0.0 {
                format!("{:6.1}", 20.0 * peak.log10())
            } else {
                "    --".into()
            }
        });
        eprint!(
            "\r{:4.1}/{seconds:.1} s   USB 5 {send}   7/L {left}   8/R {right}   dBFS   ",
            frames as f64 / RATE as f64,
        );
    }
    let stopped = stream.stop(Some(Duration::from_secs(1)));
    drop(stream);
    eprintln!();
    if let Some(failure) = progress.failure.get() {
        bail!("{failure}");
    }
    stopped?;
    signal.stereo_wav(progress.complete.get().context("incomplete return")?)
}

#[cfg(test)]
mod tests {
    use super::eligible;

    #[test]
    fn no_default_or_generic_aggregate_driver() {
        for name in [
            "Default",
            "Speakers",
            "ASIO4ALL",
            "Realtek ASIO",
            "Other Quad Cortex",
            "Neural DSP Nano Cortex",
            "NeuralDSP USB Audio Device",
            "NeuralDSP Quad Cortex Mini",
            "Quad Cortex Aggregate",
            "ASIO Neural DSP",
            "Quad Cortex\n",
        ] {
            assert!(!eligible(name));
        }
        for name in [
            "NeuralDSP Quad Cortex",
            "Quad Cortex ASIO Driver",
            "ASIO Neural DSP Quad Cortex",
        ] {
            assert!(eligible(name));
        }
    }
}
