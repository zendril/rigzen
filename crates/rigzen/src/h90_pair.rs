//! One review binds both candidates. Derive role order from the source,
//! never from numeric slot order or a caller-supplied instruction list.
use crate::{
    archive,
    source::install::{Input, playlist_capture, read_slots},
};
use anyhow::{Context, Result, ensure};
use clap::Args;
use rigzen_core::h90::install::{Pair, PairInput, PairObservation, PairReceipt, Policy};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Args)]
pub(crate) struct Install {
    #[command(flatten)]
    input: Input,
    /// H90 target capture immediately before either import.
    #[arg(long)]
    playlist: PathBuf,
    /// Both one-based slots declared in the source, comma-separated or repeated.
    #[arg(long,required=true,value_delimiter=',',value_parser=clap::value_parser!(u8).range(1..=99))]
    allow_slot: Vec<u8>,
    /// Reviewed INIT SHA-256, or two slot=SHA entries in ascending order separated by a comma.
    #[arg(long)]
    init_sha256: String,
    /// Joint h90-plan staging folder for the selected paired preset.
    #[arg(
        long,
        required_unless_present = "load_stage",
        conflicts_with = "load_stage"
    )]
    stage: Option<PathBuf>,
    /// Verify a previous paired run offline.
    #[arg(long,requires="pair_id",conflicts_with_all=["load_stage","execute"])]
    verify: Option<PathBuf>,
    /// Inspect the last intent using a separate post-interruption target capture. No retry.
    #[arg(long,requires="verify",conflicts_with_all=["load_working","manual_working"])]
    after: Option<PathBuf>,
    /// Audit two independent operations offline. First individual stage.
    #[arg(long,requires_all=["manual_stage","load_run","manual_run"],conflicts_with_all=["execute","pair_id"])]
    load_stage: Option<PathBuf>,
    /// Second individual stage, for offline audit.
    #[arg(long, requires = "load_stage")]
    manual_stage: Option<PathBuf>,
    /// First individual import journal, for offline audit.
    #[arg(long, requires = "load_stage")]
    load_run: Option<PathBuf>,
    /// Second individual import journal, for offline audit.
    #[arg(long, requires = "load_stage")]
    manual_run: Option<PathBuf>,
    /// Check both observations against the last saved playlist during offline verification.
    #[arg(long, requires = "manual_working", conflicts_with = "execute")]
    load_working: Option<PathBuf>,
    /// A second target archive, with the manual role active.
    #[arg(long, requires = "load_working", conflicts_with = "execute")]
    manual_working: Option<PathBuf>,
    /// Windows only. Permit exactly the two reviewed new programs. No automatic recalls.
    #[arg(long,requires_all=["stage","pair_id","confirm_clean","out"])]
    execute: bool,
    /// Exact pair ID from the joint preview.
    #[arg(long)]
    pair_id: Option<String>,
    /// Confirm no unsaved changes, other clients closed and the rig idle.
    #[arg(long, requires = "execute")]
    confirm_clean: bool,
    /// New private folder for the pair and both single-operation journals.
    #[arg(long, requires = "execute")]
    out: Option<PathBuf>,
}

pub(crate) fn observation(folder: &Path) -> Result<PairObservation> {
    observed_after(folder, &folder.join("after"))
}

fn observed_after(folder: &Path, after: &Path) -> Result<PairObservation> {
    ensure!(
        folder.symlink_metadata()?.is_dir(),
        "expected a private H90 creation journal"
    );
    Ok(PairObservation {
        preview: archive::member(folder, "create.json")?,
        before: playlist_capture(&folder.join("before"))?,
        intent: archive::member(folder, "intent.json")?,
        after: playlist_capture(after)?,
        response: match folder.join("response.syx").symlink_metadata() {
            Ok(_) => Some(archive::member(folder, "response.syx")?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        },
    })
}

impl Install {
    fn prepare(&self) -> Result<(Pair, [u8; 2])> {
        let source = self.input.open()?;
        let slots = source.h90_pair_order()?;
        let policy = Policy {
            allowed: self.allow_slot.iter().copied().collect(),
            init_sha256: Some(self.init_sha256.clone()),
        };
        ensure!(
            self.allow_slot.len() == 2 && policy.allowed == slots.into(),
            "allow exactly the two declared roles"
        );
        let input = if let Some(stage) = &self.stage {
            PairInput::Joint(read_slots(stage, &slots)?)
        } else {
            PairInput::Historical([
                read_slots(
                    self.load_stage.as_deref().context("missing first stage")?,
                    &slots[..1],
                )?,
                read_slots(
                    self.manual_stage
                        .as_deref()
                        .context("missing second stage")?,
                    &slots[1..],
                )?,
            ])
        };
        Ok((
            source.h90_pair(&playlist_capture(&self.playlist)?, &policy, input)?,
            slots,
        ))
    }

    pub(crate) fn run(&self) -> Result<Value> {
        let (pair, slots) = self.prepare()?;
        let mut result = if self.load_stage.is_some() {
            pair.verify(|slot| {
                observation(
                    if slot == slots[0] {
                        self.load_run.as_deref()
                    } else {
                        self.manual_run.as_deref()
                    }
                    .context("missing historical journal")?,
                )
            })?
        } else if self.execute || self.verify.is_some() {
            let id = self.pair_id.as_deref().context("missing pair ID")?;
            ensure!(pair.review()["pair_id"] == id, "stale H90 pair ID");
            if let Some(dir) = &self.verify {
                ensure!(
                    dir.symlink_metadata()?.is_dir()
                        && archive::member(dir, "pair.json")?
                            == serde_json::to_vec_pretty(pair.review())?,
                    "H90 pair review changed"
                );
                if let Some(later) = &self.after {
                    let [first, second] = slots.map(|s| dir.join(format!("slot-{s:02}")));
                    if second.join("intent.json").try_exists()? {
                        return pair.reconcile(
                            Some(&observation(&first)?),
                            &observed_after(&second, later)?,
                        );
                    }
                    return pair.reconcile(None, &observed_after(&first, later)?);
                }
                pair.verify(|slot| observation(&dir.join(format!("slot-{slot:02}"))))?
            } else {
                self.execute_pair(pair, id)?
            }
        } else {
            ensure!(
                self.pair_id.is_none() && self.load_working.is_none(),
                "pair ID and recall checks need an installation or verification"
            );
            return Ok(pair.review().clone());
        };
        if let (Some(load), Some(manual)) = (&self.load_working, &self.manual_working) {
            result = result.with_recalls(&playlist_capture(load)?, &playlist_capture(manual)?)?;
        }
        Ok(result.report().clone())
    }

    #[cfg(windows)]
    fn execute_pair(&self, pair: Pair, id: &str) -> Result<PairReceipt> {
        ensure!(
            self.execute && self.confirm_clean,
            "require explicit execution and a clean idle rig"
        );
        let out = self.out.as_deref().context("missing journal directory")?;
        let stage = self.stage.as_deref().context("missing reviewed stage")?;
        Self::execute_reviewed(pair, id, out, stage)
    }

    /// Both callers have confirmed a clean idle rig and an exact review.
    #[cfg(windows)]
    pub(crate) fn execute_reviewed(
        pair: Pair,
        id: &str,
        out: &Path,
        stage: &Path,
    ) -> Result<PairReceipt> {
        let stage = stage.canonicalize()?;
        let parent = stage.parent().context("missing stage parent")?;
        let marker = parent.join(format!("h90-pair-{id}.attempt.json"));
        ensure!(
            !marker.try_exists()?,
            "pair already attempted. Inspect the earlier journals"
        );
        // Keep all journals and attempt records outside the sealed stage.
        let destination = out.parent().context("missing run parent")?;
        let destination = if destination.as_os_str().is_empty() {
            Path::new(".")
        } else {
            destination
        };
        ensure!(
            !destination.canonicalize()?.starts_with(&stage),
            "choose a run folder outside the H90 stage"
        );
        crate::stage::create(out)?;
        let data = serde_json::to_vec_pretty(pair.review())?;
        crate::write_new(&out.join("pair.json"), &data)?;
        crate::write_new(&marker, &data)?;
        ensure!(
            archive::member(out, "pair.json")? == data && crate::read(&marker)? == data,
            "failed to preserve H90 pair review"
        );
        let receipt=pair.deliver(id,true,|slot,permit|{
            let child=permit.record()["create_id"].as_str().context("missing H90 operation ID")?;
            let attempt=parent.join(format!("h90-{child}.attempt.json"));
            ensure!(!attempt.try_exists()?,"individual H90 attempt already recorded");
            let dir=out.join(format!("slot-{slot:02}"));
            crate::live::h90_create(permit,&dir,&attempt)?;
            observation(&dir)
        }).context("H90 pair incomplete. Review the individual journals. Do not retry or restore automatically")?;
        crate::write_new(
            &out.join("result.json"),
            &serde_json::to_vec_pretty(receipt.report())?,
        )
        .context("both saves checked. Recompute with --verify instead of resending")?;
        Ok(receipt)
    }

    #[cfg(not(windows))]
    fn execute_pair(&self, _pair: Pair, _id: &str) -> Result<PairReceipt> {
        anyhow::bail!("experimental H90 pair creation requires native Windows")
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;
    #[test]
    fn independent_audits_and_delivery_are_disjoint() {
        let base = [
            "rigzen",
            "h90-install",
            "source.json",
            "--playlist",
            "before",
            "--allow-slot",
            "12",
            "--allow-slot",
            "7",
            "--init-sha256",
            "digest",
        ];
        let stage = ["--stage", "joint"];
        let historical = [
            "--load-stage",
            "first",
            "--load-run",
            "a",
            "--manual-stage",
            "second",
            "--manual-run",
            "b",
        ];
        let execute = [
            "--execute",
            "--pair-id",
            "review",
            "--confirm-clean",
            "--out",
            "run",
        ];
        let parse = |sets: &[&[&str]]| {
            crate::Cli::try_parse_from(
                base.iter()
                    .copied()
                    .chain(sets.iter().flat_map(|s| s.iter().copied())),
            )
        };
        assert!(parse(&[&stage]).is_ok());
        assert!(parse(&[&historical]).is_ok());
        assert!(parse(&[&historical[..6]]).is_err());
        assert!(parse(&[&stage, &execute]).is_ok());
        assert!(parse(&[&stage, &execute, &["--verify", "previous"]]).is_err());
        assert!(parse(&[&historical, &execute]).is_err());
        assert!(
            parse(&[
                &stage,
                &execute,
                &["--manual-working", "active", "--load-working", "active"]
            ])
            .is_err()
        );
    }
}
