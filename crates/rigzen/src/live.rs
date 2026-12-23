//! Explicit CLI hardware access only. No device operations during startup.
#[cfg(windows)]
mod create;
#[cfg(windows)]
pub(crate) use create::{guarded_h90_role, h90_create, h90_init, h90_library_create, h90_role};
mod midi;
#[cfg(windows)]
pub(crate) use midi::monitor_during;
#[cfg(windows)]
mod revision;
#[cfg(windows)]
pub(crate) use revision::{h90_refresh, h90_revision};

pub(crate) fn h90_library(
    examples: usize,
    both_sides: bool,
) -> anyhow::Result<(
    rigzen_core::h90::install::TargetRead,
    rigzen_core::h90::factory::Library,
)> {
    midi::MidiSession::open()?.read_library(examples, both_sides)
}
pub(crate) mod quad;
pub(crate) use crate::archive::{record_intent, save_created, save_vacant};
use crate::{
    Device,
    archive::{self, Kind},
};
use anyhow::{Context, Result, ensure};
pub(crate) use quad::exclusive_session;
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

use rigzen_core::{
    capture::{CopyCheck, CopyPermit, EditCheck, EditPermit},
    qc::wire::{CopyStep, LiveSnapshot},
};

pub(crate) fn save_qc(session: &LiveSnapshot, folder: &Path, target: bool) -> Result<()> {
    let data = serde_json::to_vec_pretty(&session.report(true)?)?;
    let mut files = BTreeMap::from([
        ("report.json".into(), data.as_slice()),
        ("working.pb".into(), session.preset.as_slice()),
    ]);
    let kind = if target {
        let (directory, catalog) = session.target_data()?;
        files.insert("setlist.pb".into(), directory);
        files.insert("model-repo.bin".into(), catalog);
        Kind::QcTarget
    } else {
        Kind::Qc
    };
    archive::save(folder, kind, &files)?.qc()?;
    Ok(())
}

pub fn read_created(position: u8, dir: &Path) -> Result<Value> {
    ensure!(
        !dir.try_exists()?
            && dir
                .parent()
                .is_some_and(|p| p.as_os_str().is_empty() || p.is_dir()),
        "use a new private output folder with an existing parent"
    );
    let sample = quad::created(position)?;
    save_created(&sample, dir)?;
    sample.report(false)
}

pub(crate) fn observe_tone(position: u8) -> Result<rigzen_core::qc::wire::VacantGrid> {
    quad::vacant(position)
}

pub fn save(permit: &rigzen_core::qc::wire::SavePermit<'_>, folder: &Path) -> Result<Value> {
    use rigzen_core::qc::wire::SaveStep;
    crate::stage::create(folder)?;
    let result = quad::save(permit, |step| match step {
        SaveStep::Before(v) => save_vacant(v, &folder.join("before")),
        SaveStep::Intent => record_intent(folder),
        SaveStep::After(s) => save_created(s, &folder.join("after")),
    })
    .context("QC CREATE not verified. Do not send again")?;
    finish(folder, result).context("QC CREATE observed but receipt failed. Do not repeat")
}

pub fn build_working(permit: rigzen_core::qc::wire::WorkingPermit, folder: &Path) -> Result<Value> {
    use rigzen_core::qc::wire::WorkingStep;
    prepare(folder, "build.json", &permit.record()?)?;
    let step = |n| folder.join(format!("step-{n:03}"));
    let result = quad::build_working(permit, |s| match s {
        WorkingStep::Before(v) => save_vacant(v, &folder.join("before")),
        WorkingStep::Intent(n) => {
            let path = step(n);
            crate::stage::create(&path)?;
            record_intent(&path)
        }
        WorkingStep::Readback(n, v) => save_vacant(v, &step(n).join("after")),
    })
    .context("QC build stopped. Inspect the grid and journal. Delivery may be unknown. No retry or rollback")?;
    finish(folder, result).context(
        "QC working phase verified but receipt failed. Recheck observations offline, do not resend",
    )
}

pub fn leave(permit: &rigzen_core::qc::wire::LeavePermit<'_>, folder: &Path) -> Result<Value> {
    use rigzen_core::qc::wire::LeaveStep;
    prepare(folder, "selection.json", &permit.record()?)?;
    let result = quad::leave(permit, |step| match step {
        LeaveStep::Before(v) => {
            save_created(v, &folder.join("before"))?;
            record_intent(folder)
        }
        LeaveStep::After(s) => save_qc(s, &folder.join("after"), true),
    })
    .context("QC switch away incomplete. Inspect the recorded observations, do not repeat")?;
    finish(folder, result)
}

pub fn discard(permit: rigzen_core::capture::DiscardPermit, folder: &Path) -> Result<Value> {
    use rigzen_core::qc::wire::DiscardStep;
    prepare(folder, "discard.json", &permit.record()?)?;
    let result = quad::discard(permit, |step| match step {
        DiscardStep::Before(s) => save_vacant(s, &folder.join("before")),
        DiscardStep::Intent => record_intent(folder),
        DiscardStep::After(s) => save_qc(s, &folder.join("after"), true),
    })
    .context("QC trial discard stopped. Inspect the device and journal. Do not resend")?;
    finish(folder, result)
        .context("QC selection verified but receipt failed. Verify the archives offline")
}

pub fn select_from_vacant(
    permit: rigzen_core::capture::VacantSelectionPermit,
    folder: &Path,
) -> Result<Value> {
    use rigzen_core::qc::wire::{VacantSelectionStep, select_from_vacant};
    prepare(folder, "selection.json", &permit.record()?)?;
    let result = exclusive_session(move |queue| {
        select_from_vacant(queue, permit, |step| match step {
            VacantSelectionStep::Before(s) => save_vacant(s, &folder.join("before")),
            VacantSelectionStep::Intent => record_intent(folder),
            VacantSelectionStep::Named(s) => save_qc(s, &folder.join("after"), true),
            VacantSelectionStep::Vacant(s) => save_vacant(s, &folder.join("after")),
        })
    })
    .context("QC selection incomplete. Inspect the position and run records. No automatic retry")?;
    finish(folder, result).context(
        "QC position verified but result file failed. Verify the archives offline, do not resend",
    )
}

pub fn select(permit: rigzen_core::capture::SelectionPermit, folder: &Path) -> Result<Value> {
    use rigzen_core::qc::wire::SelectionStep;
    prepare(folder, "selection.json", &permit.record()?)?;
    let result = quad::select(permit, |step| match step {
        SelectionStep::Before(s) => {
            save_qc(s, &folder.join("before"), true)?;
            record_intent(folder)
        }
        SelectionStep::Named(s) => save_qc(s, &folder.join("after"), true),
        SelectionStep::Vacant(s) => save_vacant(s, &folder.join("after")),
    })
    .context("QC selection incomplete. Inspect the position and run records. No automatic retry")?;
    finish(folder, result).context(
        "QC position verified but result file failed. Verify the archives offline, do not resend",
    )
}

fn prepare(folder: &Path, filename: &str, record: &[u8]) -> Result<()> {
    crate::stage::create(folder)?;
    crate::write_new(&folder.join(filename), record)?;
    ensure!(
        archive::member(folder, filename)? == record,
        "operation record readback mismatch"
    );
    Ok(())
}

fn journal(folder: &Path) -> impl FnMut(CopyStep, &LiveSnapshot) -> Result<()> + '_ {
    move |step, session| {
        let sub = match step {
            CopyStep::Before => "before",
            CopyStep::After => "after",
        };
        save_qc(session, &folder.join(sub), false)?;
        if matches!(step, CopyStep::Before) {
            record_intent(folder)?;
        }
        Ok(())
    }
}

fn finish<T: serde::Serialize>(folder: &Path, result: T) -> Result<T> {
    crate::write_new(
        &folder.join("result.json"),
        &serde_json::to_vec_pretty(&result)?,
    )?;
    Ok(result)
}

pub fn copy(permit: CopyPermit, folder: &Path) -> Result<CopyCheck> {
    prepare(folder, "copy.json", &permit.record()?)?;
    finish(folder, quad::copy(permit, journal(folder))?)
}

pub fn edit(permit: EditPermit, folder: &Path) -> Result<EditCheck> {
    prepare(folder, "edit.json", &permit.record()?)
        .context("QC edit setup failed before opening USB")?;
    let check=quad::edit(permit, journal(folder)).context(
        "QC edit incomplete. Do not resend. Inspect the run folder and use qc-edit-check with a fresh observation if delivery is uncertain"
    )?;
    finish(folder, check).context("QC edit verified but the result file failed. Do not resend")
}

pub fn monitor(name: Option<&str>, seconds: u8) -> Result<Value> {
    midi::monitor(name, seconds)
}

pub fn devices() -> Result<Value> {
    let (inputs, outputs) = midi::counts()?;
    Ok(json!({"qc_full_size_candidates":quad::count()?,
        "h90_pedal_inputs":inputs,"h90_pedal_outputs":outputs}))
}

#[cfg(windows)]
pub(crate) fn h90_check(slot: u8) -> Result<String> {
    let observation = midi::MidiSession::open()?.read(false, false)?;
    let program = observation
        .collection
        .report
        .working
        .context("missing H90 working program")?;
    ensure!(
        program.slot == u32::from(slot) && program.edit_marker.is_none(),
        "H90 selection differs or contains edits"
    );
    Ok(rigzen_core::digest(&observation.snapshot))
}

pub fn read(
    device: Device,
    folder: Option<&Path>,
    playlist: bool,
    target: bool,
    vacant_position: Option<u8>,
) -> Result<Value> {
    ensure!(
        vacant_position.is_none()
            || (matches!(device, Device::Qc) && target && !playlist && folder.is_some()),
        "use --vacant-position only with read qc --target --out"
    );
    ensure!(
        !target || (folder.is_some() && (matches!(device, Device::Qc) || playlist)),
        "use --target with read qc --out or read h90 --playlist --out"
    );
    ensure!(
        !playlist || (matches!(device, Device::H90) && folder.is_some()),
        "--playlist requires read h90 --out NEW_FOLDER"
    );
    if let Some(dir) = folder {
        ensure!(
            !dir.try_exists()?
                && dir
                    .parent()
                    .is_some_and(|p| p.as_os_str().is_empty() || p.is_dir()),
            "use a new output folder with an existing parent"
        );
    }
    match device {
        Device::Qc => {
            if let Some(position) = vacant_position {
                let dir = folder.context("missing QC archive folder")?;
                let sample = quad::vacant(position)?;
                save_vacant(&sample, dir)?;
                return sample.report(false);
            }
            let session = quad::read()?;
            if let Some(folder) = folder {
                save_qc(&session, folder, target)?;
            }
            session.report(false)
        }
        Device::H90 => {
            let observation = midi::MidiSession::open()?.read(playlist, target)?;
            let report = observation.report();
            if let Some(folder) = folder {
                observation.save(folder)?;
            }
            Ok(report)
        }
    }
}

#[cfg(windows)]
pub(crate) fn current_h90() -> Result<archive::Checked> {
    let obs = midi::MidiSession::open()?.read(true, true)?;
    let data = serde_json::to_vec_pretty(&obs.report())?;
    let (kind, members) = obs.members(&data);
    archive::Checked::observed_h90(kind, &members)
}

/// One reviewed active-program save. The session already retains the
/// verified original, every revision and the exact working observation.
#[cfg(windows)]
pub(crate) fn h90_save_active(
    checked: &archive::Checked,
    mut plan: rigzen_core::h90::install::ActiveSave<'_>,
    key: &str,
    slot: u8,
    dir: &Path,
    attempt: &Path,
) -> Result<Value> {
    let mut session = midi::MidiSession::open()?;
    let mut observe = || -> Result<archive::Checked> {
        let fresh = session.read(true, true)?;
        let report = serde_json::to_vec_pretty(&fresh.report())?;
        let (kind, files) = fresh.members(&report);
        ensure!(
            checked.matches(kind, &files),
            "H90 changed since the last verified edit"
        );
        archive::Checked::observed_h90(kind, &files)
    };
    observe()?;
    let review = serde_json::to_vec_pretty(plan.review())?;
    prepare(dir, "review.json", &review)?;
    crate::write_new(attempt, &review)?;
    ensure!(
        crate::read(attempt)? == review,
        "H90 save intent readback mismatch"
    );
    // Verify again after the durable intent. No disk, approval or user
    // interaction can intervene after this final read.
    let fresh = observe()?.working_observation()?;
    let request = plan.authorize(key, slot, &fresh)?;
    let sent = session.save_active(request);
    let readback = session
        .read(true, true)
        .and_then(|a| a.save(&dir.join("after")));
    if let Ok(bytes) = &sent {
        crate::write_new(&dir.join("events.syx"), bytes)?;
    }
    let evidence = readback
        .context("missing H90 saved readback")?
        .working_observation()?;
    let events = sent.context("incomplete H90 save notifications")?;
    let result = plan.verify(&evidence, &events)?;
    finish(dir, result)
}

#[cfg(windows)]
pub(crate) fn h90_edit(
    checked: &archive::Checked,
    mut trial: rigzen_core::h90::install::ParameterTrial<'_>,
    id: &str,
    dir: &Path,
) -> Result<Value> {
    use crate::{stage, write_new};
    use rigzen_core::h90::install::WorkingObservation;

    let out = std::path::absolute(dir)?;
    let marker = out
        .parent()
        .context("missing H90 output parent")?
        .join(format!("h90-edit-{id}.attempt.json"));
    ensure!(
        !out.try_exists()? && !marker.try_exists()?,
        "existing H90 trial or attempt. Inspect before any further edit"
    );
    let mut io = midi::MidiSession::open()?;
    let observed = io.read(true, true)?;
    let data = serde_json::to_vec_pretty(&observed.report())?;
    let (kind, files) = observed.members(&data);
    ensure!(
        checked.matches(kind, &files),
        "H90 state changed since review"
    );
    if trial.review()["edit_count"] == 0 {
        let mut result = trial.review().clone();
        result["current_observation_verified"] = true.into();
        return Ok(result);
    }
    let members = files.into_iter().map(|(k, v)| (k, v.to_vec())).collect();
    let fresh = WorkingObservation::from_capture(checked.fingerprint.clone(), &members)?;
    let mut request = trial.authorize(id, &fresh)?;
    stage::create(&out)?;
    write_new(
        &out.join("review.json"),
        &serde_json::to_vec_pretty(trial.review())?,
    )?;
    write_new(&marker, crate::DELIVERY_INTENT)?;
    // Once delivery is possible, even missing or unexpected notifications
    // must lead to readback, never to another write.
    // A bounded working read between controls is sufficient. Read and
    // preserve all saved programs once at the end of the revision.
    for i in 1..=trial.intermediate_count() {
        let delivery = io.edit_parameter(request);
        let current = io.read(false, false);
        let [events_name, snapshot_name] = archive::h90_edit_proof_names(i);
        if let Ok(bytes) = &delivery {
            write_new(&out.join(events_name), bytes)?;
        }
        let snapshot = current
            .with_context(|| {
                format!("H90 change {i} has no readback. The revision may be partial. Do not retry")
            })?
            .snapshot;
        write_new(&out.join(snapshot_name), &snapshot)?;
        let events=delivery.with_context(|| format!(
            "H90 change {i} has ambiguous notifications. Inspect the working state. Do not retry"))?;
        request = trial.advance(&snapshot, &events).with_context(|| {
            format!("H90 change {i} failed verification. No remaining changes sent. Do not retry")
        })?;
    }
    let delivery = io.edit_parameter(request);
    let after = io.read(true, true).and_then(|a| a.save(&out.join("after")));
    if let Ok(bytes) = &delivery {
        write_new(&out.join("events.syx"), bytes)?;
    }
    let readback = after
        .context("H90 delivery uncertain. Inspect with a fresh read, do not retry")?
        .working_observation()?;
    let events =
        delivery.context("ambiguous H90 edit. Inspect the independent readback, do not retry")?;
    let mut report = trial.verify(&readback, &events)?;
    report["offline_verification"] = false.into();
    write_new(
        &out.join("result.json"),
        &serde_json::to_vec_pretty(&report)?,
    )?;
    Ok(report)
}

impl midi::Observation {
    fn report(&self) -> Value {
        json!({"source":"live_working_program","sysex":self.collection.report,
                "saved_files":self.collection.programs.len()})
    }

    fn members<'a>(&'a self, data: &'a [u8]) -> (Kind, BTreeMap<String, &'a [u8]>) {
        let mut files = BTreeMap::from([
            ("report.json".into(), data),
            ("snapshot.syx".into(), self.snapshot.as_slice()),
        ]);
        for (slot, bytes) in &self.collection.programs {
            files.insert(format!("{slot:02}.pgm90"), bytes.as_ref());
        }
        let kind = if let Some(extra) = &self.target {
            files.insert("identity.syx".into(), extra.identity.as_slice());
            files.insert("effects.syx".into(), extra.effects.as_slice());
            Kind::H90Target
        } else if self.collection.programs.is_empty() {
            Kind::H90
        } else {
            Kind::H90Playlist
        };
        (kind, files)
    }

    fn save(&self, folder: &Path) -> Result<archive::Checked> {
        let data = serde_json::to_vec_pretty(&self.report())?;
        let (kind, files) = self.members(&data);
        archive::save(folder, kind, &files)
    }
}
