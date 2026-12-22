//! Private QC model declarations, offline checks and separately gated device trials.
use crate::{archive, read, write_new};
use anyhow::{Context, Result, ensure};
use clap::Subcommand;
use rigzen_core::qc::Catalog;
use std::path::{Path, PathBuf};

mod verify;

#[derive(Subcommand)]
pub enum Action {
    /// Collect private microphone menus from archived grids for the same cabinet and channel.
    Microphones {
        #[arg(long)]
        catalog: PathBuf,
        /// New private rigzen.mics file for tone --mic-map.
        #[arg(long)]
        out: PathBuf,
        /// Native QC grids. Only exact observed factory choices are included.
        #[arg(required = true)]
        grids: Vec<PathBuf>,
    },
    /// Read local QC capture and IR library metadata to a new private file.
    Assets {
        #[arg(long)]
        out: PathBuf,
    },
    /// Search a private local file inventory by loader ID and/or part of a name.
    Library {
        file: PathBuf,
        #[arg(long)]
        id: Option<u32>,
        #[arg(long)]
        search: Option<String>,
        #[arg(long)]
        after: Option<u32>,
    },
    /// Rehearse numeric changes offline on copies of archived native QC grids.
    Rehearse {
        #[arg(long)]
        catalog: PathBuf,
        #[arg(required = true)]
        grids: Vec<PathBuf>,
    },
    /// Exercise every grid model offline. Supplying trial evidence also requires every working plan to pass.
    Regression {
        #[arg(long)]
        catalog: PathBuf,
        /// Required for any catalog with capture or IR loaders.
        #[arg(long)]
        library: Option<PathBuf>,
        /// Repeat for each completed private model trial folder.
        #[arg(long)]
        evidence: Vec<PathBuf>,
        /// Fail on a missing or extra model, even if it disappears from discovery.
        #[arg(long)]
        expect_models: usize,
    },
    /// Preview a batch of reversible QC model trials. Only --execute opens hardware.
    Verify(Box<verify::Options>),
    /// Inspect the selected QC grid, vacancy and output isolation without changing anything.
    Preflight,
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
        /// Check private model trial journals and show measured settings. Repeat for multiple runs.
        #[arg(long)]
        evidence: Vec<PathBuf>,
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

pub(crate) fn with_evidence(mut book: Catalog, paths: Vec<PathBuf>) -> Result<Catalog> {
    ensure!(paths.len() <= 1024, "too many QC trial folders");
    let mut sidechains = vec![];
    let mut ordinary = vec![];
    for dir in paths {
        // Sidechain placements are replayed against the supplied ordinary
        // model evidence regardless of the order of the input paths.
        if dir.join(crate::tone::SIDECHAIN_TRIAL).try_exists()? {
            sidechains.push(dir);
            continue;
        }
        ordinary.push(dir);
    }
    book = ordinary_evidence(book, &ordinary)?;
    for dir in sidechains {
        crate::tone::import_sidechain_trial(&mut book, &dir, &ordinary)?;
    }
    Ok(book)
}

pub(crate) fn ordinary_evidence(mut book: Catalog, paths: &[PathBuf]) -> Result<Catalog> {
    use std::io::Read;
    for dir in paths {
        let before = archive::checked(&dir.join("before"))?;
        let log = std::fs::File::open(dir.join("events.jsonl"))?;
        ensure!(log.metadata()?.is_file(), "expected a QC journal file");
        let mut journal = vec![];
        log.take(16 * 1024 * 1024 + 1).read_to_end(&mut journal)?;
        book = book.with_trials(
            before.vacant()?,
            &read(&dir.join("plan.json"))?,
            &journal,
            |n| read(&dir.join(format!("grid-{n:06}.pb"))),
        )?;
    }
    Ok(book)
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
            #[cfg(any(windows, target_os = "macos"))]
            Self::Assets { out } => {
                ensure!(!out.try_exists()?, "choose a new private output file");
                let library = crate::live::quad::asset_inventory()?;
                let data = library.encode()?;
                write_new(&out, &data)?;
                ensure!(
                    rigzen_core::qc::AssetLibrary::load(&read(&out)?)? == library,
                    "QC library file changed during verification"
                );
                library.summary()
            }
            Self::Library {
                file,
                id,
                search,
                after,
            } => rigzen_core::qc::AssetLibrary::load(&read(&file)?)?.query(
                id,
                search.as_deref(),
                after,
            )?,
            #[cfg(not(any(windows, target_os = "macos")))]
            Self::Assets { .. } => anyhow::bail!("live QC inventory requires Windows or macOS"),
            Self::Rehearse { catalog, grids } => {
                load(&catalog)?.rehearse_grids(grids.iter().map(|p| read(p)))?
            }
            Self::Microphones {
                catalog,
                out,
                grids,
            } => {
                ensure!(
                    !out.try_exists()?,
                    "choose a new private microphone menu file"
                );
                let (summary, bytes) = rigzen_core::tone::MicMap::from_grids(
                    &load(&catalog)?,
                    grids.iter().map(|p| read(p)),
                )?;
                write_new(&out, &bytes)?;
                ensure!(
                    read(&out)? == bytes,
                    "QC microphone menu changed during verification"
                );
                summary
            }
            Self::Regression {
                catalog,
                library,
                evidence,
                expect_models,
            } => {
                let mut book = load(&catalog)?;
                if let Some(path) = library {
                    book = book.with_library(&read(&path)?)?;
                }
                let working = !evidence.is_empty();
                with_evidence(book, evidence)?.regression(expect_models, working)?
            }
            Self::Verify(options) => options.run()?,
            #[cfg(any(windows, target_os = "macos"))]
            Self::Preflight => crate::live::quad::verification_status()?,
            #[cfg(not(any(windows, target_os = "macos")))]
            Self::Preflight => anyhow::bail!("live QC preflight requires Windows or macOS"),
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
                evidence,
                id,
                search,
                after,
            } => with_evidence(load(&file)?, evidence)?.query(id, search.as_deref(), after)?,
            Self::Diff { before, after } => load(&before)?.diff(&load(&after)?)?,
        };
        println!("{}", serde_json::to_string_pretty(&value)?);
        Ok(())
    }
}
