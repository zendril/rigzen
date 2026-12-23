//! An exact, one-position H90 initialization. Ordinary create and live save
//! still reject occupied slots. No user-supplied program can be imported here.
use crate::{archive, stage, write_new};
use anyhow::{Context, Result, ensure};
use clap::Args;
use rigzen_core::h90::install::{Initialization, Playlist};
use serde_json::Value;
use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
};

#[derive(Args)]
#[command(group(clap::ArgGroup::new("init_delivery")
    .args(["execute","approve","confirm_replace","confirm_clean","muted","out"])
    .multiple(true)
    .conflicts_with_all(["verify","after","simulate","reference","reference_slot"])))]
pub(crate) struct Init {
    /// Complete private H90 target capture, including all 99 saved programs.
    #[arg(long)]
    playlist: PathBuf,
    /// One inactive destination. Its saved contents will be lost on execution.
    #[arg(long, value_parser=clap::value_parser!(u8).range(1..=99))]
    slot: u8,
    /// New private preview directory. Reuse the exact directory for execution.
    #[arg(long, required_unless_present_any=["simulate","verify"],conflicts_with_all=["verify","after"])]
    stage: Option<PathBuf>,
    /// Rehearse without a device. If given, --stage must already exist.
    #[arg(long, conflicts_with_all=["verify","after"])]
    simulate: bool,
    /// Optional earlier complete capture to cross-check the empty encoding offline.
    #[arg(long, requires = "reference_slot", conflicts_with = "verify")]
    reference: Option<PathBuf>,
    /// Known INIT position from --reference. It never supplies a program to send.
    #[arg(long, requires="reference",conflicts_with="verify",value_parser=clap::value_parser!(u8).range(1..=99))]
    reference_slot: Option<u8>,
    /// Recompute evidence offline from a run and its original playlist.
    #[arg(long)]
    verify: Option<PathBuf>,
    /// Separate complete capture when post-import readback was interrupted.
    #[arg(long, requires = "verify")]
    after: Option<PathBuf>,
    /// Experimental Windows operation. Replace one program with INIT once.
    #[arg(long,requires_all=["stage","approve","confirm_replace","confirm_clean","muted","out"])]
    execute: bool,
    /// Exact init_id from the staged preview.
    #[arg(long, requires = "execute")]
    approve: Option<String>,
    /// Permanently replace the reviewed program at this exact slot.
    #[arg(long, requires = "execute")]
    confirm_replace: bool,
    /// Confirm no unsaved edits, other clients or competing controllers.
    #[arg(long, requires = "execute")]
    confirm_clean: bool,
    /// Confirm isolated monitoring.
    #[arg(long, requires = "execute")]
    muted: bool,
    /// New private run directory for backup, intent, response and readback.
    #[arg(long, requires = "execute")]
    out: Option<PathBuf>,
}

fn load(dir: &Path) -> Result<Playlist> {
    archive::checked(dir)?.installation_playlist()
}

fn checked<'a>(target: &'a Playlist, slot: u8, path: &Path) -> Result<Initialization<'a>> {
    ensure!(
        path.symlink_metadata()?.is_dir(),
        "expected private INIT directory"
    );
    let candidate = archive::member(path, "candidate.pgm90")?;
    let plan = Initialization::prepare(target, slot, Some(&candidate))?;
    ensure!(
        archive::member(path, "init.json")? == serde_json::to_vec_pretty(plan.preview())?,
        "H90 initialization review changed"
    );
    Ok(plan)
}

fn optional_member(dir: &Path, name: &str) -> Result<Option<Vec<u8>>> {
    match dir.join(name).symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        other => {
            other?;
            Ok(Some(archive::member(dir, name)?))
        }
    }
}

fn verify(target: &Playlist, slot: u8, run: &Path, after: Option<&Path>) -> Result<Value> {
    let plan = checked(target, slot, run)?;
    let before = load(&run.join("before"))?;
    let intent = archive::member(run, "intent.json")?;
    let response = optional_member(run, "response.syx")?;
    let recorded = run.join("after");
    let path = if let Some(other) = after {
        ensure!(
            matches!(recorded.symlink_metadata(),Err(e) if e.kind()==ErrorKind::NotFound),
            "do not replace recorded H90 INIT observations"
        );
        other
    } else {
        &recorded
    };
    let mut report = plan.verify(&before, &intent, &load(path)?, response.as_deref())?;
    if let Some(receipt) = optional_member(run, "result.json")? {
        ensure!(
            receipt == serde_json::to_vec_pretty(&report)?,
            "H90 INIT receipt differs from observed state"
        );
    }
    report["offline_verification"] = true.into();
    report["device_access"] = false.into();
    Ok(report)
}

impl Init {
    pub(crate) fn run(self) -> Result<Value> {
        let target = load(&self.playlist)?;
        if let Some(run) = self.verify {
            return verify(&target, self.slot, &run, self.after.as_deref());
        }
        let existing = self.execute || self.simulate;
        let plan = match self.stage.as_deref() {
            Some(folder) if existing => checked(&target, self.slot, folder)?,
            _ => Initialization::prepare(&target, self.slot, None)?,
        };
        if !self.execute {
            let mut report = plan.preview().clone();
            report["rehearsal"] = plan.simulate()?;
            if let Some(dir) = self.reference {
                report["reference"] = plan.compare_reference(
                    &load(&dir)?,
                    self.reference_slot.context("missing reference slot")?,
                )?;
            }
            if let Some(folder) = self.stage
                && !existing
            {
                stage::create(&folder)?;
                write_new(&folder.join("candidate.pgm90"), plan.candidate())?;
                write_new(
                    &folder.join("init.json"),
                    &serde_json::to_vec_pretty(plan.preview())?,
                )?;
                checked(&target, self.slot, &folder)?;
            }
            return Ok(report);
        }
        let folder = self.stage.context("missing H90 INIT review")?;
        ensure!(
            !folder.join("before").try_exists()? && !folder.join("intent.json").try_exists()?,
            "an H90 run is not a review directory"
        );
        let attempt = self
            .playlist
            .canonicalize()?
            .parent()
            .context("missing playlist parent")?
            .join(format!("h90-init-{}.attempt.json", plan.attempt_id()));
        ensure!(
            !attempt.try_exists()?,
            "H90 initialization already attempted. Inspect its journal without retrying"
        );
        let permit = plan.authorize(
            &self.approve.context("missing H90 INIT approval")?,
            self.confirm_replace,
            self.muted,
            self.confirm_clean,
        )?;
        let out = self.out.context("missing H90 INIT run directory")?;
        #[cfg(windows)]
        {
            crate::live::h90_init(permit, &out, &attempt)
        }
        #[cfg(not(windows))]
        {
            let _ = (out, permit);
            anyhow::bail!("experimental H90 initialization requires native Windows")
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    #[test]
    fn initialization_keeps_offline_modes_and_explicit_replacement_separate() {
        let base = ["rigzen", "h90-init", "--playlist", "target", "--slot", "94"];
        let parse = |more: &[&str]| crate::Cli::try_parse_from(base.iter().chain(more).copied());
        assert!(parse(&[]).is_err());
        assert!(parse(&["--stage", "preview"]).is_ok());
        assert!(parse(&["--simulate"]).is_ok());
        assert!(
            parse(&[
                "--simulate",
                "--stage",
                "preview",
                "--reference",
                "saved",
                "--reference-slot",
                "2"
            ])
            .is_ok()
        );
        assert!(parse(&["--simulate", "--reference", "saved"]).is_err());
        assert!(parse(&["--simulate", "--reference-slot", "2"]).is_err());
        assert!(parse(&["--verify", "run", "--after", "capture"]).is_ok());
        assert!(parse(&["--simulate", "--verify", "run"]).is_err());
        assert!(parse(&["--simulate", "--after", "capture"]).is_err());
        assert!(parse(&["--stage", "preview", "--confirm-replace"]).is_err());
        assert!(parse(&["--simulate", "--confirm-replace"]).is_err());
        assert!(parse(&["--verify", "run", "--muted"]).is_err());
        assert!(parse(&["--verify", "run", "--reference-slot", "2"]).is_err());
        assert!(parse(&["--stage", "preview", "--after", "capture"]).is_err());
        for n in ["0", "100"] {
            assert!(
                crate::Cli::try_parse_from(
                    base[..5].iter().chain([n, "--simulate"].iter()).copied()
                )
                .is_err()
            );
        }
        let execute = [
            "--stage",
            "preview",
            "--execute",
            "--approve",
            "id",
            "--confirm-clean",
            "--confirm-replace",
            "--muted",
            "--out",
            "run",
        ];
        assert!(parse(&execute).is_ok());
        for i in [0, 2, 3, 5, 6, 7, 8] {
            let mut args = execute.to_vec();
            args.drain(i..i + if [0, 3, 8].contains(&i) { 2 } else { 1 });
            assert!(parse(&args).is_err());
        }
        for extra in [
            &["--simulate"][..],
            &["--verify", "run"],
            &["--reference", "saved", "--reference-slot", "2"],
        ] {
            assert!(parse(&[&execute[..], extra].concat()).is_err());
        }
    }
}
