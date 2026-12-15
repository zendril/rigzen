//! Explicit CLI hardware access only. No device operations during startup.
mod midi;
mod quad;
use crate::{
    Device,
    archive::{self, Kind},
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

use rigzen_core::{
    capture::{CopyCheck, CopyPermit},
    qc::wire::{CopyStep, LiveSnapshot},
};

fn save_qc(session: &LiveSnapshot, folder: &Path) -> Result<()> {
    let data = serde_json::to_vec_pretty(&session.report(true)?)?;
    archive::save(
        folder,
        Kind::Qc,
        &BTreeMap::from([
            ("report.json".into(), data.as_slice()),
            ("working.pb".into(), session.preset.as_slice()),
        ]),
    )?;
    archive::checked(folder)?.qc()?;
    Ok(())
}

pub fn copy(permit: CopyPermit, folder: &Path) -> Result<CopyCheck> {
    use crate::{stage, write_new};
    let record = permit.record()?;
    stage::create(folder)?;
    write_new(&folder.join("copy.json"), &record)?;
    ensure!(
        archive::member(folder, "copy.json")? == record,
        "copy record readback mismatch"
    );
    let result = quad::copy(permit, |step, session| {
        let sub = match step {
            CopyStep::Before => "before",
            CopyStep::After => "after",
        };
        save_qc(session, &folder.join(sub))?;
        if matches!(step, CopyStep::Before) {
            // This is an intent marker, never proof of delivery.
            write_new(
                &folder.join("intent.json"),
                br#"{"delivery":"unknown","automatic_retry":false}"#,
            )?;
        }
        Ok(())
    })?;
    write_new(
        &folder.join("result.json"),
        &serde_json::to_vec_pretty(&result)?,
    )?;
    Ok(result)
}

pub fn monitor(name: Option<&str>, seconds: u8) -> Result<Value> {
    midi::monitor(name, seconds)
}

pub fn devices() -> Result<Value> {
    let (inputs, outputs) = midi::counts()?;
    Ok(json!({"qc_full_size_candidates":quad::count()?,
        "h90_pedal_inputs":inputs,"h90_pedal_outputs":outputs}))
}

pub fn read(device: Device, folder: Option<&Path>, playlist: bool) -> Result<Value> {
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
            let session = quad::read()?;
            if let Some(folder) = folder {
                save_qc(&session, folder)?;
            }
            session.report(false)
        }
        Device::H90 => {
            let (collection, raw) = midi::read(playlist)?;
            let report = json!({"source":"live_working_program","sysex":collection.report,
                "saved_files":collection.programs.len()});
            if let Some(folder) = folder {
                let data = serde_json::to_vec_pretty(&report)?;
                let mut files = BTreeMap::from([
                    ("report.json".into(), data.as_slice()),
                    ("snapshot.syx".into(), raw.as_slice()),
                ]);
                for (slot, bytes) in &collection.programs {
                    files.insert(format!("{slot:02}.pgm90"), bytes.as_ref());
                }
                archive::save(
                    folder,
                    if playlist {
                        Kind::H90Playlist
                    } else {
                        Kind::H90
                    },
                    &files,
                )?;
            }
            Ok(report)
        }
    }
}
