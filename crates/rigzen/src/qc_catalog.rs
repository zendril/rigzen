//! Private QC model declarations. Live mode uses just the identity and catalog handshake.
use crate::{archive, read, write_new};
use anyhow::{Context, Result, ensure};
use clap::Subcommand;
use rigzen_core::qc::Catalog;
use std::path::{Path, PathBuf};

#[derive(Subcommand)]
pub enum Action {
    /// Create a private snapshot from one verified target archive, ModelRepo file or HID recording.
    Import {
        #[arg(long, conflicts_with_all=["repo","hid","firmware"], required_unless_present_any=["repo","hid"])]
        capture: Option<PathBuf>,
        /// ModelRepo payload only. The firmware label is supplied by the operator.
        #[arg(long, conflicts_with = "hid", requires = "firmware")]
        repo: Option<PathBuf>,
        /// Recorded 129-byte HID reports containing one catalog update.
        #[arg(long, requires = "firmware")]
        hid: Option<PathBuf>,
        #[arg(long)]
        firmware: Option<String>,
        #[arg(long)]
        out: PathBuf,
    },
    /// Open one full-size QC and read its model catalog only. Close other clients first.
    Capture {
        #[arg(long)]
        out: PathBuf,
    },
    /// Show coverage, search model or category names, or inspect one model by ID.
    Show {
        file: PathBuf,
        #[arg(long)]
        id: Option<u32>,
        #[arg(long)]
        search: Option<String>,
        #[arg(long)]
        after: Option<u32>,
    },
    /// Compare declarations, including inherited controls, independent of session data.
    Diff { before: PathBuf, after: PathBuf },
}

fn load(path: &Path) -> Result<Catalog> {
    Catalog::load(&read(path)?)
}

fn save(out: &Path, catalog: Catalog) -> Result<serde_json::Value> {
    let data = catalog.encode()?;
    write_new(out, &data)?;
    let saved = read(out)?;
    ensure!(saved == data, "QC catalog file changed during verification");
    Ok(Catalog::load(&saved)?.summary())
}

#[cfg(any(windows, target_os = "macos"))]
fn capture(out: &Path) -> Result<serde_json::Value> {
    ensure!(
        !out.try_exists()?
            && out
                .parent()
                .is_some_and(|p| p.as_os_str().is_empty() || p.is_dir()),
        "use a new QC catalog file in an existing directory"
    );
    save(out, crate::live::quad::model_repo()?)
}
#[cfg(not(any(windows, target_os = "macos")))]
fn capture(_: &Path) -> Result<serde_json::Value> {
    anyhow::bail!("live QC catalog capture requires Windows or macOS")
}

impl Action {
    pub fn run(self) -> Result<()> {
        let value = match self {
            Self::Import {
                capture,
                repo,
                hid,
                firmware,
                out,
            } => {
                let snapshot = if let Some(path) = capture {
                    let target = archive::checked(&path)?;
                    Catalog::from_target(target.qc_catalog()?)?
                } else {
                    let fw = firmware.context("missing CorOS version")?;
                    if let Some(path) = repo {
                        Catalog::import(&read(&path)?, &fw)?
                    } else {
                        Catalog::from_hid(&read(&hid.context("missing HID recording")?)?, &fw)?
                    }
                };
                save(&out, snapshot)?
            }
            Self::Capture { out } => capture(&out)?,
            Self::Show {
                file,
                id,
                search,
                after,
            } => load(&file)?.query(id, search.as_deref(), after)?,
            Self::Diff { before, after } => load(&before)?.diff(&load(&after)?)?,
        };
        println!("{}", serde_json::to_string_pretty(&value)?);
        Ok(())
    }
}
