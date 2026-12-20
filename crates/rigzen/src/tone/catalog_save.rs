//! The caller holds the working session lock. Reserve its one terminal
//! operation only after validating the approval and fresh device state.
use super::device::equal;
use crate::{archive, live, qc_build::members, stage, write_new};
use anyhow::{Context, Result, ensure};
use rigzen_core::{
    qc::{
        sweep::Isolation,
        wire::{self, CatalogSaveEvidence, CatalogSavePlan, CatalogSaveStep},
    },
    tone::{Draft, catalog_session::Session},
};
use serde_json::Value;
use std::path::Path;

fn record(dir: &Path, file: &str, data: &[u8]) -> Result<()> {
    write_new(&dir.join(file), data)?;
    equal(dir, file, data)
}

fn intent(folder: &Path) -> Result<()> {
    stage::create(folder)?;
    live::record_intent(folder)
}

fn journal(dir: &Path, plan: &CatalogSavePlan, step: CatalogSaveStep<'_>) -> Result<()> {
    match step {
        CatalogSaveStep::Before(sample) => {
            stage::create(dir)?;
            record(dir, "save.json", &serde_json::to_vec_pretty(plan.review())?)?;
            live::save_vacant(sample, &dir.join("before"))
        }
        CatalogSaveStep::CreateIntent => intent(&dir.join("create")),
        CatalogSaveStep::Created(sample) => live::save_created(sample, &dir.join("create/after")),
        CatalogSaveStep::LeaveIntent => intent(&dir.join("leave")),
        CatalogSaveStep::Away(sample) => live::save_vacant(sample, &dir.join("leave/after")),
        CatalogSaveStep::ReturnIntent => intent(&dir.join("return")),
        CatalogSaveStep::Recalled(sample) => live::save_created(sample, &dir.join("return/after")),
        CatalogSaveStep::Checks(checks) => {
            record(dir, "checks.json", &serde_json::to_vec_pretty(checks)?)
        }
    }
}

fn check_layout(dir: &Path) -> Result<()> {
    let exact = |folder: &Path, entries: &[&str]| -> Result<()> {
        let found = members(folder)?;
        ensure!(
            found.len() == entries.len() && entries.iter().all(|name| found.contains(*name)),
            "missing or unexpected QC save evidence"
        );
        Ok(())
    };
    exact(
        dir,
        &[
            "save.json",
            "before",
            "create",
            "leave",
            "return",
            "checks.json",
            "result.json",
        ],
    )?;
    for phase in ["create", "leave", "return"] {
        let folder = dir.join(phase);
        exact(&folder, &["intent.json", "after"])?;
        equal(&folder, "intent.json", crate::DELIVERY_INTENT)?;
    }
    Ok(())
}

fn verify(dir: &Path, plan: &CatalogSavePlan) -> Result<Value> {
    check_layout(dir)?;
    equal(dir, "save.json", &serde_json::to_vec_pretty(plan.review())?)?;
    let reads = evidence(dir)?;
    let result = plan.verify(&reads)?;
    equal(dir, "result.json", &serde_json::to_vec_pretty(&result)?)?;
    Ok(result)
}

fn evidence(dir: &Path) -> Result<CatalogSaveEvidence> {
    let reads = CatalogSaveEvidence {
        before: archive::checked(&dir.join("before"))?.vacant()?,
        created: archive::checked(&dir.join("create/after"))?.created()?,
        away: archive::checked(&dir.join("leave/after"))?.vacant()?,
        recalled: archive::checked(&dir.join("return/after"))?.created()?,
        checks: serde_json::from_slice(&archive::member(dir, "checks.json")?)?,
    };
    equal(
        dir,
        "checks.json",
        &serde_json::to_vec_pretty(&reads.checks)?,
    )?;
    Ok(reads)
}

pub(super) fn reopen(
    dir: &Path,
    session: Session,
    draft: &Draft,
    catalog: &rigzen_core::qc::Catalog,
) -> Result<rigzen_core::tone::catalog_session::SavedTone> {
    ensure!(
        dir.symlink_metadata()?.is_dir(),
        "invalid QC save directory"
    );
    check_layout(dir)?;
    let review: Value = serde_json::from_slice(&archive::member(dir, "save.json")?)?;
    let (saved, expected) = rigzen_core::tone::catalog_session::SavedTone::from_save(
        session,
        draft,
        serde_json::from_value(review["isolation"].clone())?,
        evidence(dir)?,
        catalog,
    )?;
    equal(dir, "save.json", &serde_json::to_vec_pretty(&expected)?)?;
    equal(
        dir,
        "result.json",
        &serde_json::to_vec_pretty(saved.receipt())?,
    )?;
    Ok(saved)
}

/// Offline only. A missing receipt or an interrupted phase always fails
/// closed, even when the last capture happens to show the requested name.
pub(super) fn replay(dir: &Path, session: Session, draft: &Draft) -> Result<Value> {
    ensure!(
        dir.symlink_metadata()?.is_dir(),
        "invalid QC save directory"
    );
    let review: Value = serde_json::from_slice(&archive::member(dir, "save.json")?)?;
    let isolation = serde_json::from_value(review["isolation"].clone())?;
    verify(dir, &CatalogSavePlan::new(session, draft, isolation)?)
}

pub(super) fn run(
    dir: &Path,
    session: Session,
    draft: &Draft,
    isolation: Isolation,
    approve: Option<&str>,
) -> Result<Value> {
    ensure!(
        !dir.try_exists()?,
        "a QC save or recall was attempted. Preserve the journal and never repeat CREATE"
    );
    let plan = CatalogSavePlan::new(session, draft, isolation)?;
    let Some(id) = approve else {
        return Ok(plan.review().clone());
    };
    let permit = plan.authorize(id)?;
    ensure!(cfg!(windows), "live QC catalog save requires Windows");
    let result = live::exclusive_session(|transport| {
        wire::save_catalog_tone(transport, permit, |step| journal(dir, &plan, step))
    }).context("QC save or recall not verified. Inspect the grid and journal. Never resend a possible CREATE or switch")?;
    record(dir, "result.json", &serde_json::to_vec_pretty(&result)?)
        .context("QC recall observed but recording failed. Do not repeat CREATE")?;
    verify(dir, &plan).context("QC save journal replay failed. Do not repeat CREATE")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };

    #[test]
    fn one_terminal_journal_requires_all_three_distinct_intents() -> Result<()> {
        let dir = std::env::temp_dir().join(format!(
            "rigzen-catalog-save-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
        ));
        stage::create(&dir)?;
        assert!(stage::create(&dir).is_err());
        for name in ["save.json", "checks.json", "result.json"] {
            record(&dir, name, b"{}")?;
        }
        fs::create_dir(dir.join("before"))?;
        for name in ["create", "leave", "return"] {
            assert!(check_layout(&dir).is_err());
            let phase = dir.join(name);
            intent(&phase)?;
            assert!(intent(&phase).is_err());
            assert!(check_layout(&dir).is_err());
            fs::create_dir(phase.join("after"))?;
        }
        check_layout(&dir)?;
        fs::create_dir(dir.join("another-attempt"))?;
        assert!(check_layout(&dir).is_err());
        fs::remove_dir(dir.join("another-attempt"))?;
        fs::write(dir.join("return/intent.json"), b"{}")?;
        assert!(check_layout(&dir).is_err());
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
