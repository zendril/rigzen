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

fn evidence(dir: &Path) -> Result<VariationEvidence> {
    let expected = BTreeSet::from_iter(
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
    Ok(VariationEvidence {
        before: archive::checked(&dir.join("before"))?.created()?,
        created: sample("create")?,
        original: sample("original")?,
        recalled: sample("return")?,
        checks,
    })
}

fn verify(dir: &Path, plan: VariationPlan) -> Result<SavedTone> {
    equal(dir, "save.json", &serde_json::to_vec_pretty(plan.review())?)?;
    let saved = plan.saved_tone(evidence(dir)?)?;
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
    let plan = VariationPlan::new(
        session,
        &draft,
        catalog,
        serde_json::from_value(review["destination"].clone())?,
        text_key(&review, "name")?,
        serde_json::from_value(review["isolation"].clone())?,
    )?;
    verify(dir, plan)
}

pub(super) fn run(
    dir: &Path,
    session: Reopened,
    draft: &Draft,
    catalog: &Catalog,
    (pos, name): (u8, &str),
    isolation: Isolation,
    approval: Option<&str>,
) -> Result<Value> {
    let plan = VariationPlan::new(session, draft, catalog, pos, name, isolation)?;
    let Some(id) = approval else {
        return Ok(plan.review().clone());
    };
    ensure!(
        cfg!(windows) && plan.review()["save_id"] == id,
        "expected the exact approved QC variation save_id on Windows"
    );
    let saved = live::exclusive_session(|q| {
        wire::save_variation(q, &plan, id, |step| match step {
            VariationStep::Before(sample) => {
                stage::create(dir)?;
                write_checked(dir, "save.json", &serde_json::to_vec_pretty(plan.review())?)?;
                live::save_created(sample, &dir.join("before"))
            }
            VariationStep::CreateIntent => intent(&dir.join("create")),
            VariationStep::Created(sample) => live::save_created(sample, &dir.join("create/after")),
            VariationStep::LeaveIntent => intent(&dir.join("original")),
            VariationStep::Original(sample) => {
                live::save_created(sample, &dir.join("original/after"))
            }
            VariationStep::ReturnIntent => intent(&dir.join("return")),
            VariationStep::Recalled(sample) => {
                live::save_created(sample, &dir.join("return/after"))
            }
            VariationStep::Checks(checks) => {
                write_checked(dir, "checks.json", &serde_json::to_vec_pretty(checks)?)
            }
        })
    });
    let receipt=saved.context("unverified QC variation. Inspect the recorded steps and current device without retrying CREATE or selection")?;
    write_checked(dir, "result.json", &serde_json::to_vec_pretty(&receipt)?)?;
    Ok(verify(dir, plan)?.receipt().clone())
}
