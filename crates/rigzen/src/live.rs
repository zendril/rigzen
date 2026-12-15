//! Only the explicit devices, monitor and read CLI commands enter this module.
mod midi;
mod quad;
use crate::{
    Device,
    archive::{self, Kind},
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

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
            let mut qc = rigzen_core::qc::parse_binary(&session.preset)?;
            qc.firmware = Some(session.firmware.clone());
            qc.active_scene = Some(
                qc.scenes
                    .keys()
                    .copied()
                    .nth(session.active_scene)
                    .ok_or_else(|| anyhow::anyhow!("invalid QC scene"))?,
            );
            let report = json!({"source":"live_working_grid","session":session,"qc":qc});
            if let Some(folder) = folder {
                // Persist private comparison data only in the local archive.
                let mut private = report.clone();
                private["session"]["binding"] = serde_json::to_value(&session.binding)?;
                let data = serde_json::to_vec_pretty(&private)?;
                archive::save(
                    folder,
                    Kind::Qc,
                    &BTreeMap::from([
                        ("report.json".into(), data.as_slice()),
                        ("working.pb".into(), session.preset.as_slice()),
                    ]),
                )?;
            }
            Ok(report)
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
