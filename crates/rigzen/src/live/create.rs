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
}

fn persist(path: &Path, bytes: &[u8]) -> Result<()> {
    crate::write_new(path, bytes)?;
    ensure!(crate::read(path)? == bytes, "H90 journal readback mismatch");
    Ok(())
}

impl Delivery for Journal<'_> {
    fn observe(&mut self, step: CaptureStep) -> Result<Playlist> {
        let name = match step {
            CaptureStep::Before => "before",
            CaptureStep::Check => "check",
            CaptureStep::After => "after",
        };
        let observation = self.midi.read(true, true)?;
        let path = self.run.join(name);
        observation.save(&path)?;
        archive::checked(&path)?.installation_playlist()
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

pub(crate) fn h90_create(permit: Permit, run: &Path, attempt: &Path) -> Result<Value> {
    prepare(
        run,
        "create.json",
        &serde_json::to_vec_pretty(permit.record())?,
    )
    .context("H90 setup failed before opening MIDI")?;
    let mut session = Journal {
        midi: MidiSession::open()?,
        run,
        attempt,
    };
    let result=permit.deliver(&mut session).context(
        "H90 creation incomplete. Do not retry. Inspect the journal and verify the saved playlist separately"
    )?;
    finish(run, result)
        .context("H90 saved readback matched but the result could not be recorded. Do not retry")
}
