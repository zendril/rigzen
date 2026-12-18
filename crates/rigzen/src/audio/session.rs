//! A local session is complete only after all WAVs and the manifest read back.
//! Session labels never determine filenames. Only the WAVs supply measurements.
use crate::{archive::member, stage, write_new};
use anyhow::{Context, Result, ensure};
use rigzen_core::{
    audio::{self, Comparison, MAX_WAV_BYTES, Origin, Signal},
    digest,
};
use serde::{Deserialize, Serialize};
use std::{fs::File, io::Read, path::Path};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: String,
    version: u8,
    origin: Origin,
    attenuation_db: u8,
    reference_sha256: String,
    send_wav_sha256: String,
    passes: Vec<Entry>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    label: String,
    return_sha256: String,
}

const FORMAT: &str = "rigzen.audio-session";
const SOURCE: &str = "reference.wav";
const MANIFEST: &str = "session.json";

pub(super) fn read_wav(path: &Path) -> Result<Vec<u8>> {
    ensure!(
        path.symlink_metadata()?.is_file(),
        "expected a regular WAV file"
    );
    let file = File::open(path).context("opening WAV")?;
    ensure!(file.metadata()?.is_file(), "invalid WAV file");
    let mut data = Vec::new();
    file.take(MAX_WAV_BYTES as u64 + 1).read_to_end(&mut data)?;
    ensure!(data.len() <= MAX_WAV_BYTES, "WAV exceeds 25 MiB");
    Ok(data)
}

pub(super) fn write_wav(path: &Path, data: &[u8]) -> Result<()> {
    write_new(path, data)?;
    ensure!(read_wav(path)? == data, "WAV readback mismatch");
    Ok(())
}

fn pass_name(index: usize) -> String {
    format!("pass-{:02}.wav", index + 1)
}

pub(super) fn run(
    source: &[u8],
    signal: Signal,
    labels: Vec<String>,
    origin: Origin,
    out: Option<&Path>,
    mut acquire: impl FnMut(usize, &str, &Signal) -> Result<Vec<u8>>,
) -> Result<Comparison> {
    audio::validate_labels(&labels)?;
    ensure!(
        digest(source) == signal.plan().reference_sha256,
        "reference changed"
    );
    if let Some(folder) = out {
        stage::create(folder)?;
        write_wav(&folder.join(SOURCE), source)?;
    }
    let mut takes = Vec::new();
    for (index, label) in labels.into_iter().enumerate() {
        let wav = acquire(index, &label, &signal)
            .with_context(|| format!("pass {} incomplete", index + 1))?;
        let take = signal
            .measure(&wav)
            .with_context(|| format!("invalid pass {}", index + 1))?;
        if let Some(folder) = out {
            write_wav(&folder.join(pass_name(index)), &wav)?;
        }
        if origin == Origin::QcUsb {
            super::show_levels(&label, take.levels());
        }
        takes.push((label, take));
    }
    let report = audio::compare(signal, origin, takes)?;
    if let Some(folder) = out {
        let manifest = Manifest {
            format: FORMAT.into(),
            version: 1,
            origin,
            attenuation_db: report.signal.attenuation_db,
            reference_sha256: report.signal.reference_sha256.clone(),
            send_wav_sha256: report.signal.send_wav_sha256.clone(),
            passes: report
                .passes
                .iter()
                .map(|p| Entry {
                    label: p.label.clone(),
                    return_sha256: p.return_sha256.clone(),
                })
                .collect(),
        };
        for (name, bytes) in [
            ("report.json", serde_json::to_vec_pretty(&report)?),
            (
                "rigzen-levels.html",
                super::report::render(&report).into_bytes(),
            ),
            (MANIFEST, serde_json::to_vec_pretty(&manifest)?),
        ] {
            write_new(&folder.join(name), &bytes)?;
            ensure!(
                member(folder, name)? == bytes,
                "readback mismatch for {name}"
            );
        }
    }
    Ok(report)
}

pub(crate) fn load(folder: &Path) -> Result<Comparison> {
    ensure!(
        folder.symlink_metadata()?.is_dir(),
        "expected an audio session folder"
    );
    let manifest: Manifest = serde_json::from_slice(&member(folder, MANIFEST)?)?;
    ensure!(
        manifest.format == FORMAT && manifest.version == 1,
        "unsupported audio session"
    );
    let labels = manifest
        .passes
        .iter()
        .map(|p| p.label.clone())
        .collect::<Vec<_>>();
    audio::validate_labels(&labels)?;
    let source = read_wav(&folder.join(SOURCE))?;
    ensure!(
        digest(&source) == manifest.reference_sha256,
        "audio reference checksum mismatch"
    );
    let signal = Signal::prepare(&source, manifest.attenuation_db)?;
    ensure!(
        signal.plan().send_wav_sha256 == manifest.send_wav_sha256,
        "audio send checksum mismatch"
    );
    let mut takes = Vec::new();
    for (index, entry) in manifest.passes.into_iter().enumerate() {
        let wav = read_wav(&folder.join(pass_name(index)))?;
        ensure!(
            digest(&wav) == entry.return_sha256,
            "pass {} checksum mismatch",
            index + 1
        );
        takes.push((entry.label, signal.measure(&wav)?));
    }
    audio::compare(signal, manifest.origin, takes)
}
