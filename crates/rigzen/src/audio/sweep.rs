//! Review and one-shot execution. Preview never enumerates a device, even
//! when a driver is installed. The comparison is published only after return.
use super::Reference;
use anyhow::{Context, Result};
use rigzen_core::qc::sweep::{Isolation, Plan};
use rigzen_core::{
    audio::Comparison,
    qc::sweep::audit::{self, Audit, Grids},
};
use std::path::{Path, PathBuf};

fn check(folder: &Path, audio: Option<&Comparison>) -> Result<Audit> {
    use crate::archive::member;
    anyhow::ensure!(
        folder.symlink_metadata()?.is_dir(),
        "expected a sweep directory"
    );
    audit::verify(
        &member(folder, "plan.json")?,
        &member(folder, "control.json")?,
        &member(folder, "before.pb")?,
        &member(folder, "after.pb")?,
        |index| {
            let n = index + 1;
            Ok(Grids {
                original: member(folder, &format!("pass-{n:02}-original.pb"))?,
                usb: member(folder, &format!("pass-{n:02}-usb.pb"))?,
                returned: member(folder, &format!("pass-{n:02}-returned.pb"))?,
            })
        },
        audio,
    )
}

fn attach(folder: &Path, mut report: Comparison) -> Result<Comparison> {
    let audit = check(folder, Some(&report))?;
    report.sweep = Some(Box::new(audit));
    report.labels_verified_on_device = true;
    Ok(report)
}

pub(super) fn load(folder: &Path) -> Result<Comparison> {
    anyhow::ensure!(
        folder.symlink_metadata()?.is_dir(),
        "expected a sweep directory"
    );
    attach(folder, super::session::load(&folder.join("audio"))?)
}

pub(super) fn verify(folder: &Path, html: Option<&Path>) -> Result<()> {
    let summary = if folder.join("audio").try_exists()? {
        let comparison = load(folder)?;
        if let Some(path) = html {
            crate::write_new(path, super::report::render(&comparison).as_bytes())?;
        }
        comparison.summary()
    } else {
        anyhow::ensure!(
            html.is_none(),
            "a rehearsal has no audio comparison to export"
        );
        serde_json::to_value(check(folder, None)?)?
    };
    println!("{}", serde_json::to_string_pretty(&summary)?);
    Ok(())
}

#[derive(clap::Args)]
pub struct Args {
    #[command(flatten)]
    reference: Reference,
    /// Local folder from audio inspect. Preview uses only these files and the DI.
    #[arg(long)]
    inventory: PathBuf,
    /// Repeat 2 to 8 times in order. Example --pass "Studio:1B:A".
    #[arg(long = "pass", required = true)]
    passes: Vec<String>,
    /// Run the same guarded recall and routing with no audio driver or playback.
    #[arg(long)]
    rehearse: bool,
    /// Recall and inspect paths only. No endpoint edits, driver or playback.
    #[arg(long, conflicts_with = "rehearse")]
    check_routes: bool,
    /// Recover an interrupted sweep route or a clean selection from a route check.
    #[arg(long, requires = "recover_pass")]
    recover: Option<PathBuf>,
    /// One-based interrupted pass to compare with the current grid.
    #[arg(long, requires = "recover")]
    recover_pass: Option<u8>,
    /// Assert both XLR outputs are physically disconnected if not muted.
    #[arg(long)]
    xlr_disconnected: bool,
    /// Assert the headphones cannot produce sound even if a plug is detected.
    #[arg(long)]
    headphones_off: bool,
    /// Read and verify this unchanged H90 program. Required for a stereo FX Loop.
    #[arg(long)]
    h90_slot: Option<u8>,
    /// Enable a single live run. Requires terminal isolation confirmation.
    #[arg(long,requires_all=["confirm","out"])]
    execute: bool,
    /// Full plan_id from the corresponding offline preview.
    #[arg(long, requires = "execute")]
    confirm: Option<String>,
    /// A new private folder for the journal, readbacks and comparison.
    #[arg(long, requires = "execute")]
    out: Option<PathBuf>,
}

impl Args {
    pub fn run(self) -> Result<()> {
        let (source, signal) = self.reference.prepare()?;
        let plan = Plan::prepare(
            &crate::archive::member(&self.inventory, "inventory.json")?,
            &crate::archive::member(&self.inventory, "working.pb")?,
            &self.passes,
            signal.plan(),
            Isolation {
                xlr_disconnected: self.xlr_disconnected,
                headphones_off: self.headphones_off,
                h90_slot: self.h90_slot,
            },
            self.rehearse || self.check_routes,
        )?;
        let plan = if self.check_routes {
            plan.check_routes_only()?
        } else {
            plan
        };
        let plan = if let Some(prior) = &self.recover {
            let n = self
                .recover_pass
                .filter(|n| (1..=8).contains(n))
                .context("expected recovery pass 1 through 8")?;
            anyhow::ensure!(
                !prior.join("control.json").try_exists()?
                    && !prior.join("after.pb").try_exists()?,
                "completed sweeps do not need recovery"
            );
            let archive = if self.check_routes {
                "unexpected.pb".to_owned()
            } else {
                format!("pass-{n:02}-original.pb")
            };
            plan.recovery(
                &crate::archive::member(prior, "plan.json")?,
                &crate::archive::member(prior, "before.pb")?,
                usize::from(n - 1),
                &crate::archive::member(prior, &archive)?,
            )?
        } else {
            plan
        };
        let preview = plan.preview();
        if !self.execute {
            println!("{}", serde_json::to_string_pretty(&preview)?);
            return Ok(());
        }
        let labels = plan.labels();
        let id = self.confirm.context("missing --confirm")?;
        let permit = plan.authorize(&id)?;
        let out = self.out.context("missing --out")?;
        #[cfg(windows)]
        return live::run(live::Job {
            source,
            signal,
            permit,
            preview,
            labels,
            out,
            silent: self.rehearse || self.check_routes || self.recover.is_some(),
        });
        #[cfg(not(windows))]
        {
            let _ = (source, labels, permit, out);
            anyhow::bail!("live sweeps require Windows")
        }
    }
}

#[cfg(windows)]
mod live {
    use crate::{
        audio::{asio, session, show_report},
        live,
    };
    use anyhow::{Context, Result, ensure};
    use rigzen_core::{
        audio::{Origin, Signal},
        qc::{
            sweep::Permit,
            wire::{Checkpoint, SweepIo, Watchdog},
        },
    };
    use std::{
        collections::VecDeque,
        io::{IsTerminal, Write},
        path::{Path, PathBuf},
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
    };

    pub(super) struct Job {
        pub source: Vec<u8>,
        pub signal: Signal,
        pub permit: Permit,
        pub preview: serde_json::Value,
        pub labels: Vec<String>,
        pub out: PathBuf,
        pub silent: bool,
    }

    fn save(folder: &Path, name: &str, bytes: &[u8]) -> Result<()> {
        crate::write_new(&folder.join(name), bytes)?;
        ensure!(
            crate::archive::member(folder, name)? == bytes,
            "journal readback mismatch for {name}"
        );
        Ok(())
    }

    struct Adapter<'a> {
        root: &'a Path,
        signal: &'a Signal,
        labels: &'a [String],
        driver: Option<asio::Driver>,
        h90: Option<String>,
        takes: VecDeque<Vec<u8>>,
    }

    impl SweepIo for Adapter<'_> {
        fn checkpoint(&mut self, step: Checkpoint, grid: &[u8]) -> Result<()> {
            let file = match step {
                Checkpoint::Start => "before.pb".into(),
                Checkpoint::Original(i) => {
                    eprintln!(
                        "Pass {} of {}   {}",
                        i + 1,
                        self.labels.len(),
                        self.labels[i]
                    );
                    format!("pass-{:02}-original.pb", i + 1)
                }
                Checkpoint::Usb(i) => {
                    eprintln!("  Only USB endpoints changed. Checking mutes and grid.");
                    format!("pass-{:02}-usb.pb", i + 1)
                }
                Checkpoint::Returned(i) => {
                    eprintln!("  Original lane settings verified.");
                    format!("pass-{:02}-returned.pb", i + 1)
                }
                Checkpoint::End => "after.pb".into(),
                Checkpoint::Unexpected => "unexpected.pb".into(),
            };
            save(self.root, &file, grid)
        }

        fn verify_h90(&mut self, expected: u8) -> Result<()> {
            let observed = live::h90_check(expected)?;
            if let Some(initial) = &self.h90 {
                ensure!(initial == &observed, "H90 state changed");
            } else {
                self.h90 = Some(observed);
            }
            Ok(())
        }

        fn capture(&mut self, index: usize, guard: Arc<Watchdog>) -> Result<()> {
            ensure!(self.takes.len() == index, "unexpected pass order");
            let wav = self
                .driver
                .as_ref()
                .context("no driver allowed during rehearsal")?
                .capture_guarded(self.signal, Some(guard))?;
            self.takes.push_back(wav);
            Ok(())
        }
    }

    pub(super) fn run(job: Job) -> Result<()> {
        let Job {
            source,
            signal,
            permit,
            preview,
            labels,
            out,
            silent,
        } = job;
        ensure!(
            std::io::stdin().is_terminal() && std::io::stderr().is_terminal(),
            "a sweep requires an interactive terminal for isolation confirmation"
        );
        let driver = if silent {
            None
        } else {
            Some(asio::select(None)?)
        };
        let recovery = preview.get("selected").is_some();
        let check_routes = preview["format"] == "rigzen.qc-route-check.v1";
        let restore_selection = preview["format"] == "rigzen.restore-selection.v1";
        let action = if restore_selection {
            format!(
                "Return from {}. No lane edits or playback",
                preview["selected"]
            )
        } else if check_routes {
            "Check routes only. No endpoint changes or playback".into()
        } else if recovery {
            format!("Recovery only for {}. No playback", preview["selected"])
        } else if let Some(d) = &driver {
            format!(
                "Measure via {} at {:.1} dBFS send peak",
                d.name,
                signal.plan().send_peak_dbfs
            )
        } else {
            "Rehearse only. No audio driver or playback".into()
        };
        eprintln!("{action}\nTemporary QC selection. The QC may send preset-load MIDI.");
        if !check_routes && !restore_selection {
            eprintln!("This run changes lane endpoints temporarily.");
        }
        if !recovery {
            for (i, target) in preview["passes"]
                .as_array()
                .context("missing targets")?
                .iter()
                .enumerate()
            {
                eprintln!("  {}. {}   {}", i + 1, target["setlist"], labels[i]);
            }
        }
        eprintln!(
            "Return to {}. No saves or mute changes.",
            preview["return_to"]
        );
        eprintln!(
            "Keep speakers off, outputs 3/4 muted, XLRs muted or unplugged and headphones silent."
        );
        eprintln!(
            "Close editors and DAWs. Leave the rig untouched. Ctrl+C stops and checks restoration."
        );
        let phrase = if check_routes {
            "ISOLATED CHECK"
        } else if recovery {
            "ISOLATED RESTORE"
        } else if silent {
            "ISOLATED REHEARSE"
        } else {
            "ISOLATED MEASURE"
        };
        eprint!("Type {phrase} to proceed or press Enter to cancel > ");
        std::io::stderr().flush()?;
        let mut input = String::new();
        std::io::stdin().read_line(&mut input)?;
        ensure!(
            input.trim_end() == phrase,
            "cancelled before opening hardware"
        );
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        ctrlc::set_handler(move || stop.store(true, Ordering::Release))
            .context("cannot install cancellation handler")?;
        crate::stage::create(&out)?;
        save(&out, "plan.json", &serde_json::to_vec_pretty(&preview)?)?;
        let mut io = Adapter {
            root: &out,
            signal: &signal,
            labels: &labels,
            driver,
            h90: None,
            takes: VecDeque::new(),
        };
        let result = match live::quad::sweep(permit, &mut io, cancel) {
            Ok(report) => report,
            Err(error) => {
                let _ = save(&out, "stopped.txt", format!("{error:#}\n").as_bytes());
                return Err(error);
            }
        };
        eprintln!("Verified starting preset, scene, exact grid, clean status, mutes and setlists.");
        save(&out, "control.json", &serde_json::to_vec_pretty(&result)?)
            .context("QC restored, could not write control report")?;
        if silent {
            println!("{}", serde_json::to_string_pretty(&result)?);
        } else {
            let mut takes = io.takes;
            let report = session::run(
                &source,
                signal,
                labels,
                Origin::QcUsb,
                Some(&out.join("audio")),
                |_, _, _| takes.pop_front().context("missing USB measurement"),
            )
            .context("QC restored, comparison incomplete")?;
            let report =
                super::attach(&out, report).context("QC restored, sweep verification failed")?;
            save(
                &out,
                "rigzen-sweep.html",
                crate::audio::report::render(&report).as_bytes(),
            )?;
            show_report(&report);
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Ok(())
    }
}
