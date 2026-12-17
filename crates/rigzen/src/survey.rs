//! One whole-collection inventory prior to choosing trial destinations.
//! Default to checked files only. No device selections or sends other than
//! fixed read queries are available through this command.
use crate::{archive, rig_audit, source::install::Input};
use anyhow::{Context, Result};
use clap::Args;
use serde_json::Value;
use std::path::PathBuf;

#[derive(Args)]
#[command(group(clap::ArgGroup::new("survey_mode").required(true).args(["before","read","verify"])))]
pub(crate) struct Survey {
    /// Complete original collection index, including unused and shared H90 programs.
    collection: PathBuf,
    /// First QC target archive.
    #[arg(long,requires_all=["check","playlist"])]
    before: Option<PathBuf>,
    /// Second matching QC target archive.
    #[arg(long, requires = "before")]
    check: Option<PathBuf>,
    /// Full H90 target archive.
    #[arg(long, requires = "before")]
    playlist: Option<PathBuf>,
    /// Explicit Windows read-only QC, H90 and QC survey into a new private folder.
    #[arg(long, value_name = "NEW_FOLDER")]
    read: Option<PathBuf>,
    /// Reopen a read-only survey and verify the recorded order and all archives.
    #[arg(long, value_name = "FOLDER")]
    verify: Option<PathBuf>,
}

impl Survey {
    pub(crate) fn run(self) -> Result<Value> {
        let installer = Input::whole(self.collection).open()?;
        let read = self.read.is_some();
        let (first, active, second, record) = if let Some(dir) = self.read.or(self.verify) {
            let (first, active, second, hash) = rig_audit::inventory(&dir, read)?;
            (first, active, second, Some(hash))
        } else {
            let start = archive::checked(&self.before.context("missing first QC target")?)?.qc()?;
            let end = archive::checked(&self.check.context("missing later QC target")?)?.qc()?;
            let playlist = archive::checked(&self.playlist.context("missing H90 target")?)?
                .installation_playlist()?;
            (start, playlist, end, None)
        };
        let mut report = installer.survey(&first, &second, &active)?;
        report["offline_only"] = (!read).into();
        report["host_read_windows_checked"] = record.is_some().into();
        report["read_record_sha256"] = record.into();
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;
    #[test]
    fn opening_files_cannot_be_combined_with_a_hardware_survey() {
        let parse = |args: &[&str]| {
            crate::Cli::try_parse_from(
                ["rigzen", "rig-survey", "collection.json"]
                    .into_iter()
                    .chain(args.iter().copied()),
            )
        };
        let files = [
            "--before",
            "first",
            "--check",
            "second",
            "--playlist",
            "programs",
        ];
        assert!(parse(&files).is_ok());
        assert!(parse(&["--read", "fresh"]).is_ok());
        assert!(parse(&["--verify", "old"]).is_ok());
        assert!(parse(&[]).is_err());
        assert!(parse(&files[..4]).is_err());
        for extra in [
            &["--before", "old"][..],
            &["--check", "other"],
            &["--playlist", "target"],
            &["--verify", "old"],
            &files,
        ] {
            let mut cmd = vec!["--read", "fresh"];
            cmd.extend_from_slice(extra);
            assert!(parse(&cmd).is_err(), "{cmd:?}");
        }
    }
}
