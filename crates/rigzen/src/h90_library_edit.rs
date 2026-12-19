//! One library-bound working trial. No caller-supplied frame, address,
//! current value, starting archive, or alternate selection is accepted.
use crate::{archive, h90_factory, read, rig_install};
use anyhow::{Context, Result, ensure};
use clap::Args;
use rigzen_core::h90::{
    install::{ParameterTrial, RecallObservation, RestoredLibrary, WorkingObservation},
    tone::{NativeDraft, NativeLibrary},
};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Args)]
pub(crate) struct Edit {
    /// The saved Hall A + Thru series draft including an explicit Mod Level.
    source: PathBuf,
    /// Private factory library used to compile this draft.
    #[arg(long)]
    library: PathBuf,
    /// Original reviewed outward library selection journal.
    #[arg(long)]
    selection: PathBuf,
    /// Whole-number Hall A Mod Level.
    #[arg(long, value_parser=clap::value_parser!(u8).range(1..=100))]
    level: u8,
    /// Replay this first trial before repeating or reversing it.
    #[arg(long)]
    first_edit: Option<PathBuf>,
    /// Check this delivery offline against the expected trial.
    #[arg(long, conflicts_with = "execute")]
    verify: Option<PathBuf>,
    /// Windows only. Authorize only this unsaved working edit.
    #[arg(long, requires_all=["approve","muted","out"])]
    execute: bool,
    /// Exact edit_id from the offline review.
    #[arg(long, requires = "execute")]
    approve: Option<String>,
    /// Confirm muted monitoring, no other clients and an idle pedal.
    #[arg(long, requires = "execute")]
    muted: bool,
    /// New private delivery journal. A zero-write repeat creates no journal.
    #[arg(long, requires = "execute")]
    out: Option<PathBuf>,
}

fn level(path: &Path) -> Result<u8> {
    let review: Value = serde_json::from_slice(&archive::member(path, "review.json")?)?;
    Ok(serde_json::from_value(review["to"].clone())?)
}

fn receipt(path: &Path, mut verified: Value, required: bool) -> Result<Value> {
    verified["offline_verification"] = false.into();
    if crate::h90_library_create::result_recorded(path)? {
        ensure!(
            archive::member(path, "result.json")? == serde_json::to_vec_pretty(&verified)?,
            "H90 working receipt differs from independently replayed evidence"
        );
    } else {
        ensure!(
            !required,
            "a recorded H90 working receipt is required to continue this trial"
        );
        verified["reconstructed_from_observations"] = true.into();
    }
    verified["offline_verification"] = true.into();
    Ok(verified)
}

fn replay(
    path: &Path,
    trial: &ParameterTrial<'_>,
    after: &WorkingObservation,
    required: bool,
) -> Result<(Vec<u8>, Value)> {
    ensure!(
        path.symlink_metadata()?.is_dir()
            && archive::member(path, "review.json")? == serde_json::to_vec_pretty(trial.review())?,
        "H90 working journal differs from this reviewed edit"
    );
    let events = archive::member(path, "events.syx")?;
    let report = receipt(path, trial.verify(after, &events)?, required)?;
    Ok((events, report))
}

fn next<'a>(
    draft: &NativeDraft,
    selection: &RecallObservation,
    selection_dir: &Path,
    forward: &Path,
    current: &'a WorkingObservation,
    desired: u8,
) -> Result<ParameterTrial<'a>> {
    let start = archive::checked(&selection_dir.join("after"))?.working_observation()?;
    let first = draft.library_edit(selection, &start, level(forward)?)?;
    let (events, _) = replay(forward, &first, current, true)?;
    first.library_followup(current, &events, desired)
}

/// Only a replayed original selection, forward movement and exact reversal
/// can authorize review of a return with the edit marker still present.
pub(crate) fn restored(
    draft: &NativeDraft,
    selection: &RecallObservation,
    selection_dir: &Path,
    forward: &Path,
    reverse: &Path,
) -> Result<RestoredLibrary> {
    let current = archive::checked(&forward.join("after"))?.working_observation()?;
    let trial = next(
        draft,
        selection,
        selection_dir,
        forward,
        &current,
        level(reverse)?,
    )?;
    let after = archive::checked(&reverse.join("after"))?.working_observation()?;
    let (events, _) = replay(reverse, &trial, &after, true)?;
    trial.library_restored(&after, &events)
}

impl Edit {
    pub(crate) fn run(self) -> Result<Value> {
        let intent: Value =
            serde_json::from_slice(&archive::member(&self.selection, "intent.json")?)?;
        let slot: u8 = serde_json::from_value(intent["slot"].clone())?;
        ensure!(
            (1..=99).contains(&slot) && intent["library_trial"] == "recall",
            "expected an outward H90 library selection journal"
        );
        let (selection, _) = rig_install::recorded_recall(&self.selection, slot)?;
        let library = h90_factory::load(&self.library, selection.before.device_profile()?)?;
        let draft = NativeLibrary::new(&library)?.compile(&read(&self.source)?, None)?;
        let prior = self.first_edit.as_ref().unwrap_or(&self.selection);
        let checked = archive::checked(&prior.join("after"))?;
        let current = checked.working_observation()?;
        let trial = match self.first_edit {
            None => draft.library_edit(&selection, &current, self.level)?,
            Some(path) => next(
                &draft,
                &selection,
                &self.selection,
                &path,
                &current,
                self.level,
            )?,
        };
        if let Some(path) = self.verify {
            let after = archive::checked(&path.join("after"))?.working_observation()?;
            let (_, report) = replay(&path, &trial, &after, false)?;
            return Ok(report);
        }
        if !self.execute {
            return Ok(trial.review().clone());
        }
        let id = self.approve.context("missing H90 edit approval")?;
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
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };

    #[test]
    fn both_hall_deliveries_need_exact_regular_receipts_to_continue() -> anyhow::Result<()> {
        let dir = std::env::temp_dir().join(format!(
            "rigzen-hall-receipt-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
        ));
        fs::create_dir(&dir)?;
        let path = dir.join("result.json");
        let report = serde_json::json!({"verification":{"original_position_restored":true}});
        let check = |required| super::receipt(&dir, report.clone(), required);
        assert!(check(true).is_err());
        assert_eq!(check(false)?["reconstructed_from_observations"], true);
        let mut expected = report.clone();
        expected["offline_verification"] = false.into();
        fs::write(&path, serde_json::to_vec_pretty(&expected)?)?;
        assert_eq!(check(true)?["offline_verification"], true);
        fs::write(&path, serde_json::to_vec(&expected)?)?;
        assert!(check(false).is_err() && check(true).is_err());
        expected["verification"]["original_position_restored"] = false.into();
        fs::write(&path, serde_json::to_vec_pretty(&expected)?)?;
        assert!(check(false).is_err() && check(true).is_err());
        fs::remove_file(&path)?;
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("absent", &path)?;
            assert!(check(false).is_err() && check(true).is_err());
            fs::remove_file(&path)?;
        }
        fs::create_dir(&path)?;
        assert!(check(false).is_err() && check(true).is_err());
        fs::remove_dir(&path)?;
        fs::remove_dir(&dir)?;
        Ok(())
    }

    #[test]
    fn require_review_muting_and_one_complete_selection() {
        let base = [
            "rigzen",
            "h90-library-edit",
            "hall.yaml",
            "--library",
            "library",
            "--selection",
            "outward",
            "--level",
        ];
        let live = ["--execute", "--muted", "--out", "trial", "--approve", "id"];
        let parse = |level, more: &[&str]| {
            Cli::try_parse_from(base.into_iter().chain([level]).chain(more.iter().copied()))
        };
        assert!(parse("50", &[]).is_ok());
        assert!(parse("50", &live).is_ok());
        for level in ["0", "100.5", "101", "-1"] {
            assert!(parse(level, &[]).is_err());
        }
        for i in 0..live.len() {
            let mut partial = live.to_vec();
            partial.remove(i);
            assert!(parse("50", &partial).is_err());
        }
        assert!(parse("25", &["--first-edit", "forward", "--verify", "reverse"]).is_ok());
        let mut conflict = live.to_vec();
        conflict.extend(["--verify", "review"]);
        assert!(parse("25", &conflict).is_err());
    }
}
