//! Single-program recall reuses the combined installer's readback and
//! notification checks. Neither verification nor preview can open MIDI.
use crate::{archive, read, rig_install};
use anyhow::{Context, Result, ensure};
use clap::Args;
use rigzen_core::source::{Installer, Source};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Args)]
pub(crate) struct Select {
    /// Standalone definition that must match the saved target exactly.
    source: PathBuf,
    /// Private, device-bound H90 archive with 99 saved programs.
    #[arg(long)]
    playlist: PathBuf,
    /// Inactive, non-INIT program number.
    #[arg(long,value_parser=clap::value_parser!(u8).range(1..=99))]
    slot: u8,
    /// Select a separately trialed series pair from an exact draft and saved archive.
    #[arg(long, conflicts_with = "return_trial")]
    trial_h90_pair: bool,
    /// Return to the original slot after verifying this first trial recall journal.
    #[arg(long)]
    return_trial: Option<PathBuf>,
    /// Replay a complete selection journal offline.
    #[arg(long, conflicts_with = "execute")]
    verify: Option<PathBuf>,
    /// Windows only. Send one reviewed channel 1 Program Change.
    #[arg(long,requires_all=["selection_id","muted","confirm_clean","confirm_pc_map","out"])]
    execute: bool,
    #[arg(long, requires = "execute")]
    selection_id: Option<String>,
    /// Confirm monitoring is muted.
    #[arg(long, requires = "execute")]
    muted: bool,
    /// Confirm no unsaved edits or competing device clients.
    #[arg(long, requires = "execute")]
    confirm_clean: bool,
    /// Confirm an isolated H90 and linear channel 1 mapping with PC 0 for slot 1.
    #[arg(long, requires = "execute")]
    confirm_pc_map: bool,
    /// New private folder for the selection journal.
    #[arg(long, requires = "execute")]
    out: Option<PathBuf>,
}

fn verify(
    selection: &rigzen_core::h90::install::Selection<'_>,
    dir: &Path,
    slot: u8,
) -> Result<Value> {
    let (log, feedback) = rig_install::recorded_recall(dir, slot)?;
    let mut result = selection.verify(&log)?;
    result["feedback"] = feedback;
    result["offline_verification"] = true.into();
    Ok(result)
}

impl Select {
    pub(crate) fn run(self) -> Result<Value> {
        let bytes = read(&self.source)?;
        let prior = archive::checked(&self.playlist)?.installation_playlist()?;
        let first = self
            .return_trial
            .as_deref()
            .map(|dir| -> Result<_> {
                let intent: Value = serde_json::from_slice(&archive::member(dir, "intent.json")?)?;
                let slot: u8 = serde_json::from_value(intent["slot"].clone())?;
                ensure!(
                    (1..=99).contains(&slot) && intent["pair_trial"] == "recall_trial",
                    "expected an H90 trial recall journal"
                );
                Ok(rig_install::recorded_recall(dir, slot)?.0)
            })
            .transpose()?;
        let review = || {
            if self.trial_h90_pair || first.is_some() {
                let trial = rigzen_core::h90::install::PairTrial::parse(&bytes)?;
                return match &first {
                    Some(log) => trial.return_selection(&prior, log, self.slot),
                    None => trial.selection(&prior, self.slot),
                };
            }
            let source = Source::parse(&bytes)?;
            Installer::source(&source, &Default::default(), Some(self.slot))?
                .h90_selection(&prior, self.slot)
        };
        let selection = review()?;
        if let Some(dir) = self.verify {
            return verify(&selection, &dir, self.slot);
        }
        if !self.execute {
            return Ok(selection.preview().clone());
        }
        let id = self.selection_id.context("missing selection ID")?;
        let out = self.out.context("missing selection journal")?;
        ensure!(
            selection.preview()["selection_id"] == id,
            "stale H90 selection review"
        );
        #[cfg(windows)]
        {
            // Keep an exclusive claim even if a fresh folder name is used.
            let full = std::path::absolute(&out)?;
            let parent = full.parent().context("missing output parent")?;
            let marker = parent.join(format!("h90-select-{id}.attempt.json"));
            ensure!(
                !marker.try_exists()?,
                "previous H90 selection attempt recorded. Inspect state without resending"
            );
            selection.deliver(
                &id,
                self.muted,
                self.confirm_clean,
                self.confirm_pc_map,
                |permit| crate::live::h90_role(permit, &out, &marker),
            )?;
            let checked = review()?;
            let mut observed = verify(&checked, &out, self.slot)?;
            observed["offline_verification"] = false.into();
            Ok(observed)
        }
        #[cfg(not(windows))]
        {
            let _ = out;
            anyhow::bail!("live H90 selection requires native Windows")
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    #[test]
    fn cannot_execute_a_replay_or_skip_a_single_confirmation() {
        let parse = |more: &[&str]| {
            crate::Cli::try_parse_from(
                [
                    "rigzen",
                    "h90-select",
                    "program.json",
                    "--playlist",
                    "target",
                    "--slot",
                    "8",
                ]
                .into_iter()
                .chain(more.iter().copied()),
            )
        };
        assert!(parse(&[]).is_ok());
        assert!(parse(&["--trial-h90-pair"]).is_ok());
        assert!(parse(&["--return-trial", "journal"]).is_ok());
        assert!(parse(&["--trial-h90-pair", "--return-trial", "journal"]).is_err());
        assert!(parse(&["--verify", "journal"]).is_ok());
        let live = [
            "--execute",
            "--selection-id",
            "id",
            "--muted",
            "--confirm-clean",
            "--confirm-pc-map",
            "--out",
            "run",
        ];
        assert!(parse(&live).is_ok());
        assert!(parse(&[&live[..], &["--verify", "journal"]].concat()).is_err());
        for i in [0..1, 1..3, 3..4, 4..5, 5..6, 6..8] {
            let mut incomplete = live.to_vec();
            incomplete.drain(i);
            assert!(parse(&incomplete).is_err());
        }
    }
}
