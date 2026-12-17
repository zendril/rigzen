//! Staged H90 creation and file-only checks shared with the tone workflow.
use crate::{archive, read, source::read_stage};
use anyhow::{Context, Result, ensure};
use clap::Args;
use rigzen_core::{
    h90::install::{Creation, Policy},
    source::{Installer, Source},
};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Args)]
pub(crate) struct Create {
    /// Standalone source for one reviewed H90 effect pair in series.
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
    /// Reconcile an interrupted attempt using only its local run and a separate target capture.
    #[arg(long, requires = "after", conflicts_with = "execute")]
    check_run: Option<PathBuf>,
    /// Independently observed H90 target archive for --check-run.
    #[arg(long, requires = "check_run", conflicts_with = "execute")]
    after: Option<PathBuf>,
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

/// Rebuild the saved comparison from observations. Never infer a result
/// from a claimed receipt, a reviewed candidate or a single file.
pub(crate) fn reconcile(
    creation: &Creation,
    folder: &Path,
    after: &Path,
    attempt: Option<&[u8]>,
) -> Result<(Value, bool)> {
    ensure!(
        folder.symlink_metadata()?.is_dir(),
        "expected an H90 creation journal"
    );
    ensure!(
        archive::member(folder, "create.json")? == serde_json::to_vec_pretty(creation.preview())?,
        "H90 run differs from this creation preview"
    );
    let before = archive::checked(&folder.join("before"))?.installation_playlist()?;
    let after = archive::checked(after)?.installation_playlist()?;
    let intent = archive::member(folder, "intent.json")?;
    if let Some(record) = attempt {
        ensure!(record == intent, "H90 attempt and delivery intent differ");
    }
    let response = match folder.join("response.syx").symlink_metadata() {
        Ok(_) => Some(archive::member(folder, "response.syx")?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    creation.check_saved(&before, &intent, &after, response.as_deref())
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
        if let Some(folder) = self.check_run {
            return reconcile(
                &creation,
                &folder,
                &self.after.context("missing observation")?,
                None,
            )
            .map(|(result, _)| result);
        }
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

#[cfg(test)]
mod tests {
    use clap::Parser;
    // Parse only. No fixture files, MIDI adapters or command execution.
    #[test]
    fn an_offline_creation_check_cannot_be_combined_with_delivery() {
        let base = [
            "rigzen",
            "h90-create",
            "source.json",
            "--playlist",
            "target",
            "--slot",
            "73",
            "--init-sha256",
            "digest",
            "--stage",
            "stage",
        ];
        let parse = |args: &[&str]| crate::Cli::try_parse_from(base.iter().chain(args).copied());
        assert!(parse(&[]).is_ok());
        let check = ["--check-run", "journal", "--after", "later"];
        assert!(parse(&check).is_ok());
        let delivery = [
            "--execute",
            "--confirm-clean",
            "--create-id",
            "approval",
            "--out",
            "journal",
        ];
        assert!(parse(&delivery).is_ok());
        for skip in [0..1, 1..2, 2..4, 4..6] {
            let mut args = delivery.to_vec();
            args.drain(skip);
            assert!(parse(&args).is_err());
        }
        assert!(parse(&[delivery.as_slice(), check.as_slice()].concat()).is_err());
        assert!(parse(&check[..2]).is_err());
        assert!(parse(&check[2..]).is_err());
        assert!(parse(&["--allow-slot", "73"]).is_err());
    }
}
