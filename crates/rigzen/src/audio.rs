//! Reamping is a standalone, opt-in operation. Only validated offline
//! sessions are available to snapshot inspection and the MCP server.
#[cfg(windows)]
mod asio;
#[cfg(any(windows, test))]
mod exchange;
mod report;
mod session;
mod sweep;

use anyhow::{Result, ensure};
use clap::{Args, Subcommand};
use rigzen_core::audio::{self, Comparison, Levels, Origin, Signal};
use serde_json::json;
use std::{io::IsTerminal, path::PathBuf};

pub(crate) fn load(folder: &std::path::Path) -> Result<Comparison> {
    if folder.join("control.json").try_exists()? {
        sweep::load(folder)
    } else {
        session::load(folder)
    }
}

#[derive(Args)]
pub struct Reference {
    /// 3 to 60 seconds of dry mono guitar at 48 kHz.
    di: PathBuf,
    /// Fixed playback reduction in dB, applied identically to all passes.
    #[arg(long, default_value_t = 12)]
    attenuation_db: u8,
}

impl Reference {
    fn prepare(&self) -> Result<(Vec<u8>, Signal)> {
        let source = session::read_wav(&self.di)?;
        let signal = Signal::prepare(&source, self.attenuation_db)?;
        Ok((source, signal))
    }
}

#[derive(Subcommand)]
pub enum Action {
    /// Preview documented MIDI recall bytes offline. Never sends MIDI.
    RecallPlan {
        /// 0 for factory, 1 for My Presets, 2 through 12 for user setlists.
        #[arg(long)]
        setlist: u8,
        #[arg(long)]
        bank: u8,
        #[arg(long)]
        slot: char,
        #[arg(long)]
        scene: Option<char>,
        #[arg(long, default_value_t = 1)]
        channel: u8,
    },
    /// Preview a temporary QC comparison. Windows --execute requires a reviewed plan and isolation.
    Sweep(sweep::Args),
    /// Recheck the saved grid readbacks, routing, restoration and any audio offline.
    VerifySweep {
        /// Completed rehearsal or measurement directory.
        folder: PathBuf,
        /// Export a new silent measurement report with route evidence.
        #[arg(long)]
        html: Option<PathBuf>,
    },
    /// Read the QC working grid, physical output status and setlists. No recall or playback.
    Inspect {
        /// New private directory for the inventory and exact working grid.
        #[arg(long)]
        out: PathBuf,
    },
    /// Compare three synthetic returns offline. No audio playback.
    Demo {
        /// Optional new private session directory.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Export the exact padded mono playback WAV for a DAW.
    Prepare {
        #[command(flatten)]
        reference: Reference,
        #[arg(long)]
        out: PathBuf,
    },
    /// Preview a comparison offline. Windows --execute requires confirmation for each pass.
    Measure {
        #[command(flatten)]
        reference: Reference,
        /// Repeat for each setting, in test order. Rigzen never switches the rig.
        #[arg(long = "pass", required = true)]
        labels: Vec<String>,
        /// Exact QC ASIO name if more than one eligible driver is installed.
        #[arg(long)]
        device: Option<String>,
        /// Allow USB audio only after confirming physical isolation at the terminal.
        #[arg(long, requires = "out")]
        execute: bool,
        /// New private session directory, required with --execute.
        #[arg(long, requires = "execute")]
        out: Option<PathBuf>,
    },
    /// List eligible Windows ASIO registry names without opening drivers.
    Drivers,
    /// Compare stereo WAVs captured externally over the entire prepared playback.
    Import {
        #[command(flatten)]
        reference: Reference,
        /// Repeat in the same order as --take.
        #[arg(long = "pass", required = true)]
        labels: Vec<String>,
        /// One stereo return WAV per pass.
        #[arg(long = "take", required = true)]
        takes: Vec<PathBuf>,
        /// New private session directory.
        #[arg(long)]
        out: PathBuf,
    },
    /// Recheck session hashes and remeasure each return from disk offline.
    Compare { folder: PathBuf },
}

impl Action {
    pub fn run(self) -> Result<()> {
        let report = match self {
            Self::RecallPlan {
                setlist,
                bank,
                slot,
                scene,
                channel,
            } => {
                let plan =
                    rigzen_core::qc::sweep::recall_plan(setlist, bank, slot, scene, channel)?;
                println!("{}", serde_json::to_string_pretty(&plan)?);
                return Ok(());
            }
            Self::Sweep(args) => return args.run(),
            Self::VerifySweep { folder, html } => return sweep::verify(&folder, html.as_deref()),
            Self::Inspect { out } => {
                #[cfg(any(windows, target_os = "macos"))]
                {
                    crate::stage::create(&out)?;
                    let (inventory, preset) = crate::live::quad::inspect_sweep()?;
                    crate::write_new(&out.join("working.pb"), &preset)?;
                    crate::write_new(
                        &out.join("inventory.json"),
                        &serde_json::to_vec_pretty(&inventory)?,
                    )?;
                    println!("{}", serde_json::to_string_pretty(&inventory.summary())?);
                    return Ok(());
                }
                #[cfg(not(any(windows, target_os = "macos")))]
                {
                    let _ = out;
                    anyhow::bail!("QC inspection requires Windows or macOS")
                }
            }
            Self::Demo { out } => {
                let source = audio::demo_reference();
                let signal = Signal::prepare(&source, 12)?;
                let labels = ["Reference", "Loop bypassed", "Loop active"]
                    .map(String::from)
                    .to_vec();
                session::run(
                    &source,
                    signal,
                    labels,
                    Origin::Synthetic,
                    out.as_deref(),
                    |index, _, s| {
                        let gain = [1.0, 0.75, 0.5][index];
                        let samples = s
                            .samples()
                            .iter()
                            .flat_map(|x| [x * gain; 2])
                            .collect::<Vec<_>>();
                        s.stereo_wav(&samples)
                    },
                )?
            }
            Self::Prepare { reference, out } => {
                let (_, signal) = reference.prepare()?;
                session::write_wav(&out, &signal.send_wav())?;
                println!("{}", serde_json::to_string_pretty(signal.plan())?);
                return Ok(());
            }
            Self::Measure {
                reference,
                labels,
                device,
                execute,
                out,
            } => {
                audio::validate_labels(&labels)?;
                let (source, signal) = reference.prepare()?;
                if !execute {
                    let plan = json!({
                        "preview": true, "device_opened": false, "requested_driver": device,
                        "passes": labels, "signal": signal.plan(),
                        "routing": "QC USB Input 5 to stereo USB Output 7/8 only. Keep physical outputs isolated. No software monitoring.",
                        "manual_setup": "Select each sound yourself. Keep scene, lane levels and H90 program fixed across the loop test."
                    });
                    println!("{}", serde_json::to_string_pretty(&plan)?);
                    return Ok(());
                }
                #[cfg(windows)]
                {
                    ensure!(
                        std::io::stdin().is_terminal() && std::io::stderr().is_terminal(),
                        "live audio requires an interactive terminal for isolation checks"
                    );
                    let driver = asio::select(device.as_deref())?;
                    let folder = out
                        .as_deref()
                        .ok_or_else(|| anyhow::anyhow!("missing --out"))?;
                    session::run(
                        &source,
                        signal,
                        labels,
                        Origin::QcUsb,
                        Some(folder),
                        |index, label, signal| {
                            confirm(&driver.name, index, label, signal)?;
                            driver.capture(signal)
                        },
                    )?
                }
                #[cfg(not(windows))]
                {
                    let _ = (source, out);
                    anyhow::bail!(
                        "live USB audio requires Windows ASIO. Use audio prepare and audio import with a DAW"
                    )
                }
            }
            Self::Drivers => {
                #[cfg(windows)]
                {
                    let names = asio::drivers()?
                        .into_iter()
                        .map(|d| d.name)
                        .collect::<Vec<_>>();
                    println!("{}", serde_json::to_string_pretty(&names)?);
                    return Ok(());
                }
                #[cfg(not(windows))]
                anyhow::bail!("ASIO driver selection is only available on Windows")
            }
            Self::Import {
                reference,
                labels,
                takes,
                out,
            } => {
                audio::validate_labels(&labels)?;
                ensure!(
                    labels.len() == takes.len(),
                    "supply one --take per --pass in the same order"
                );
                let (source, signal) = reference.prepare()?;
                session::run(
                    &source,
                    signal,
                    labels,
                    Origin::Imported,
                    Some(&out),
                    |index, _, _| session::read_wav(&takes[index]),
                )?
            }
            Self::Compare { folder } => load(&folder)?,
        };
        if std::io::stderr().is_terminal() {
            show_report(&report);
        }
        println!("{}", serde_json::to_string_pretty(&report)?);
        Ok(())
    }
}

#[cfg(windows)]
fn confirm(driver: &str, index: usize, label: &str, signal: &Signal) -> Result<()> {
    use std::io::Write;
    let pass = index + 1;
    eprintln!(
        "\nPass {pass}  {label}  |  {driver}  |  send peak {:.1} dBFS",
        signal.plan().send_peak_dbfs
    );
    eprintln!("Set the sound now. Turn monitors off or disconnect them and remove headphones.");
    eprintln!(
        "Check QC USB Input 5 -> grid -> USB Output 7/8 ONLY. No Multi Out or speaker routes."
    );
    eprintln!("Keep the USB return active, analog inputs quiet and DAW monitoring off.");
    eprint!("Type ISOLATED {pass} to send this pass, or press Enter to cancel > ");
    std::io::stderr().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    ensure!(
        answer.trim_end() == format!("ISOLATED {pass}"),
        "cancelled before opening the driver"
    );
    Ok(())
}

fn number(value: Option<f64>) -> String {
    value.map_or_else(|| "n/a".to_owned(), |v| format!("{v:.1}"))
}

fn show_levels(label: &str, levels: &Levels) {
    eprintln!(
        "{label}    {} LUFS    {} dBTP    {} dBFS RMS    {}",
        number(levels.integrated_lufs),
        number(levels.true_peak_dbtp),
        number(levels.rms_dbfs),
        levels.warnings.join(", ")
    );
}

fn show_report(report: &Comparison) {
    eprintln!("\n{:?} comparison", report.origin);
    for pass in &report.passes {
        show_levels(&pass.label, &pass.levels);
    }
    for delta in &report.differences {
        eprintln!(
            "{} -> {}    {} LU",
            delta.from,
            delta.to,
            number(delta.change_lu)
        );
    }
    if let Some(target) = report.target_lufs {
        eprintln!("Suggested output trims for {target:.1} LUFS. No changes made.");
        for pass in &report.passes {
            eprintln!("{}    {} dB", pass.label, number(pass.suggested_trim_db));
        }
    } else {
        eprintln!("Trims withheld. {}", report.trim_blockers.join(", "));
    }
}
