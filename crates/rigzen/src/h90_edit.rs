//! One working edit, never a save, import, program change or arbitrary frame.
use crate::{archive, read};
use anyhow::{Context, Result, ensure};
use clap::Args;
use serde_json::Value;
use std::path::PathBuf;

#[derive(Args)]
pub(crate) struct Edit {
    /// One rigzen.variation document with a Room A Mix setting.
    variation: PathBuf,
    /// Read-only H90 target archive of the active program and playlist.
    #[arg(long)]
    baseline: PathBuf,
    /// Verify an existing trial offline against its original review.
    #[arg(long, conflicts_with = "execute")]
    verify: Option<PathBuf>,
    /// Windows only. Explicitly authorize a single unsaved trial.
    #[arg(long,requires_all=["approve","muted","out"])]
    execute: bool,
    /// The exact edit_id from the offline preview.
    #[arg(long, requires = "execute")]
    approve: Option<String>,
    /// Confirm muted monitoring and exclusive use of the idle pedal.
    #[arg(long, requires = "execute")]
    muted: bool,
    /// Fresh private journal folder for a nonempty edit.
    #[arg(long, requires = "execute")]
    out: Option<PathBuf>,
}

impl Edit {
    pub(crate) fn run(self) -> Result<Value> {
        let checked = archive::checked(&self.baseline)?;
        ensure!(
            checked.h90_target(),
            "expected a complete H90 target observation"
        );
        let before = checked.working_observation()?;
        let trial = before.parameter_trial(&read(&self.variation)?)?;
        if let Some(path) = self.verify {
            ensure!(
                archive::member(&path, "review.json")?
                    == serde_json::to_vec_pretty(trial.review())?,
                "H90 trial does not match the supplied baseline and variation"
            );
            let after = archive::checked(&path.join("after"))?.working_observation()?;
            let mut report = trial.verify(&after, &archive::member(&path, "events.syx")?)?;
            report["offline_verification"] = true.into();
            return Ok(report);
        }
        if !self.execute {
            return Ok(trial.review().clone());
        }
        let id = self.approve.context("missing edit approval")?;
        ensure!(
            self.muted && trial.review()["edit_id"] == id,
            "stale H90 review or missing confirmation"
        );
        let out = self.out.context("missing H90 journal path")?;
        #[cfg(windows)]
        {
            crate::live::h90_edit(&checked, trial, &id, &out)
        }
        #[cfg(not(windows))]
        {
            let _ = out;
            anyhow::bail!("live H90 editing requires native Windows")
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::Cli;
    use clap::Parser;
    #[test]
    fn no_partial_cutover_to_live() {
        let base = ["rigzen", "h90-edit", "mix.yaml", "--baseline", "current"];
        let live = ["--execute", "--muted", "--out", "trial", "--approve", "key"];
        assert!(Cli::try_parse_from(base).is_ok());
        assert!(Cli::try_parse_from(base.into_iter().chain(live)).is_ok());
        for i in 0..live.len() {
            let mut a = live.to_vec();
            a.remove(i);
            assert!(Cli::try_parse_from(base.into_iter().chain(a)).is_err());
        }
        assert!(
            Cli::try_parse_from(base.into_iter().chain(live).chain(["--verify", "other"])).is_err()
        );
    }
}
