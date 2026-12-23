//! Private Windows journal. Never use a candidate file as an outgoing frame.
use super::{archive, finish, midi::MidiSession, prepare};
use anyhow::{Context, Result, ensure};
use rigzen_core::h90::install::{CaptureStep, Delivery, Permit, Playlist, Submission};
use serde_json::Value;
use std::path::Path;

struct Journal<'a> {
    midi: MidiSession,
    run: &'a Path,
    attempt: &'a Path,
    prior: Option<(archive::Checked, Playlist)>,
    notifications: Option<Vec<u8>>,
    scene_guard: Option<&'a mut dyn FnMut() -> Result<()>>,
}

fn persist(path: &Path, bytes: &[u8]) -> Result<()> {
    crate::write_new(path, bytes)?;
    ensure!(
        path.symlink_metadata()?.is_file() && crate::read(path)? == bytes,
        "H90 journal readback mismatch"
    );
    Ok(())
}

impl Delivery for Journal<'_> {
    fn observe(&mut self, step: CaptureStep) -> Result<Playlist> {
        let fresh = self.midi.read(true, true)?;
        match step {
            CaptureStep::Before => {
                let verified = fresh.save(&self.run.join("before"))?;
                let playlist = verified.installation_playlist()?;
                self.prior = Some((verified, playlist.clone()));
                Ok(playlist)
            }
            CaptureStep::Check => {
                // Compare all files in memory after the durable journal, so
                // no second disk write or disk-sourced data can intervene
                // between the final device check and a submission.
                let (before, playlist) = self.prior.take().context("missing H90 baseline")?;
                let data = serde_json::to_vec_pretty(&fresh.report())?;
                let (kind, files) = fresh.members(&data);
                if !before.matches(kind, &files) {
                    fresh.save(&self.run.join("changed"))?;
                    anyhow::bail!("H90 changed after intent, operation cancelled");
                }
                Ok(playlist)
            }
            CaptureStep::After => fresh.save(&self.run.join("after"))?.installation_playlist(),
        }
    }

    fn journal(&mut self, intent: &Value) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(intent)?;
        persist(&self.run.join("intent.json"), &bytes)?;
        // The marker is outside both the stage and the run. Create-new
        // prevents a second attempt from the same staging parent, even when
        // a different output folder was chosen after a timeout.
        persist(self.attempt, &bytes)
    }

    fn submit(&mut self, request: Submission<'_>) -> Result<Vec<u8>> {
        let response = self.midi.submit(request)?;
        persist(&self.run.join("response.syx"), &response)?;
        Ok(response)
    }
}

impl rigzen_core::h90::install::RecallTransport for Journal<'_> {
    fn observe(&mut self, step: CaptureStep) -> Result<Playlist> {
        if matches!(step, CaptureStep::Check)
            && let Some(check) = self.scene_guard.take()
        {
            check()?;
        }
        Delivery::observe(self, step)
    }
    fn journal(&mut self, intent: &Value) -> Result<()> {
        Delivery::journal(self, intent)
    }
    fn select(&mut self, change: rigzen_core::h90::install::ProgramChange) -> Result<()> {
        ensure!(self.notifications.is_none(), "H90 role already attempted");
        let bytes = self.midi.select_role(change)?;
        if !bytes.is_empty() {
            persist(&self.run.join("events.syx"), &bytes)?;
        }
        self.notifications = Some(bytes);
        Ok(())
    }
}

pub(crate) fn h90_role(
    permit: rigzen_core::h90::install::RecallPermit<'_>,
    run: &Path,
    attempt: &Path,
) -> Result<Value> {
    guarded_h90_role(permit, run, attempt, || Ok(()))
}

pub(crate) fn guarded_h90_role(
    permit: rigzen_core::h90::install::RecallPermit<'_>,
    run: &Path,
    attempt: &Path,
    mut check: impl FnMut() -> Result<()>,
) -> Result<Value> {
    crate::stage::create(run)?;
    let mut session = Journal {
        midi: MidiSession::open()?,
        run,
        attempt,
        prior: None,
        notifications: None,
        scene_guard: Some(&mut check),
    };
    let library_recall = permit.library_recall();
    let mut checked = permit
        .deliver(&mut session)
        .context("H90 recall incomplete. Inspect the actual selection before any further action")?;
    let events = session
        .notifications
        .context("missing H90 selection window")?;
    let slot = u8::try_from(checked["slot"].as_u64().context("missing H90 selection")?)?;
    checked["feedback"] = if events.is_empty() {
        Value::Null
    } else {
        let after = run.join("after");
        let playlist = archive::checked(&after)?.installation_playlist()?;
        let snapshot = archive::member(&after, "snapshot.syx")?;
        if library_recall {
            playlist.check_library_events(slot, &snapshot, &events)?
        } else {
            playlist.check_recall_events(slot, &snapshot, &events)?
        }
    };
    finish(run, checked)
}

fn import_journal<'a>(run: &'a Path, attempt: &'a Path) -> Result<Journal<'a>> {
    Ok(Journal {
        midi: MidiSession::open()?,
        run,
        attempt,
        prior: None,
        notifications: None,
        scene_guard: None,
    })
}

pub(crate) fn h90_init(
    permit: rigzen_core::h90::install::InitPermit<'_>,
    run: &Path,
    attempt: &Path,
) -> Result<Value> {
    prepare(
        run,
        "init.json",
        &serde_json::to_vec_pretty(permit.record())?,
    )?;
    persist(&run.join("candidate.pgm90"), permit.candidate())?;
    let mut session = import_journal(run, attempt)?;
    let result=permit.deliver(&mut session)
        .context("H90 initialization incomplete. Preserve the private backup and inspect the run without retrying")?;
    finish(run, result)
        .context("verified H90 INIT but receipt failed. Use --verify without retrying")
}

pub(crate) fn h90_library_create(
    permit: rigzen_core::h90::install::LibraryPermit<'_>,
    run: &Path,
    attempt: &Path,
) -> Result<Value> {
    prepare(
        run,
        "create.json",
        &serde_json::to_vec_pretty(permit.record())?,
    )?;
    persist(&run.join("candidate.pgm90"), permit.candidate())?;
    let mut session = import_journal(run, attempt)?;
    let result = permit
        .deliver(&mut session)
        .context("H90 library creation incomplete. Inspect the journal without retrying")?;
    finish(run, result)
        .context("H90 readback matched but receipt recording failed. Use --verify without retrying")
}

pub(crate) fn h90_create(permit: Permit, run: &Path, attempt: &Path) -> Result<Value> {
    prepare(
        run,
        "create.json",
        &serde_json::to_vec_pretty(permit.record())?,
    )
    .context("H90 setup failed before opening MIDI")?;
    let mut session = import_journal(run, attempt)?;
    let result=permit.deliver(&mut session).context(
        "H90 creation incomplete. Do not retry. If the journal has an intent, use --check-run with a separate target observation"
    )?;
    finish(run, result)
        .context("H90 saved readback matched but the result could not be recorded. Do not retry")
}
