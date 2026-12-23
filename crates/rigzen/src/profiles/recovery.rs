use super::*;
use rigzen_core::sound::{
    self, SoundDefinition,
    recovery::{Assets, Review},
};
use std::{fs, io::ErrorKind};

#[derive(Args)]
pub(super) struct Inputs {
    /// Private sound definition or, with --collection, a collection index.
    input: PathBuf,
    /// Review every adjacent member, including unused programs.
    #[arg(long)]
    collection: bool,
    /// Private rigzen.assets v1 YAML or JSON with local content pins.
    #[arg(long)]
    assets: Option<PathBuf>,
    /// Proposed QC profile or candidate. Defaults to the active profile.
    #[arg(long)]
    qc_target: Option<PathBuf>,
    /// Proposed H90 profile or candidate. Defaults to the active profile.
    #[arg(long)]
    h90_target: Option<PathBuf>,
    /// Original QC declarations. Required for catalog drafts.
    #[arg(long)]
    catalog: Option<PathBuf>,
    /// Check a destination QC catalog without activating it.
    #[arg(long)]
    target_catalog: Option<PathBuf>,
    /// Match names in a local QC library bound to the destination catalog.
    #[arg(long, requires = "target_catalog")]
    target_library: Option<PathBuf>,
    /// Local microphone menus for standalone QC overrides.
    #[arg(long, conflicts_with_all = ["catalog","collection"])]
    mics: Option<PathBuf>,
    /// Offline archive for H90 draft validation.
    #[arg(long, conflicts_with = "collection")]
    capture: Option<PathBuf>,
    /// Local H90 examples for a reference-backed draft.
    #[arg(long, requires = "capture")]
    h90_library: Option<PathBuf>,
}

pub(super) fn assets(file: &Path) -> Result<Assets> {
    let data = read(file)?;
    let path = file.canonicalize()?;
    let root = path.parent().context("missing asset directory")?;
    Assets::verify(&data, |name| {
        // Core has checked the two portable components. Reject symlinks,
        // junction escapes and devices before opening any asset content.
        let file = root.join(name);
        let folder = file.parent().context("missing asset folder")?;
        for p in [folder, file.as_path()] {
            let meta = match fs::symlink_metadata(p) {
                Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
                other => other?,
            };
            ensure!(
                if p == folder {
                    meta.is_dir()
                } else {
                    meta.is_file()
                },
                "expected a regular private asset under its manifest"
            );
            ensure!(p.canonicalize()? == p, "invalid private asset path");
        }
        Ok(Some(fs::File::open(file)?))
    })
}

impl Inputs {
    pub(super) fn review(self) -> Result<Value> {
        let qc_target = self.qc_target.as_deref().map(target).transpose()?;
        let h90_target = self.h90_target.as_deref().map(target).transpose()?;
        let catalog = tone::snapshot(self.catalog.as_deref(), None)?;
        let target_catalog = tone::snapshot(
            self.target_catalog.as_deref(),
            self.target_library.as_deref(),
        )?;
        let assets = self.assets.as_deref().map(assets).transpose()?;
        let review = Review {
            qc_target: qc_target.as_ref(),
            h90_target: h90_target.as_ref(),
            catalog: catalog.as_ref(),
            target_catalog: target_catalog.as_ref(),
            assets: assets.as_ref(),
        };
        if self.collection {
            let index = crate::source::IndexFiles::open(&self.input)?;
            return review.collection(&index.bytes, |name| index.member(name));
        }
        let mics = self
            .mics
            .as_deref()
            .map(|file| rigzen_core::tone::MicMap::parse(&read(file)?))
            .transpose()?;
        let directory = tone::target_observation(self.capture.as_deref())?;
        let library = tone::h90_library(self.h90_library.as_deref(), directory.as_ref())?;
        let inputs = sound::Inputs {
            qc_catalog: catalog.as_ref(),
            microphones: mics.as_ref(),
            h90_library: library.as_ref(),
            h90_directory: directory.as_ref(),
        };
        let sound = SoundDefinition::parse_with("sound", &read(&self.input)?, inputs)?;
        review.sound(&sound)
    }
}
