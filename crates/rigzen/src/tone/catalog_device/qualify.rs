//! Standalone, reversible qualification. A prepared journal with any
//! uncertain delivery stays closed to edits, save, discard and retries.
use super::*;
use crate::{live, qc_build};
use rigzen_core::tone::catalog_session::QualifiedSidechain;
use std::collections::BTreeSet;

pub(crate) const DIR: &str = "sidechain-trial";

#[derive(Args)]
pub struct QualifySidechain {
    /// Unmodified, newly placed two-block catalog session on a vacant position.
    #[arg(long)]
    session: PathBuf,
    #[arg(long)]
    catalog: PathBuf,
    /// Original matching model trial evidence. Repeat as needed.
    #[arg(long, required = true)]
    evidence: Vec<PathBuf>,
    /// Check the current QC without writes unless --muted and --approve are both given.
    #[arg(long)]
    device: bool,
    /// The exact reviewed build_id for this trial and position.
    #[arg(long,requires_all=["device","muted"])]
    approve: Option<String>,
    /// Confirm monitoring is muted for both selector requests.
    #[arg(long,requires_all=["device","approve"])]
    muted: bool,
    /// Confirm both QC XLR outputs are physically disconnected.
    #[arg(long)]
    xlr_disconnected: bool,
    /// Confirm connected QC headphones cannot play.
    #[arg(long)]
    headphones_off: bool,
}

impl QualifySidechain {
    pub(in crate::tone) fn run(self) -> Result<Value> {
        let catalog = verified_snapshot(Some(&self.catalog), None, self.evidence)?
            .context("missing sidechain qualification catalog")?;
        ensure!(
            !reopen::exists(&self.session)?,
            "a sidechain trial requires a new vacant-grid journal"
        );
        let journal = Journal::open(&self.session, &catalog)?;
        journal.editing()?;
        ensure!(journal.count()? == 1, "qualify only the initial placement");
        let isolation = Monitoring {
            xlr_disconnected: self.xlr_disconnected,
            headphones_off: self.headphones_off,
        }
        .declarations();
        let trial = journal.reload(1)?.sidechain_trial(&catalog, isolation)?;
        let mut report = trial.review().clone();
        report["device_access"] = self.device.into();
        report["device_writes"] = 0.into();
        report["freshly_checked"] = self.device.into();
        let Some(id) = self.approve else {
            if self.device {
                trial.preflight(&transport::observe(
                    Some(journal.position),
                    isolation,
                    &catalog,
                )?)?;
            }
            return Ok(report);
        };
        ensure!(
            self.device && self.muted && report["build_id"] == id,
            "stale or unapproved QC sidechain trial"
        );
        let fresh = transport::observe(Some(journal.position), isolation, &catalog)?;
        let permit = trial.authorize(&id, &fresh)?;
        let dir = self.session.join(DIR);
        stage::create(&dir)?;
        transport::build(&dir.join("phase"), permit, isolation)?;
        let final_read = transport::observe(Some(journal.position), isolation, &catalog)?;
        live::save_vacant(&final_read, &dir.join("verified"))?;
        let proof = replay(&dir, &catalog, journal.reload(1)?, false)?;
        write_checked(
            &dir,
            "result.json",
            &serde_json::to_vec_pretty(proof.receipt())?,
        )?;
        let mut result = checked(&dir, &catalog, journal.reload(1)?)?
            .receipt()
            .clone();
        result["device_access"] = true.into();
        result["device_writes"] = 2.into();
        Ok(result)
    }
}

/// Accept only a complete local trial directory. A result file or a
/// favorable status alone cannot establish any editing permission.
pub(crate) fn import_sidechain_trial(
    catalog: &mut Catalog,
    dir: &Path,
    ordinary: &[PathBuf],
) -> Result<()> {
    use rigzen_core::tone::catalog_session::SidechainTrial;
    let phase = dir.join(DIR).join("phase");
    let saved: Value = serde_json::from_slice(&archive::member(&phase, "build.json")?)?;
    let indices = SidechainTrial::evidence_indices(catalog, &saved)?;
    let subset = indices
        .into_iter()
        .map(|i| {
            ordinary
                .get(i)
                .cloned()
                .context("missing QC trial directory")
        })
        .collect::<Result<Vec<_>>>()?;
    let source = crate::qc_catalog::ordinary_evidence(Catalog::load(&catalog.encode()?)?, &subset)?;
    let journal = Journal::open(dir, &source)?;
    ensure!(
        journal.count()? == 1,
        "expected a single QC placement before qualification"
    );
    let proof = checked(&dir.join(DIR), &source, journal.reload(1)?)?;
    let draft = journal.current(1)?;
    let discard = dir.join("discard");
    ensure!(
        qc_build::inspect_steps(&discard, false, true)? == 1,
        "sidechain qualification requires the complete one-step return to the blank grid"
    );
    // The guard remains held until all journal members have been read.
    let intent = archive::member(&discard, "build.json")?;
    let result = archive::member(&discard, "result.json")?;
    let before = qc_build::observation(&discard, 0)?;
    let after = qc_build::observation(&discard, 1)?;
    drop(journal);
    proof.import(catalog, &draft, &intent, &result, &before, &after)
}

pub(super) fn checked(
    dir: &Path,
    catalog: &Catalog,
    session: Session,
) -> Result<QualifiedSidechain> {
    replay(dir, catalog, session, true)
}

fn replay(
    dir: &Path,
    catalog: &Catalog,
    session: Session,
    complete: bool,
) -> Result<QualifiedSidechain> {
    let mut members = BTreeSet::from(["phase".into(), "verified".into()]);
    let rechecked = complete && dir.join("discard-check").try_exists()?;
    if complete {
        members.insert("result.json".into());
    }
    if rechecked {
        members.extend(["discard-check".into(), "discard-repeat".into()]);
    }
    ensure!(
        qc_build::members(dir)? == members,
        "incomplete sidechain trial. Do not retry"
    );
    let phase = dir.join("phase");
    let raw = archive::member(&phase, "build.json")?;
    let saved: Value = serde_json::from_slice(&raw)?;
    let isolation = serde_json::from_value(saved["isolation"].clone())?;
    let trial = session.sidechain_trial(catalog, isolation)?;
    check_steps(&phase, trial.review())?;
    let proof = trial.verify(
        &raw,
        &archive::member(&phase, "result.json")?,
        |i| qc_build::observation(&phase, i),
        vacant(&dir.join("verified"))?,
    )?;
    if complete {
        equal(
            dir,
            "result.json",
            &serde_json::to_vec_pretty(proof.receipt())?,
        )?;
    }
    if rechecked {
        return proof.recheck_for_discard(
            vacant(&dir.join("discard-check"))?,
            vacant(&dir.join("discard-repeat"))?,
        );
    }
    Ok(proof)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[derive(Parser)]
    struct Input {
        #[command(flatten)]
        args: QualifySidechain,
    }

    #[test]
    fn qualification_has_no_partial_approval_or_terminal_flags() {
        let parse = |args: &str| {
            Input::try_parse_from(
                [
                    "x",
                    "--session",
                    "s",
                    "--catalog",
                    "cat",
                    "--evidence",
                    "trial",
                ]
                .into_iter()
                .chain(args.split_whitespace()),
            )
        };
        assert!(parse("").is_ok());
        assert!(parse("--device").is_ok());
        assert!(parse("--device --muted --approve id").is_ok());
        for args in [
            "--muted",
            "--approve id",
            "--device --muted",
            "--device --approve id",
            "--name x",
            "--position 7",
            "--save",
        ] {
            assert!(parse(args).is_err(), "{args}");
        }
    }
}
