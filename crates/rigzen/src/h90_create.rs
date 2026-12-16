//! The offline source commands never open a device. This separate CLI is
//! the only caller that can turn an H90 review into one persistent import.
use crate::{archive, read, source::read_stage};
use anyhow::{Context, Result, ensure};
use clap::Args;
use rigzen_core::{
    h90::install::{Creation, Policy},
    source::{Installer, Source},
};
use serde_json::Value;
use std::path::PathBuf;

#[derive(Args)]
pub(crate) struct Create {
    /// Standalone source for one Room v3 to Thru program in series.
    source: PathBuf,
    /// Private H90 target capture with the effect catalog and all saved programs.
    #[arg(long)]
    playlist: PathBuf,
    /// Explicit destination, 1 through 99.
    #[arg(long, value_parser=clap::value_parser!(u8).range(1..=99))]
    slot: u8,
    /// SHA-256 of the reviewed INIT program.
    #[arg(long)]
    init_sha256: String,
    /// Previously verified folder from source install h90-plan.
    #[arg(long)]
    stage: PathBuf,
    /// Windows only. Allow one persistent import. No recall, retry or undo.
    #[arg(long,requires_all=["create_id","confirm_clean","out"])]
    execute: bool,
    /// Exact ID from this command's offline preview.
    #[arg(long, requires = "execute")]
    create_id: Option<String>,
    /// Confirm the pedal has no unsaved edits, other clients are closed and the rig will stay idle.
    #[arg(long, requires = "execute")]
    confirm_clean: bool,
    /// New private journal folder for the operation, before and after captures.
    #[arg(long, requires = "execute")]
    out: Option<PathBuf>,
}

impl Create {
    fn prepare(&self) -> Result<Creation> {
        let source = Source::parse(&read(&self.source)?)?;
        let installer = Installer::source(&source, &Default::default(), Some(self.slot))?;
        let baseline = archive::checked(&self.playlist)?.installation_playlist()?;
        let plan = installer.h90_plan(
            &baseline,
            &Policy {
                allowed: [self.slot].into(),
                init_sha256: Some(self.init_sha256.clone()),
            },
        )?;
        let staged = read_stage(&self.stage, plan.report())?;
        plan.creation(staged)
    }

    pub(crate) fn run(self) -> Result<Value> {
        let creation = self.prepare()?;
        if !self.execute {
            return Ok(creation.preview().clone());
        }
        let id = self.create_id.context("missing create ID")?;
        let permit = creation.authorize(&id, self.confirm_clean)?;
        let run = self.out.context("missing private run folder")?;
        let parent = self
            .stage
            .canonicalize()?
            .parent()
            .context("missing stage parent")?
            .to_owned();
        let attempt = parent.join(format!("h90-{id}.attempt.json"));
        ensure!(
            !attempt.try_exists()?,
            "H90 attempt already recorded. Inspect the previous journal without retrying"
        );
        #[cfg(windows)]
        {
            crate::live::h90_create(permit, &run, &attempt)
        }
        #[cfg(not(windows))]
        {
            let _ = (permit, run);
            anyhow::bail!("experimental H90 creation requires native Windows")
        }
    }
}
