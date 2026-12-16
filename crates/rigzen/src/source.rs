//! Source builds consume one definition. No filenames from the document
//! influence where a candidate is read from or written.
use super::{read, write_new};
use anyhow::{Context, Result, ensure};
use clap::Subcommand;
use rigzen_core::source::{Load, Manual, Source};
use std::{fs, path::PathBuf};

#[derive(Subcommand)]
pub enum Action {
    /// Convert an offline native export to a private, standalone JSON source.
    Draft {
        #[arg(long)]
        qc: Option<PathBuf>,
        /// Primary saved program. May also be used without a QC preset.
        #[arg(long)]
        h90: Option<PathBuf>,
        /// Intended primary program slot. Must agree with the QC on-load PC.
        #[arg(long,requires_all=["qc","h90","channel","first_pc"])]
        on_load_slot: Option<u8>,
        #[arg(long, requires = "on_load_slot")]
        channel: Option<u8>,
        #[arg(long, requires = "on_load_slot")]
        first_pc: Option<u8>,
        /// Second saved program, explicitly selected by hand.
        #[arg(long,requires_all=["on_load_slot","manual_slot","manual_scene"])]
        manual_h90: Option<PathBuf>,
        #[arg(long, requires = "manual_h90")]
        manual_scene: Option<char>,
        #[arg(long, requires = "manual_h90")]
        manual_slot: Option<u8>,
        /// Create this file exclusively, or print the definition to stdout.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Validate dependencies, rebuild in memory and show explicit blockers.
    Check { source: PathBuf },
    /// Reconstruct local candidates and read them back. Does not contact devices.
    Build {
        source: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Rebuild in memory and verify the files in an existing candidate directory.
    Verify {
        source: PathBuf,
        #[arg(long)]
        built: PathBuf,
    },
}

impl Action {
    pub fn run(self) -> Result<()> {
        let (source, dir, create) = match self {
            Self::Draft {
                qc,
                h90,
                manual_h90,
                on_load_slot,
                channel,
                first_pc,
                manual_scene,
                manual_slot,
                out,
            } => {
                let load =
                    on_load_slot
                        .zip(channel.zip(first_pc))
                        .map(|(slot, (channel, first_pc))| Load {
                            slot,
                            channel,
                            first_pc,
                        });
                let manual = manual_scene.zip(manual_slot).map(|(scene, slot)| Manual {
                    scene: scene.to_ascii_uppercase(),
                    slot,
                });
                let bytes = Source::draft(
                    qc.as_deref().map(read).transpose()?.as_deref(),
                    h90.as_deref().map(read).transpose()?.as_deref(),
                    manual_h90.as_deref().map(read).transpose()?.as_deref(),
                    load,
                    manual,
                )?
                .json()?;
                if let Some(path) = out {
                    write_new(&path, &bytes)?;
                    ensure!(read(&path)? == bytes, "source readback failed");
                } else {
                    println!("{}", std::str::from_utf8(&bytes)?);
                }
                return Ok(());
            }
            Self::Check { source } => (source, None, false),
            Self::Build { source, out } => (source, Some(out), true),
            Self::Verify { source, built } => (source, Some(built), false),
        };
        let input = read(&source)?;
        let product = Source::parse(&input)?.build()?;
        let mut report = product.report;
        if let Some(folder) = dir {
            if create {
                fs::create_dir(&folder).context("expected a new candidate directory")?;
            }
            ensure!(
                fs::symlink_metadata(&folder)?.file_type().is_dir(),
                "expected a candidate directory"
            );
            let expected = product.files.len() + 1;
            for (name, data) in product.files {
                let path = folder.join(name);
                if create {
                    write_new(&path, &data)?;
                }
                ensure!(
                    fs::symlink_metadata(&path)?.file_type().is_file() && read(&path)? == data,
                    "{name} differs from reconstruction"
                );
            }
            report["file_readback_verified"] = true.into();
            let path = folder.join("report.json");
            let bytes = serde_json::to_vec_pretty(&report)?;
            if create {
                write_new(&path, &bytes)?;
            }
            ensure!(
                fs::symlink_metadata(&path)?.file_type().is_file() && read(&path)? == bytes,
                "report.json differs from reconstruction"
            );
            ensure!(
                fs::read_dir(&folder)?
                    .collect::<std::io::Result<Vec<_>>>()?
                    .len()
                    == expected,
                "unexpected files in candidate directory"
            );
        }
        println!("{}", serde_json::to_string_pretty(&report)?);
        Ok(())
    }
}
