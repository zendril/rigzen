//! Single-program recall reuses the combined installer's readback and
//! notification checks. Neither verification nor preview can open MIDI.
use crate::{archive, read, rig_install};
use anyhow::{Context, Result, ensure};
use clap::Args;
use rigzen_core::source::{Installer, Source};
use serde_json::Value;
use std::path::{Path, PathBuf};
mod continuation;
use continuation::Continuation;
pub(crate) use continuation::{has_previous, position_origin, previous};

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
    /// Return only after a repeated selection with a truncated working notification.
    #[arg(long,requires_all=["return_trial","library","recheck"],conflicts_with_all=["after_return","trial_h90_pair","reload_matching","live_history","forward_edit","reverse_edit","discard_interrupted_pre_delay","discard_interrupted_position","discard_unreported_edits"])]
    return_after_incomplete_feedback: bool,
    /// Additional independent, complete H90 archive of the clean selected program.
    #[arg(long, requires = "return_after_incomplete_feedback")]
    recheck: Option<PathBuf>,
    /// Start a new audition of this same library program after a verified return.
    #[arg(long,requires_all=["library","previous_selection"],conflicts_with_all=["return_trial","reload_matching","trial_h90_pair","live_history","forward_edit","reverse_edit","discard_interrupted_pre_delay"])]
    after_return: Option<PathBuf>,
    /// Original outward selection closed by --after-return.
    #[arg(long, requires = "after_return", conflicts_with_all=["return_trial","reload_matching","trial_h90_pair"])]
    previous_selection: Option<PathBuf>,
    /// Ordered working journals between that outward selection and its return.
    #[arg(long, requires = "after_return", conflicts_with_all=["return_trial","reload_matching","trial_h90_pair"])]
    previous_history: Vec<PathBuf>,
    /// Verify the original library edit when returning from a reversed trial.
    #[arg(long,requires_all=["library","return_trial","reverse_edit"])]
    forward_edit: Option<PathBuf>,
    /// Verify the matching reversal including the final working readback.
    #[arg(long,requires_all=["library","return_trial","forward_edit"])]
    reverse_edit: Option<PathBuf>,
    /// Ordered journals proving exact restoration or a supported stopped exercise.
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
    /// Discard only the independently verified stopped timing position on return.
    #[arg(long,requires_all=["execute","live_history","return_trial","library"], group="h90_selection_consent")]
    discard_interrupted_position: bool,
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
    if selection.preview()["discard_interrupted_position"] == true
        || selection.preview()["return_after_incomplete_feedback"] == true
    {
        crate::h90_live::require_recall_feedback(&feedback)?;
    }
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
        ensure!(
            self.after_return.is_some() == self.previous_selection.is_some()
                && (self.previous_history.is_empty() || self.after_return.is_some())
                && (self.after_return.is_none()
                    || self.library.is_some()
                        && self.return_trial.is_none()
                        && self.live_history.is_empty()),
            "use --after-return with --library and --previous-selection for a new outward audition"
        );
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
        if self.return_after_incomplete_feedback || self.recheck.is_some() {
            return self.incomplete_feedback(
                library_draft
                    .as_ref()
                    .context("expected H90 library definition")?,
                &prior,
            );
        }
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
        let previous = library_draft
            .as_ref()
            .map(|draft| Continuation::inputs(&self, draft))
            .transpose()?
            .flatten();
        ensure!(
            previous.is_none() || self.forward_edit.is_none() && self.reverse_edit.is_none(),
            "use an ordered live history for repeated H90 auditions"
        );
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
                let bound = previous.as_ref().map(|p| &p.proof);
                return match &first {
                    Some(log) => {
                        draft.audition_return(&prior, log, self.slot, restored.as_ref(), bound)
                    }
                    None => draft.library_audition(&prior, self.slot, bound),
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
        if selection.preview()["discard_interrupted_position"] == true {
            continuation::position_claim(
                self.return_trial
                    .as_deref()
                    .context("missing original H90 recall")?,
                selection.preview(),
                self.out.as_deref(),
                self.verify.as_deref(),
            )?;
        }
        if let Some(dir) = self.verify {
            if let Some(bound) = &previous {
                bound.check(&dir, first.is_some())?;
            }
            return verify(&selection, &dir, self.slot);
        }
        if let Some(bound) = &previous {
            bound.unclaimed(selection.preview())?;
        }
        if !self.execute {
            return Ok(selection.preview().clone());
        }
        let id = self.selection_id.context("missing selection ID")?;
        let out = self.out.context("missing selection journal")?;
        if let Some(bound) = &previous {
            bound.destination(&out)?;
        }
        ensure!(
            selection.preview()["selection_id"] == id,
            "stale H90 selection review"
        );
        ensure!(
            self.discard_interrupted_pre_delay
                == (selection.preview()["discard_interrupted_pre_delay"] == true)
                && self.discard_interrupted_position
                    == (selection.preview()["discard_interrupted_position"] == true),
            "discard consent must match the reviewed stopped H90 exercise"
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
            } else if self.discard_interrupted_position {
                selection.discard_interrupted_position(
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
                    |permit| {
                        crate::live::guarded_h90_role(permit, &out, &marker, || {
                            if let Some(bound) = &previous
                                && first.is_none()
                            {
                                bound.record(
                                    &out,
                                    library_draft
                                        .as_ref()
                                        .context("missing H90 library draft")?,
                                )?;
                            }
                            Ok(())
                        })
                    },
                )?;
            }
            let checked = review()?;
            if let Some(bound) = &previous {
                bound.check(&out, first.is_some())?;
            }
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
            .map(drop)
        };
        assert!(parse(&[]).is_ok());
        assert!(parse(&["--trial-h90-pair"]).is_ok());
        assert!(parse(&["--return-trial", "journal"]).is_ok());
        assert!(parse(&["--trial-h90-pair", "--return-trial", "journal"]).is_err());
        assert!(parse(&["--verify", "journal"]).is_ok());
        let library = |args: &[&str]| parse(&[&["--library", "examples"][..], args].concat());
        assert!(library(&[]).is_ok());
        assert!(library(&["--return-trial", "first"]).is_ok());
        let next = [
            "--after-return",
            "back",
            "--previous-selection",
            "outward",
            "--previous-history",
            "edit",
            "--previous-history",
            "restore",
        ];
        assert!(library(&next).is_ok());
        assert!(library(&next[..4]).is_ok());
        assert!(parse(&next).is_err());
        assert!(library(&next[..2]).is_err());
        assert!(library(&next[2..]).is_err());
        assert!(library(&next[4..]).is_err());
        for conflict in [
            &["--return-trial", "other"][..],
            &["--execute"][..],
            &["--live-history", "edit"][..],
            &["--discard-interrupted-pre-delay"][..],
        ] {
            assert!(
                library(&[&next[..], conflict].concat()).is_err(),
                "{conflict:?}"
            );
        }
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
        let interrupted = [
            "--return-trial",
            "outward",
            "--return-after-incomplete-feedback",
            "--recheck",
            "separate",
        ];
        assert!(library(&interrupted).is_ok());
        assert!(library(&[&interrupted[..], &live[..]].concat()).is_ok());
        assert!(library(&[&interrupted[..], &["--verify", "back"]].concat()).is_ok());
        assert!(parse(&interrupted).is_err());
        assert!(library(&interrupted[2..]).is_err());
        assert!(library(&interrupted[..3]).is_err());
        assert!(library(&[&interrupted[..2], &interrupted[3..]].concat()).is_err());
        for conflict in [
            &["--live-history", "edit"][..],
            &["--after-return", "back", "--previous-selection", "outward"][..],
            &["--forward-edit", "edit", "--reverse-edit", "reverse"][..],
            &["--execute"][..],
        ] {
            assert!(library(&[&interrupted[..], conflict].concat()).is_err());
        }
        let mut discard = live;
        discard[4] = "--discard-interrupted-pre-delay";
        let interrupted = ["--return-trial", "first", "--live-history", "failed"];
        assert!(library(&[&discard[..], &interrupted[..]].concat()).is_ok());
        assert!(library(&discard).is_err());
        assert!(parse(&[&discard[..], &interrupted[..]].concat()).is_err());
        assert!(library(&[&discard[..], &interrupted[..], &["--confirm-clean"]].concat()).is_err());
        assert!(library(&[&discard[..], &interrupted[..2]].concat()).is_err());
        discard[4] = "--discard-interrupted-position";
        assert!(library(&[&discard[..], &interrupted[..]].concat()).is_ok());
        assert!(library(&discard).is_err());
        assert!(parse(&[&discard[..], &interrupted[..]].concat()).is_err());
        for other in [
            "--confirm-clean",
            "--discard-interrupted-pre-delay",
            "--discard-unreported-edits",
        ] {
            assert!(library(&[&discard[..], &interrupted[..], &[other]].concat()).is_err());
        }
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
            .map(drop)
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
