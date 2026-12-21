//! Meter-only QC sessions. No audio interface, routing changes or preset writes.
mod assistant;

use anyhow::{Context, Result, ensure};
use clap::Subcommand;
use rigzen_core::qc::meter::{self, Take};
use std::{
    io::{IsTerminal, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Subcommand)]
pub enum Action {
    /// Read live QC meters for a bounded interval. Never records audio.
    Read {
        /// Duration of the playing window, from 1 to 30 seconds.
        #[arg(long, default_value_t = 8)]
        seconds: u32,
        /// Save this take as a new private JSON file.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Show live estimates on stderr while playing.
        #[arg(long)]
        live: bool,
        /// Give a three-second count-in before opening the QC.
        #[arg(long)]
        count_in: bool,
    },
    /// Compare two previously captured takes offline, candidate minus reference.
    Compare {
        reference: PathBuf,
        candidate: PathBuf,
    },
    /// Start an offline meter assistant. Only --device enables live reads.
    Mcp {
        /// Allow explicit, read-only meter requests. Startup never opens the QC.
        #[arg(long)]
        device: bool,
        /// Fixed duration of every live take in this session, default 8 seconds.
        #[arg(long, requires = "device")]
        seconds: Option<u32>,
        /// Optional private reference take to load once at startup.
        #[arg(long)]
        reference: Option<PathBuf>,
        /// Optional private candidate take to load once at startup.
        #[arg(long)]
        candidate: Option<PathBuf>,
    },
}

fn load(path: &Path) -> Result<Take> {
    let take: Take =
        serde_json::from_slice(&crate::read(path)?).context("expected one QC meter take")?;
    take.validate()?;
    Ok(take)
}

type Frame = Option<[Option<f64>; 6]>;

fn show_levels(seconds: u32, samples: std::sync::mpsc::Receiver<Frame>) {
    use std::fmt::Write as _;
    let mut stderr = std::io::stderr().lock();
    let mut line = String::with_capacity(100);
    for frame in samples {
        let Some(levels) = frame else {
            let _ = writeln!(
                stderr,
                "Play now for {seconds} seconds. Keep the same preset and scene."
            );
            continue;
        };
        line.clear();
        for (label, value) in ["In1", "Grid12", "Grid34", "Out12", "Out34", "HP"]
            .into_iter()
            .zip(levels)
        {
            match value {
                Some(db) => {
                    let _ = write!(line, "{label} {db:>5.1} ");
                }
                None => {
                    let _ = write!(line, "{label}    -- ");
                }
            }
        }
        let _ = write!(stderr, "\r{line}dB");
        let _ = stderr.flush();
    }
    let _ = writeln!(stderr);
}

fn capture(seconds: u32, live: bool) -> Result<Take> {
    meter::validate_seconds(seconds)?;
    if !live {
        return crate::live::exclusive_session(|device| meter::measure(device, seconds));
    }
    // A slow terminal may skip refreshes. It must never delay a USB heartbeat
    // or remove a sample from the core's peak and median calculations.
    let (send, receive) = std::sync::mpsc::sync_channel(2);
    std::thread::scope(|scope| {
        scope.spawn(move || show_levels(seconds, receive));
        crate::live::exclusive_session(move |device| {
            let mut next = Instant::now();
            meter::measure_with(device, seconds, |frame| {
                let now = Instant::now();
                if frame.is_none() || now >= next {
                    let _ = send.try_send(frame.copied());
                    if frame.is_some() {
                        next = now + Duration::from_millis(100);
                    }
                }
            })
        })
    })
}

impl Action {
    pub fn run(self) -> Result<()> {
        match self {
            Self::Read {
                seconds,
                out,
                live,
                count_in,
            } => {
                meter::validate_seconds(seconds)?;
                if let Some(path) = &out {
                    ensure!(!path.try_exists()?, "choose a new meter output file");
                    ensure!(
                        path.file_name().is_some()
                            && path
                                .parent()
                                .is_some_and(|p| p.as_os_str().is_empty() || p.is_dir()),
                        "choose an existing output directory"
                    );
                }
                if count_in {
                    for n in (1..=3).rev() {
                        eprintln!("{n}");
                        std::thread::sleep(Duration::from_secs(1));
                    }
                }
                let take = capture(seconds, live || count_in || std::io::stderr().is_terminal())?;
                let json = serde_json::to_string_pretty(&take)?;
                if let Some(path) = out {
                    crate::write_new(&path, json.as_bytes())?;
                }
                println!("{json}");
            }
            Self::Compare {
                reference,
                candidate,
            } => {
                let result = meter::compare(&load(&reference)?, &load(&candidate)?)?;
                println!("{}", serde_json::to_string_pretty(&result)?);
            }
            Self::Mcp {
                device,
                seconds,
                reference,
                candidate,
            } => {
                assistant::serve(
                    device.then_some(seconds.unwrap_or(8)),
                    reference.as_deref(),
                    candidate.as_deref(),
                )?;
            }
        }
        Ok(())
    }
}
