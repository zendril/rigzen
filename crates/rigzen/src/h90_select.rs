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
    #[arg(
        required_unless_present = "reload_matching",
        conflicts_with = "reload_matching"
    )]
    source: Option<PathBuf>,
    /// Reload the marked active program only if all comparable settings match its save.
    #[arg(long, conflicts_with_all = ["trial_h90_pair","return_trial","confirm_clean"])]
    reload_matching: bool,
    /// Private, device-bound H90 archive with 99 saved programs.
    #[arg(long)]
    playlist: PathBuf,
    /// Check an exact library draft against a saved native program. Does not import it.
    #[arg(long, conflicts_with_all=["reload_matching","trial_h90_pair"])]
    library: Option<PathBuf>,
    /// Non-INIT position. Must be inactive except with --reload-matching.
    #[arg(long,value_parser=clap::value_parser!(u8).range(1..=99))]
    slot: u8,
    /// Select a separately trialed series pair from an exact draft and saved archive.
    #[arg(long, conflicts_with = "return_trial")]
    trial_h90_pair: bool,
    /// Return to the original slot after verifying this first trial recall journal.
    #[arg(long)]
    return_trial: Option<PathBuf>,
    /// Verify the original library edit when returning from a reversed trial.
    #[arg(long,requires_all=["library","return_trial","reverse_edit"])]
    forward_edit: Option<PathBuf>,
    /// Verify the matching reversal including the final working readback.
    #[arg(long,requires_all=["library","return_trial","forward_edit"])]
    reverse_edit: Option<PathBuf>,
    /// Ordered journals proving exact restoration or the interrupted pre-delay exercise.
    #[arg(long,requires_all=["library","return_trial"],conflicts_with_all=["forward_edit","reverse_edit"])]
    live_history: Vec<PathBuf>,
    /// Replay a complete selection journal offline.
    #[arg(long, conflicts_with = "execute")]
    verify: Option<PathBuf>,
    /// Windows only. Send one reviewed channel 1 Program Change.
    #[arg(long,requires_all=["selection_id","muted","h90_selection_consent","confirm_pc_map","out"])]
    execute: bool,
    #[arg(long, requires = "execute")]
    selection_id: Option<String>,
    /// Confirm monitoring is muted.
    #[arg(long, requires = "execute")]
    muted: bool,
    /// Confirm no unsaved edits or competing device clients.
    #[arg(long, requires = "execute", group = "h90_selection_consent")]
    confirm_clean: bool,
    /// Discard only the verified stopped SP2016 pre-delay exercise on return.
    #[arg(long,requires_all=["execute","live_history","return_trial","library"], group="h90_selection_consent")]
    discard_interrupted_pre_delay: bool,
    /// Accept loss of possible unreported changes on this exact same-slot reload.
    #[arg(long, requires_all = ["execute","reload_matching"], conflicts_with = "source", group = "h90_selection_consent")]
    discard_unreported_edits: bool,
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
    let (log, feedback) = if selection.preview()["pair_trial"] == "recall_trial" {
        rig_install::recorded_trial(dir, slot)?
    } else if selection.preview()["library_trial"] == "recall" {
        rig_install::recorded_library(dir, slot)?
    } else {
        rig_install::recorded_recall(dir, slot)?
    };
    let mut result = selection.verify(&log)?;
    result["feedback"] = feedback;
    result["offline_verification"] = true.into();
    if !crate::h90_library_create::result_recorded(dir)? {
        result["reconstructed_from_observations"] = true.into();
    }
    Ok(result)
}

impl Select {
    fn check_return_feedback(&self, feedback: &Value) -> Result<()> {
        // A live history must start from the same verified recall as h90-live,
        // including a return that discards a stopped pre-delay exercise.
        if !self.live_history.is_empty() {
            crate::h90_live::require_recall_feedback(feedback)?;
        }
        Ok(())
    }

    pub(crate) fn run(self) -> Result<Value> {
        let bytes = self.source.as_deref().map(read).transpose()?;
        let prior = archive::checked(&self.playlist)?.installation_playlist()?;
        let library_draft = self
            .library
            .as_deref()
            .map(|root| -> Result<_> {
                let library = crate::h90_factory::load(root, prior.device_profile()?)?;
                rigzen_core::h90::tone::NativeLibrary::new(&library)?.compile(
                    &crate::h90_live::original(
                        bytes.as_deref().context("expected H90 library draft")?,
                    )?,
                    None,
                )
            })
            .transpose()?;
        let first = self
            .return_trial
            .as_deref()
            .map(|dir| -> Result<_> {
                let intent: Value = serde_json::from_slice(&archive::member(dir, "intent.json")?)?;
                let slot: u8 = serde_json::from_value(intent["slot"].clone())?;
                if library_draft.is_some() {
                    ensure!(
                        (1..=99).contains(&slot) && intent["library_trial"] == "recall",
                        "expected an outward H90 library selection journal"
                    );
                    let (log, feedback) = rig_install::recorded_library(dir, slot)?;
                    self.check_return_feedback(&feedback)?;
                    return Ok(log);
                }
                ensure!(
                    (1..=99).contains(&slot) && intent["pair_trial"] == "recall_trial",
                    "expected an H90 trial recall journal"
                );
                Ok(rig_install::recorded_trial(dir, slot)?.0)
            })
            .transpose()?;
        let restored = if self.live_history.is_empty() {
            self.forward_edit
                .as_deref()
                .map(|forward| {
                    crate::h90_library_edit::restored(
                        library_draft.as_ref().context("missing trial definition")?,
                        first.as_ref().context("missing trial selection")?,
                        self.return_trial
                            .as_deref()
                            .context("missing selection directory")?,
                        forward,
                        self.reverse_edit
                            .as_deref()
                            .context("missing verified reversal")?,
                    )
                })
                .transpose()?
        } else {
            Some(crate::h90_live::restored(
                library_draft.as_ref().context("missing live H90 draft")?,
                first.as_ref().context("missing live H90 selection")?,
                self.return_trial
                    .as_deref()
                    .context("missing H90 recall directory")?,
                &self.live_history,
            )?)
        };
        let review = || {
            if let Some(draft) = &library_draft {
                if let Some(proof) = &restored {
                    return draft.library_restored_return(
                        &prior,
                        first.as_ref().context("missing trial selection")?,
                        self.slot,
                        proof,
                    );
                }
                return match &first {
                    Some(log) => draft.library_return(&prior, log, self.slot),
                    None => draft.library_selection(&prior, self.slot),
                };
            }
            if self.reload_matching {
                return rigzen_core::h90::install::Selection::reload_matching(&prior, self.slot);
            }
            let bytes = bytes.as_deref().context("expected an H90 source")?;
            if self.trial_h90_pair || first.is_some() {
                let trial = rigzen_core::h90::install::PairTrial::parse(bytes)?;
                return match &first {
                    Some(log) => trial.return_selection(&prior, log, self.slot),
                    None => trial.selection(&prior, self.slot),
                };
            }
            let source = Source::parse(bytes)?;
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
        ensure!(
            self.discard_interrupted_pre_delay
                == (selection.preview()["discard_interrupted_pre_delay"] == true),
            "interrupted pre-delay consent must match the reviewed H90 return"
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
            if self.discard_interrupted_pre_delay {
                selection.discard_interrupted_pre_delay(
                    &id,
                    self.muted,
                    self.confirm_pc_map,
                    |permit| crate::live::h90_role(permit, &out, &marker),
                )?;
            } else if self.reload_matching {
                selection.reload(
                    &id,
                    self.muted,
                    self.discard_unreported_edits,
                    self.confirm_pc_map,
                    |permit| crate::live::h90_role(permit, &out, &marker),
                )?;
            } else {
                selection.deliver(
                    &id,
                    self.muted,
                    self.confirm_clean,
                    self.confirm_pc_map,
                    |permit| crate::live::h90_role(permit, &out, &marker),
                )?;
            }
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
    use serde_json::json;

    #[test]
    fn live_returns_require_both_outward_notifications_even_for_discard() {
        let parse = |args: &[&str]| {
            let cli = crate::Cli::try_parse_from(
                [
                    "rigzen",
                    "h90-select",
                    "pair.yaml",
                    "--library",
                    "examples",
                    "--playlist",
                    "target",
                    "--slot",
                    "8",
                    "--return-trial",
                    "selection",
                ]
                .into_iter()
                .chain(args.iter().copied()),
            )
            .unwrap();
            let crate::Command::H90Select(select) = cli.command else {
                unreachable!()
            };
            select
        };
        assert!(parse(&[]).check_return_feedback(&json!(null)).is_ok());
        let live = parse(&["--live-history", "edit"]);
        let discard = parse(&[
            "--live-history",
            "edit",
            "--execute",
            "--selection-id",
            "id",
            "--muted",
            "--confirm-pc-map",
            "--discard-interrupted-pre-delay",
            "--out",
            "run",
        ]);
        for request in [live, discard] {
            for missing in [
                json!(null),
                json!({"working_body_match":true}),
                json!({"property_value_match":true}),
                json!({"working_body_match":true,"property_value_match":false}),
                json!({"working_body_match":false,"property_value_match":true}),
            ] {
                assert!(request.check_return_feedback(&missing).is_err());
            }
            let matched = json!({"working_body_match":true,"property_value_match":true});
            assert!(request.check_return_feedback(&matched).is_ok());
        }
    }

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
        let library = |args: &[&str]| parse(&[&["--library", "examples"][..], args].concat());
        assert!(library(&[]).is_ok());
        assert!(library(&["--return-trial", "first"]).is_ok());
        let reversed = [
            "--return-trial",
            "first",
            "--forward-edit",
            "one",
            "--reverse-edit",
            "two",
        ];
        assert!(library(&reversed).is_ok());
        assert!(parse(&reversed).is_err());
        assert!(library(&reversed[2..]).is_err());
        assert!(library(&reversed[..4]).is_err());
        assert!(library(&["--return-trial", "first", "--reverse-edit", "two"]).is_err());
        assert!(library(&["--verify", "run"]).is_ok());
        assert!(library(&["--return-trial", "first", "--verify", "return"]).is_ok());
        assert!(library(&["--trial-h90-pair"]).is_err());
        assert!(library(&["--reload-matching"]).is_err());
        assert!(library(&["--stage", "candidate"]).is_err());
        assert!(library(&["--approve", "create_id"]).is_err());
        assert!(parse(&["--library"]).is_err());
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
        assert!(library(&live).is_ok());
        assert!(library(&[&live[..], &["--return-trial", "first"]].concat()).is_ok());
        assert!(library(&[&live[..], &["--verify", "run"]].concat()).is_err());
        let mut discard = live;
        discard[4] = "--discard-interrupted-pre-delay";
        let interrupted = ["--return-trial", "first", "--live-history", "failed"];
        assert!(library(&[&discard[..], &interrupted[..]].concat()).is_ok());
        assert!(library(&discard).is_err());
        assert!(parse(&[&discard[..], &interrupted[..]].concat()).is_err());
        assert!(library(&[&discard[..], &interrupted[..], &["--confirm-clean"]].concat()).is_err());
        assert!(library(&[&discard[..], &interrupted[..2]].concat()).is_err());
        let reload = |more: &[&str]| {
            crate::Cli::try_parse_from(
                [
                    "rigzen",
                    "h90-select",
                    "--reload-matching",
                    "--playlist",
                    "target",
                    "--slot",
                    "8",
                ]
                .into_iter()
                .chain(more.iter().copied()),
            )
        };
        assert!(reload(&[]).is_ok());
        assert!(reload(&live).is_err());
        assert!(reload(&["program.json"]).is_err());
        assert!(reload(&["--trial-h90-pair"]).is_err());
        assert!(reload(&["--return-trial", "old"]).is_err());
        assert!(reload(&["--library", "examples"]).is_err());
        let mut discard = live;
        discard[4] = "--discard-unreported-edits";
        assert!(reload(&discard).is_ok());
        assert!(parse(&discard).is_err());
        assert!(library(&discard).is_err());
        assert!(reload(&[&live[..4], &live[5..]].concat()).is_err());
        assert!(parse(&[&live[..], &["--verify", "journal"]].concat()).is_err());
        for i in [0..1, 1..3, 3..4, 4..5, 5..6, 6..8] {
            let mut incomplete = live.to_vec();
            incomplete.drain(i);
            assert!(parse(&incomplete).is_err());
            assert!(library(&incomplete).is_err());
        }
    }
}
