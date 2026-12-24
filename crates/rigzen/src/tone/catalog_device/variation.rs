//! One variation per child session. Require separate CREATE, original
//! and destination selection observations, all with their own intents.
use super::*;
use crate::{live, qc_build::members};
use rigzen_core::{
    qc::wire::{self, VariationEvidence, VariationPlan, VariationStep},
    tone::catalog_session::{Reopened, SavedTone},
};
use std::collections::BTreeSet;

fn intent(dir: &Path) -> Result<()> {
    stage::create(dir)?;
    live::record_intent(dir)
}

const H90_PHASES: [&str; 4] = ["h90-before", "h90-created", "h90-original", "h90-recalled"];

fn evidence(dir: &Path, paired: bool) -> Result<VariationEvidence> {
    let mut expected = BTreeSet::from_iter(
        [
            "before",
            "save.json",
            "create",
            "original",
            "return",
            "checks.json",
            "result.json",
        ]
        .map(String::from),
    );
    if paired {
        expected.extend(H90_PHASES.map(String::from));
        expected.extend(["h90-target", "h90-times.json"].map(String::from));
    }
    ensure!(
        dir.symlink_metadata()?.is_dir() && members(dir)? == expected,
        "incomplete QC variation evidence"
    );
    let sample = |phase: &str| {
        let folder = dir.join(phase);
        ensure!(
            members(&folder)? == BTreeSet::from(["after".into(), "intent.json".into()]),
            "incomplete QC variation phase"
        );
        equal(&folder, "intent.json", crate::DELIVERY_INTENT)?;
        archive::checked(&folder.join("after"))?.created()
    };
    let checks = serde_json::from_slice(&archive::member(dir, "checks.json")?)?;
    equal(dir, "checks.json", &serde_json::to_vec_pretty(&checks)?)?;
    let paired_h90 = if paired {
        let times: [u64; 4] = serde_json::from_slice(&archive::member(dir, "h90-times.json")?)?;
        equal(dir, "h90-times.json", &serde_json::to_vec_pretty(&times)?)?;
        let [a, b, c, d] =
            H90_PHASES.map(|name| archive::checked(&dir.join(name))?.installation_playlist());
        Some([
            (times[0], a?),
            (times[1], b?),
            (times[2], c?),
            (times[3], d?),
        ])
    } else {
        None
    };
    Ok(VariationEvidence {
        paired_h90,
        before: archive::checked(&dir.join("before"))?.created()?,
        created: sample("create")?,
        original: sample("original")?,
        recalled: sample("return")?,
        checks,
    })
}

fn verify(dir: &Path, plan: VariationPlan) -> Result<SavedTone> {
    equal(dir, "save.json", &serde_json::to_vec_pretty(plan.review())?)?;
    let paired = plan.review().get("paired_h90").is_some();
    let saved = plan.saved_tone(evidence(dir, paired)?)?;
    equal(
        dir,
        "result.json",
        &serde_json::to_vec_pretty(saved.receipt())?,
    )?;
    Ok(saved)
}

pub(super) fn saved(dir: &Path, session: Reopened, catalog: &Catalog) -> Result<SavedTone> {
    let review: Value = serde_json::from_slice(&archive::member(dir, "save.json")?)?;
    let draft = session.draft().clone();
    let target = review
        .get("paired_h90")
        .map(|_| archive::checked(&dir.join("h90-target"))?.installation_playlist())
        .transpose()?;
    let plan = VariationPlan::with_target(
        session,
        &draft,
        catalog,
        serde_json::from_value(review["destination"].clone())?,
        text_key(&review, "name")?,
        serde_json::from_value(review["isolation"].clone())?,
        target,
    )?;
    verify(dir, plan)
}

#[cfg(windows)]
struct PairedRig<'a>(&'a Path);

#[cfg(windows)]
impl wire::VariationRig for PairedRig<'_> {
    type Qc = live::quad::Queue;
    fn qc<R: Send>(&mut self, run: impl FnOnce(&mut Self::Qc) -> Result<R> + Send) -> Result<R> {
        live::exclusive_session(run)
    }

    fn h90(&mut self, phase: usize) -> Result<rigzen_core::h90::install::Playlist> {
        let actual = live::current_h90()?;
        actual.duplicate(&self.0.join(H90_PHASES[phase]))?;
        actual.installation_playlist()
    }
}

pub(super) fn run(
    dir: &Path,
    session: Reopened,
    draft: &Draft,
    catalog: &Catalog,
    (pos, name): (u8, &str),
    options: &Iteration,
) -> Result<Value> {
    let target = options
        .paired_h90
        .as_deref()
        .map(archive::checked)
        .transpose()?;
    let playlist = target
        .as_ref()
        .map(archive::Checked::installation_playlist)
        .transpose()?;
    let plan = VariationPlan::with_target(
        session,
        draft,
        catalog,
        pos,
        name,
        options.isolation.declarations(),
        playlist,
    )?;
    let Some(id) = options.approve.as_deref() else {
        return Ok(plan.review().clone());
    };
    ensure!(
        cfg!(windows) && plan.review()["save_id"] == id,
        "expected the exact approved QC variation save_id on Windows"
    );
    let begin = || {
        stage::create(dir)?;
        write_checked(dir, "save.json", &serde_json::to_vec_pretty(plan.review())?)
    };
    let journal = |step: VariationStep<'_>| match step {
        VariationStep::Before(sample) => {
            if target.is_none() {
                begin()?;
            }
            live::save_created(sample, &dir.join("before"))
        }
        VariationStep::CreateIntent => intent(&dir.join("create")),
        VariationStep::Created(sample) => live::save_created(sample, &dir.join("create/after")),
        VariationStep::LeaveIntent => intent(&dir.join("original")),
        VariationStep::Original(sample) => live::save_created(sample, &dir.join("original/after")),
        VariationStep::ReturnIntent => intent(&dir.join("return")),
        VariationStep::Recalled(sample) => live::save_created(sample, &dir.join("return/after")),
        VariationStep::H90Times(times) => {
            write_checked(dir, "h90-times.json", &serde_json::to_vec_pretty(&times)?)
        }
        VariationStep::Checks(checks) => {
            write_checked(dir, "checks.json", &serde_json::to_vec_pretty(checks)?)
        }
    };
    let saved = if let Some(archive) = &target {
        ensure!(
            options.confirm_h90_path,
            "confirm the H90 recall path first"
        );
        begin()?;
        archive.duplicate(&dir.join("h90-target"))?;
        #[cfg(windows)]
        {
            plan.save_paired(&mut PairedRig(dir), id, options.confirm_h90_path, journal)
        }
        #[cfg(not(windows))]
        {
            anyhow::bail!("paired QC variation requires Windows")
        }
    } else {
        live::exclusive_session(|q| wire::save_variation(q, &plan, id, journal))
    };
    let receipt=saved.context("unverified QC variation. Inspect the recorded steps and current device without retrying CREATE or selection")?;
    write_checked(dir, "result.json", &serde_json::to_vec_pretty(&receipt)?)?;
    Ok(verify(dir, plan)?.receipt().clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[derive(Parser)]
    struct Input {
        #[command(flatten)]
        args: Iteration,
    }

    #[test]
    fn paired_approval_needs_the_target_destination_and_explicit_path() {
        let parse = |args: &str| {
            Input::try_parse_from(
                [
                    "test",
                    "tone.yaml",
                    "--catalog",
                    "catalog",
                    "--session",
                    "visit",
                ]
                .into_iter()
                .chain(args.split_whitespace()),
            )
        };
        let base = "--name Alternate --position 12 --paired-h90 target";
        assert!(parse(base).is_ok());
        assert!(
            parse(&format!(
                "{base} --device --muted --approve id --confirm-h90-path"
            ))
            .is_ok()
        );
        for invalid in [
            "--paired-h90 target",
            "--name Alternate --position 12 --device --muted --approve id --confirm-h90-path",
            "--paired-h90 target --name Alternate --position 12 --confirm-h90-path",
            "--paired-h90 target --name Alternate --position 12 --device --approve id --confirm-h90-path",
        ] {
            assert!(parse(invalid).is_err(), "{invalid}");
        }
        let args = parse(&format!("{base} --device --muted --approve id"))
            .unwrap()
            .args;
        assert!(
            args.run(Task::Save)
                .unwrap_err()
                .to_string()
                .contains("--confirm-h90-path")
        );
        let args = parse(base).unwrap().args;
        assert!(
            args.run(Task::Preview)
                .unwrap_err()
                .to_string()
                .contains("--name")
        );
    }
}
