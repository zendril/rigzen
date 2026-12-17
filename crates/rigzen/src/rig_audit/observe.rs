//! The only live branch is an explicitly requested, read-only, operator-led
//! check. A new run records six reads. Each H90 read sits between two
//! independently checked observations of the same QC scene.
use super::Inputs;
use crate::{Device, archive, live};
use anyhow::{Context, Result, ensure};
use clap::Args;
use rigzen_core::{capture::Qc, digest, h90::install::Playlist, source::ManualAnchor};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    io::{self, IsTerminal, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Args)]
pub(crate) struct Observe {
    #[command(flatten)]
    inputs: Inputs,
    /// Start an interactive pair of QC/H90/QC read-only checks. Never select, edit or save.
    #[arg(long,requires_all=["check_id","out"])]
    observe: bool,
    /// Exact ID from the offline manual pairing review.
    #[arg(long, requires = "observe")]
    check_id: Option<String>,
    /// New private session folder, separate from earlier observations.
    #[arg(long, requires = "observe")]
    out: Option<PathBuf>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Read {
    start_us: u64,
    end_us: u64,
    archive_sha256: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u8,
    previous_sha256: String,
    confirmation: String,
    confirmed_us: u64,
    qc_start: Read,
    h90: Read,
    qc_end: Read,
}

fn now() -> Result<u64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_micros()
        .try_into()?)
}

impl Record {
    fn validate(&self, previous: &[u8], statement: &str, earliest: u64) -> Result<()> {
        ensure!(
            self.version == 1
                && self.previous_sha256 == digest(previous)
                && self.confirmation == statement,
            "observation record belongs to another review, phase or choice"
        );
        let q = &self.qc_start;
        let h = &self.h90;
        let last = &self.qc_end;
        ensure!(
            earliest < self.confirmed_us
                && self.confirmed_us <= q.start_us
                && q.start_us < q.end_us
                && q.end_us <= h.start_us
                && h.start_us < h.end_us
                && h.end_us <= last.start_us
                && last.start_us < last.end_us,
            "QC and H90 observations are missing, overlapping or out of order"
        );
        Ok(())
    }
}

struct Bracket {
    start: Qc,
    active: Playlist,
    end: Qc,
    record: Record,
    bytes: Vec<u8>,
}

fn read(folder: &Path, device: Device) -> Result<Read> {
    let start_us = now()?;
    live::read(
        device,
        Some(folder),
        matches!(device, Device::H90),
        true,
        None,
    )?;
    let end_us = now()?;
    Ok(Read {
        start_us,
        end_us,
        archive_sha256: archive::fingerprint(folder)?,
    })
}

fn observe(
    dir: &Path,
    previous: &[u8],
    statement: &str,
    first: impl FnOnce(&Qc) -> Result<()>,
) -> Result<()> {
    eprint!(
        "Type {statement} once the selection is complete and both devices are idle. Press Enter alone to stop.\n> "
    );
    io::stderr().flush()?;
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    ensure!(line.trim() == statement, "manual observation cancelled");
    record_series(dir, previous, statement, first)
}

// Create only the two fixed children before review.json seals the root.
// The regular staging guard remains in force for all user-selected paths.
fn prepare_manual(dir: &Path, review: &[u8]) -> Result<()> {
    crate::stage::create(dir)?;
    for phase in ["before", "after"] {
        crate::stage::create(&dir.join(phase))?;
    }
    crate::write_new(&dir.join("review.json"), review)?;
    Ok(())
}

fn empty_session(dir: &Path) -> Result<()> {
    ensure!(
        dir.symlink_metadata()?.is_dir() && std::fs::read_dir(dir)?.next().is_none(),
        "observation needs an empty regular session directory"
    );
    Ok(())
}

fn record_series(
    dir: &Path,
    previous: &[u8],
    statement: &str,
    first: impl FnOnce(&Qc) -> Result<()>,
) -> Result<()> {
    let confirmed_us = now()?;
    empty_session(dir)?;
    let start = dir.join("qc-start");
    let qc_start = read(&start, Device::Qc)?;
    first(&archive::checked(&start)?.qc()?)?;
    let h90 = read(&dir.join("h90"), Device::H90)?;
    let qc_end = read(&dir.join("qc-end"), Device::Qc)?;
    let data = serde_json::to_vec_pretty(&Record {
        version: 1,
        previous_sha256: digest(previous),
        confirmation: statement.into(),
        confirmed_us,
        qc_start,
        h90,
        qc_end,
    })?;
    crate::write_new(&dir.join("observations.json"), &data)
}

fn bracket(dir: &Path, previous: &[u8], statement: &str, earliest: u64) -> Result<Bracket> {
    ensure!(
        dir.symlink_metadata()?.is_dir(),
        "missing observation folder"
    );
    let bytes = archive::member(dir, "observations.json")?;
    let record: Record = serde_json::from_slice(&bytes)?;
    record.validate(previous, statement, earliest)?;
    let checked = |part: &str, stamp: &Read| -> Result<archive::Checked> {
        let data = archive::checked(&dir.join(part))?;
        ensure!(
            data.fingerprint == stamp.archive_sha256,
            "observation changed after recording"
        );
        Ok(data)
    };
    let qc = |part: &str, stamp: &Read| -> Result<Qc> {
        let q = checked(part, stamp)?.qc()?;
        q.check_read_window(stamp.start_us, stamp.end_us)?;
        Ok(q)
    };
    Ok(Bracket {
        start: qc("qc-start", &record.qc_start)?,
        active: checked("h90", &record.h90)?.installation_playlist()?,
        end: qc("qc-end", &record.qc_end)?,
        record,
        bytes,
    })
}

/// A separate, read-only inventory can be reviewed against different
/// source collections. It cannot stand in for either manual pairing step.
pub(crate) fn inventory(dir: &Path, read_devices: bool) -> Result<(Qc, Playlist, Qc, String)> {
    let purpose = b"rigzen.rig-survey.v1";
    let choice = "READ ONLY SURVEY";
    if read_devices {
        ensure!(
            cfg!(windows),
            "a new combined survey requires native Windows"
        );
        crate::stage::create(dir)?;
        record_series(dir, purpose, choice, |_| Ok(()))?;
    }
    let b = bracket(dir, purpose, choice, 0)?;
    Ok((b.start, b.active, b.end, digest(&b.bytes)))
}

/// Both paths re-read the same evidence. The observer only adds new files
/// and asks the operator to perform the declared manual steps.
pub(super) fn check_manual(anchor: ManualAnchor, dir: &Path, live: bool) -> Result<Value> {
    let review = serde_json::to_vec_pretty(anchor.review())?;
    let scene = anchor.review()["manual_scene"]
        .as_str()
        .context("missing scene")?
        .to_owned();
    let slot = anchor.review()["manual_slot"]
        .as_u64()
        .context("missing program")?;
    let load = anchor.review()["program_before_manual_selection"]
        .as_u64()
        .context("missing initial program")?;
    let first = format!("SCENE {scene}");
    let second = format!("PROGRAM {slot}");
    let before = dir.join("before");
    let after = dir.join("after");
    if live {
        ensure!(
            io::stdin().is_terminal(),
            "manual verification needs an interactive terminal"
        );
        prepare_manual(dir, &review)?;
    }
    ensure!(
        dir.symlink_metadata()?.is_dir() && archive::member(dir, "review.json")? == review,
        "manual observation review mismatch"
    );
    if live {
        eprintln!(
            "On the reviewed QC preset with H90 program {load} active, select Scene {scene} now. Leave the H90 alone."
        );
        observe(&before, &review, &first, |q| anchor.check_first(q))?;
    }
    let a = bracket(&before, &review, &first, 0)?;
    let pre = anchor.before(&a.start, &a.active, a.end)?;
    if live {
        eprintln!(
            "Verified Scene {scene} and H90 program {load}. Leave the QC alone and manually select H90 program {slot} now."
        );
        observe(&after, &a.bytes, &second, |q| pre.check_first(q))?;
    }
    let b = bracket(&after, &a.bytes, &second, a.record.qc_end.end_us)?;
    let mut result = pre.after(&b.start, &b.active, &b.end)?;
    result["host_read_windows_checked"] = true.into();
    result["operator_reported_manual_selection"] = true.into();
    result["final_record_sha256"] = digest(&b.bytes).into();
    Ok(result)
}

impl Observe {
    pub(crate) fn run(self) -> Result<Value> {
        let verified = self.inputs.verify(None)?;
        if !self.observe {
            return Ok(verified.anchor.review().clone());
        }
        let id = self.check_id.context("missing observation review")?;
        ensure!(
            verified.anchor.review()["check_id"] == id,
            "manual observation review changed"
        );
        let folder = self.out.context("missing observation directory")?;
        let checked = check_manual(verified.anchor, &folder, true)?;
        crate::write_new(
            &folder.join("result.json"),
            &serde_json::to_vec_pretty(&checked)?,
        )?;
        Ok(checked)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    #[test]
    fn manual_session_can_open_both_phases_without_unsealing_the_review() -> Result<()> {
        let root =
            std::env::temp_dir().join(format!("rigzen-manual-{}-{}", std::process::id(), now()?));
        prepare_manual(&root, b"sealed")?;
        for part in ["before", "after"] {
            let child = root.join(part);
            empty_session(&child)?;
            crate::write_new(&child.join("observations.json"), b"record")?;
            assert!(empty_session(&child).is_err());
        }
        assert!(prepare_manual(&root, b"changed").is_err());
        assert!(crate::stage::create(&root.join("extra")).is_err());
        assert!(prepare_manual(&root.join("before/sub"), b"changed").is_err());
        assert_eq!(archive::member(&root, "review.json")?, b"sealed");
        for phase in ["before", "after"] {
            let folder = root.join(phase);
            std::fs::remove_file(folder.join("observations.json"))?;
            std::fs::remove_dir(folder)?;
        }
        std::fs::remove_file(root.join("review.json"))?;
        std::fs::remove_dir(root)?;
        Ok(())
    }

    #[test]
    fn only_a_separate_explicit_interactive_request_can_start_observation() {
        let cli = |args: &[&str]| {
            crate::Cli::try_parse_from(
                [
                    "rigzen",
                    "rig-observe",
                    "source.json",
                    "--evidence",
                    "index.json",
                ]
                .iter()
                .chain(args)
                .copied(),
            )
        };
        assert!(cli(&[]).is_ok());
        assert!(cli(&["--out", "x", "--check-id", "id"]).is_err());
        assert!(cli(&["--observe", "--out", "x"]).is_err());
        assert!(cli(&["--observe", "--check-id", "id", "--out", "x"]).is_ok());
    }
    #[test]
    fn observations_bind_to_their_predecessor_and_cannot_overlap() {
        let mark = |i| Read {
            start_us: i,
            end_us: i + 1,
            archive_sha256: "synthetic".into(),
        };
        let mut r = Record {
            version: 1,
            previous_sha256: digest(b"first"),
            confirmed_us: 11,
            confirmation: "PROGRAM 3".into(),
            qc_start: mark(12),
            h90: mark(14),
            qc_end: mark(16),
        };
        assert!(r.validate(b"first", "PROGRAM 3", 10).is_ok());
        assert!(r.validate(b"first", "PROGRAM 3", 11).is_err());
        assert!(r.validate(b"other", "PROGRAM 3", 10).is_err());
        assert!(r.validate(b"first", "PROGRAM 2", 10).is_err());
        r.h90.end_us = 17;
        assert!(r.validate(b"first", "PROGRAM 3", 10).is_err());
    }
}
