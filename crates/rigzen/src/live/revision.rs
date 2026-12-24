//! Shared Windows delivery. Only a preflighted, single-use request from the
//! core can reach the existing parameter transport.
use super::{Context, Path, Result, Value, ensure, midi};
use crate::{h90_live::step_name, stage, write_new};
use rigzen_core::h90::install::{LiveRevision, LiveSession, WorkingObservation};

/// A read has no write marker and never enters the parameter transport.
pub(crate) fn h90_refresh(session: &mut LiveSession, dir: &Path) -> Result<Value> {
    let out = std::path::absolute(dir)?;
    stage::create(&out)?;
    let observation = midi::MidiSession::open()?
        .read(true, true)?
        .save(&out.join("after"))?
        .working_observation()?;
    let report = session.refresh(observation)?;
    write_new(
        &out.join("refresh.json"),
        &serde_json::to_vec_pretty(&report)?,
    )?;
    Ok(report)
}

pub(crate) fn h90_revision(
    session: &mut LiveSession,
    mut plan: LiveRevision,
    id: &str,
    dir: &Path,
    expires: Option<std::time::Instant>,
) -> Result<Value> {
    let out = std::path::absolute(dir)?;
    let marker = out
        .parent()
        .context("missing H90 journal parent")?
        .join(format!("h90-live-{id}.attempt.json"));
    ensure!(
        !out.try_exists()? && !marker.try_exists()?,
        "existing H90 revision or delivery attempt. Check state before proceeding"
    );
    // No parameter transport is reachable until the preflight, review and
    // attempt marker below all succeed. Never attach this wording to an
    // observation made after a possible delivery.
    let mut io = midi::MidiSession::open()
        .context("H90 preflight could not open MIDI. No parameter edit was sent")?;
    let observed = io.read(true, true).context(
        "H90 preflight read failed. No parameter edit was sent. Check state before continuing",
    )?;
    let data = serde_json::to_vec_pretty(&observed.report())?;
    let (_, files) = observed.members(&data);
    let members = files.into_iter().map(|(k, v)| (k, v.to_vec())).collect();
    let fresh = WorkingObservation::from_capture(rigzen_core::digest(&data), &members)?;
    plan.authorize(session, id, &fresh)?;
    ensure!(
        expires.is_none_or(|at| std::time::Instant::now() < at),
        "live editing authorization expired during H90 preflight"
    );
    if plan.is_empty() {
        let mut review = plan.review().clone();
        review["current_observation_verified"] = true.into();
        return Ok(review);
    }
    stage::create(&out)?;
    write_new(
        &out.join("review.json"),
        &serde_json::to_vec_pretty(plan.review())?,
    )?;
    write_new(&marker, crate::DELIVERY_INTENT)?;
    let mut run = || -> Result<()> {
        for i in 1..=plan.len() {
            let write = |part: &str, bytes: &[u8]| write_new(&out.join(step_name(i, part)), bytes);
            let delivered = io.edit_parameter(plan.next_write()?);
            let read = io.read(false, false);
            if let Ok(events) = &delivered {
                write("events", events)?;
            }
            let snapshot = read.context("missing H90 readback")?.snapshot;
            write("snapshot", &snapshot)?;
            let events = delivered.context("unconfirmed H90 delivery")?;
            let repeat = if plan.needs_repeat() {
                let check = io.read(false, false)?.snapshot;
                write("repeat", &check)?;
                Some(check)
            } else {
                None
            };
            plan.observe(&events, &snapshot, repeat.as_deref())
                .with_context(|| format!("H90 revision step {i} did not verify"))?;
        }
        Ok(())
    };
    let result = run();
    // Even an ambiguous property edit must leave the best possible evidence.
    let after = io.read(true, true).and_then(|a| a.save(&out.join("after")));
    result.context(
        "H90 revision stopped. Inspect the journal before any further action. Do not retry",
    )?;
    let readback = after
        .context("missing H90 final observation. Do not retry")?
        .working_observation()?;
    let report = plan.finish(session, readback)?;
    write_new(
        &out.join("result.json"),
        &serde_json::to_vec_pretty(&report)?,
    )?;
    Ok(report)
}
