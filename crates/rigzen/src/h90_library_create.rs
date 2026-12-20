//! File boundary for an experimental, single-slot H90 library import.
//! Only execution with an existing reviewed stage can reach MIDI.
use crate::{archive, h90_factory, read, stage, write_new};
use anyhow::{Context, Result, ensure};
use clap::Args;
use rigzen_core::h90::install::{LibraryCreation, Playlist};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Args)]
pub(crate) struct Create {
    /// The exact YAML or JSON H90 library draft.
    draft: PathBuf,
    /// Verified H90 target archive with the complete playlist and effect directory.
    #[arg(long)]
    playlist: PathBuf,
    /// Private library captured from the same target.
    #[arg(long)]
    library: PathBuf,
    /// Inactive, verified INIT position, 1 through 99.
    #[arg(long, value_parser=clap::value_parser!(u8).range(1..=99))]
    slot: u8,
    /// New private review folder for preview. Reuse it unchanged for execution.
    #[arg(long, required_unless_present_any=["simulate", "verify"])]
    stage: Option<PathBuf>,
    /// Rehearse in memory. With --stage, check an existing review.
    #[arg(long, conflicts_with_all=["execute", "verify"])]
    simulate: bool,
    /// Recompute the evidence in an existing run offline.
    #[arg(long, conflicts_with = "execute")]
    verify: Option<PathBuf>,
    /// Windows only. Import once with no overwrite, retry or recall.
    #[arg(long, requires_all=["stage", "approve", "muted", "confirm_clean", "out"])]
    execute: bool,
    /// Exact create_id from the offline preview.
    #[arg(long, requires = "execute")]
    approve: Option<String>,
    /// Confirm monitoring is muted.
    #[arg(long, requires = "execute")]
    muted: bool,
    /// Confirm no unsaved edits or competing clients. Keep the pedal idle.
    #[arg(long, requires = "execute")]
    confirm_clean: bool,
    /// New private folder for the candidate, journal and both complete captures.
    #[arg(long, requires = "execute")]
    out: Option<PathBuf>,
}

pub(crate) fn check_files(folder: &Path, review: &LibraryCreation<'_>) -> Result<()> {
    ensure!(
        folder.symlink_metadata()?.is_dir()
            && archive::member(folder, "candidate.pgm90")? == review.candidate()
            && archive::member(folder, "create.json")?
                == serde_json::to_vec_pretty(review.preview())?,
        "H90 library review changed"
    );
    Ok(())
}

pub(crate) fn attempt(stage: &Path, id: &str) -> Result<PathBuf> {
    // The claim survives a new --out location and copies of the stage
    // under the same parent. Journal::journal uses create_new for races.
    ensure!(
        !stage.join("before").try_exists()? && !stage.join("intent.json").try_exists()?,
        "supply the original H90 review folder with --stage"
    );
    let path = stage.canonicalize()?;
    Ok(path
        .parent()
        .context("expected a private H90 stage")?
        .join(format!("h90-library-{id}.attempt.json")))
}

/// Only an absent receipt may be reconstructed. A symlink, unreadable entry
/// or non-file is never a missing result, including for a selection journal.
pub(crate) fn result_recorded(run: &Path) -> Result<bool> {
    match run.join("result.json").symlink_metadata() {
        Ok(meta) => {
            ensure!(meta.is_file(), "unexpected H90 receipt type");
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

pub(crate) fn check_receipt(run: &Path, receipt: &mut Value) -> Result<()> {
    if result_recorded(run)? {
        ensure!(
            archive::member(run, "result.json")? == serde_json::to_vec_pretty(receipt)?,
            "H90 library receipt differs from recorded evidence"
        );
    } else {
        receipt["reconstructed_from_observations"] = true.into();
    }
    Ok(())
}

pub(crate) struct ImportLog {
    pub before: Playlist,
    pub intent: Vec<u8>,
    pub after: Playlist,
    pub response: Vec<u8>,
}

pub(crate) fn observed(
    review: &LibraryCreation<'_>,
    run: &Path,
    marker: Option<&Path>,
) -> Result<ImportLog> {
    check_files(run, review)?;
    let before = archive::checked(&run.join("before"))?.installation_playlist()?;
    let after = archive::checked(&run.join("after"))?.installation_playlist()?;
    let intent = archive::member(run, "intent.json")?;
    if let Some(path) = marker {
        ensure!(
            path.symlink_metadata()?.is_file() && read(path)? == intent,
            "H90 library attempt and run differ"
        );
    }
    Ok(ImportLog {
        before,
        intent,
        after,
        response: archive::member(run, "response.syx")?,
    })
}

/// Keep the verified successor in memory for a subsequent offline selection.
pub(crate) fn replay(
    review: &LibraryCreation<'_>,
    run: &Path,
    marker: Option<&Path>,
) -> Result<(Value, Playlist)> {
    let ImportLog {
        before,
        intent,
        after,
        response,
    } = observed(review, run, marker)?;
    let mut receipt = review.verify(&before, &intent, &after, &response)?;
    check_receipt(run, &mut receipt)?;
    receipt["offline_verification"] = true.into();
    receipt["device_access"] = false.into();
    Ok((receipt, after))
}

pub(crate) fn stage_review(dir: &Path, review: &LibraryCreation<'_>) -> Result<()> {
    review.simulate()?;
    stage::create(dir)?;
    write_new(&dir.join("candidate.pgm90"), review.candidate())?;
    write_new(
        &dir.join("create.json"),
        &serde_json::to_vec_pretty(review.preview())?,
    )?;
    Ok(())
}

impl Create {
    pub(crate) fn run(self) -> Result<Value> {
        let target = archive::checked(&self.playlist)?.installation_playlist()?;
        let library = h90_factory::load(&self.library, target.device_profile()?)?;
        let source = read(&self.draft)?;
        let prepare =
            |native| LibraryCreation::prepare(&target, &library, &source, self.slot, native);
        let stage = self.stage.as_deref();
        if !self.execute && !self.simulate && self.verify.is_none() {
            let dir = stage.context("supply an H90 review folder")?;
            if !dir.try_exists()? {
                stage_review(dir, &prepare(None)?)?;
            }
        }
        let candidate = stage
            .or(self.verify.as_deref())
            .map(|dir| {
                ensure!(
                    dir.symlink_metadata()?.is_dir(),
                    "expected a private H90 review folder"
                );
                archive::member(dir, "candidate.pgm90")
            })
            .transpose()?;
        let review = prepare(candidate)?;
        let id = review.preview()["create_id"]
            .as_str()
            .context("missing H90 review ID")?;
        let marker = stage
            .map(|dir| {
                check_files(dir, &review)?;
                attempt(dir, id)
            })
            .transpose()?;
        if self.simulate {
            return review.simulate();
        }
        if let Some(run) = self.verify {
            return Ok(replay(&review, &run, marker.as_deref())?.0);
        }
        let marker = marker.context("expected a reviewed H90 stage")?;
        ensure!(
            !marker.try_exists()?,
            "H90 library import already attempted. Use --verify without resending"
        );
        if !self.execute {
            return Ok(review.preview().clone());
        }
        let approval = self.approve.context("missing H90 library approval")?;
        let permit = review.authorize(&approval, self.muted, self.confirm_clean)?;
        let out = self.out.context("missing H90 library run folder")?;
        #[cfg(windows)]
        {
            crate::live::h90_library_create(permit, &out, &marker)?;
            let verify = || -> Result<Value> {
                let dir = stage.context("missing H90 review folder")?;
                let review = prepare(Some(archive::member(dir, "candidate.pgm90")?))?;
                check_files(dir, &review)?;
                ensure!(
                    review.preview()["create_id"] == approval,
                    "H90 library review changed"
                );
                let (mut result, _) = replay(&review, &out, Some(&marker))?;
                result["offline_verification"] = false.into();
                result["device_access"] = true.into();
                result["simulated"] = false.into();
                result["saved"] = true.into();
                result["submission_count"] = 1.into();
                Ok(result)
            };
            verify().context("H90 library run could not be reverified. Do not retry")
        }
        #[cfg(not(windows))]
        {
            let _ = (out, permit);
            anyhow::bail!("H90 library creation requires native Windows")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };

    #[test]
    fn only_an_absent_result_can_be_reconstructed() -> Result<()> {
        let run = std::env::temp_dir().join(format!(
            "rigzen-library-receipt-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
        ));
        fs::create_dir(&run)?;
        let file = run.join("result.json");
        let expected = serde_json::json!({"saved_readback_verified":true});
        let mut missing = expected.clone();
        check_receipt(&run, &mut missing)?;
        assert_eq!(missing["reconstructed_from_observations"], true);
        assert!(!file.try_exists()?);
        fs::create_dir(&file)?;
        assert!(check_receipt(&run, &mut expected.clone()).is_err());
        fs::remove_dir(&file)?;
        write_new(&file, &serde_json::to_vec_pretty(&expected)?)?;
        let mut exact = expected.clone();
        check_receipt(&run, &mut exact)?;
        assert_eq!(exact, expected);
        assert!(check_receipt(&run, &mut missing).is_err());
        fs::write(&file, serde_json::to_vec(&expected)?)?;
        assert!(check_receipt(&run, &mut exact).is_err());
        fs::remove_file(file)?;
        fs::remove_dir(run)?;
        Ok(())
    }

    #[test]
    fn rehearsal_and_replay_cannot_authorize_a_save() {
        let parse = |more: &[&str]| {
            crate::Cli::try_parse_from(
                [
                    "rigzen",
                    "h90-library-create",
                    "draft.yaml",
                    "--playlist",
                    "target",
                    "--library",
                    "examples",
                    "--slot",
                    "13",
                ]
                .into_iter()
                .chain(more.iter().copied()),
            )
        };
        assert!(parse(&[]).is_err());
        assert!(parse(&["--stage", "private"]).is_ok());
        assert!(parse(&["--simulate"]).is_ok());
        assert!(parse(&["--verify", "run"]).is_ok());
        assert!(parse(&["--simulate", "--verify", "run"]).is_err());
        let live = [
            "--stage",
            "private",
            "--execute",
            "--approve",
            "review",
            "--muted",
            "--confirm-clean",
            "--out",
            "run",
        ];
        assert!(parse(&live).is_ok());
        for skip in [0..2, 2..3, 3..5, 5..6, 6..7, 7..9] {
            let mut incomplete = live.to_vec();
            incomplete.drain(skip);
            assert!(parse(&incomplete).is_err());
        }
        for invalid in [
            &["--simulate"][..],
            &["--verify", "run"],
            &["--overwrite"],
            &["--recall"],
        ] {
            assert!(parse(&[live.as_slice(), invalid].concat()).is_err());
        }
    }
}
