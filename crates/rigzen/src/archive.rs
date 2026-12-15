//! Only fixed file names may be written or verified. The manifest goes last.
use crate::read;
use anyhow::{Context, Result, ensure};
use rigzen_core::digest;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Qc,
    H90,
    H90Playlist,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    schema: u8,
    kind: Kind,
    sha256: BTreeMap<String, String>,
}

impl Kind {
    fn files(self) -> Vec<String> {
        let mut names = vec!["report.json".into()];
        match self {
            Kind::Qc => names.push("working.pb".into()),
            Kind::H90 | Kind::H90Playlist => names.push("snapshot.syx".into()),
        }
        if self == Kind::H90Playlist {
            names.extend((1..=99).map(|i| format!("{i:02}.pgm90")));
        }
        names
    }
}

const MANIFEST: &str = "manifest.json";

#[cfg(any(test, windows, target_os = "macos"))]
pub fn save(folder: &Path, kind: Kind, files: &BTreeMap<String, &[u8]>) -> Result<()> {
    use crate::write_new;
    use rigzen_core::MAX_INPUT_BYTES;
    let names = kind.files();
    ensure!(
        files.len() == names.len()
            && names.iter().all(|name| files
                .get(name)
                .is_some_and(|bytes| (1..=MAX_INPUT_BYTES).contains(&bytes.len()))),
        "incomplete or oversized export"
    );
    std::fs::create_dir(folder).context("export requires a new folder in an existing directory")?;
    let mut manifest = Manifest {
        schema: 1,
        kind,
        sha256: BTreeMap::new(),
    };
    for (name, bytes) in files {
        let path = folder.join(name);
        write_new(&path, bytes)?;
        ensure!(
            read(&path)? == *bytes,
            "export verification failed for {name}"
        );
        manifest.sha256.insert(name.clone(), digest(bytes));
    }
    write_new(
        &folder.join(MANIFEST),
        &serde_json::to_vec_pretty(&manifest)?,
    )?;
    verify(folder)?;
    Ok(())
}

pub fn verify(folder: &Path) -> Result<Manifest> {
    let manifest: Manifest = serde_json::from_slice(&read(&folder.join(MANIFEST))?)?;
    ensure!(manifest.schema == 1, "unsupported manifest version");
    let names = manifest.kind.files();
    ensure!(
        manifest.sha256.len() == names.len(),
        "unexpected manifest entries"
    );
    // Never follow filenames supplied by the manifest.
    for name in names {
        let expected = manifest
            .sha256
            .get(&name)
            .context("missing manifest entry")?;
        let path = folder.join(&name);
        ensure!(
            path.symlink_metadata()?.is_file(),
            "unexpected file type: {name}"
        );
        let bytes = read(&path)?;
        ensure!(
            !bytes.is_empty() && &digest(&bytes) == expected,
            "checksum mismatch: {name}"
        );
    }
    Ok(manifest)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refuses_overwrite_and_detects_damage() -> Result<()> {
        let folder = std::env::temp_dir().join(format!(
            "rigzen-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        let files = BTreeMap::from([
            ("working.pb".into(), b"sample".as_slice()),
            ("report.json".into(), b"{}".as_slice()),
        ]);
        save(&folder, Kind::Qc, &files)?;
        assert!(save(&folder, Kind::Qc, &files).is_err());
        verify(&folder)?;
        std::fs::write(folder.join("working.pb"), b"changed")?;
        assert!(verify(&folder).is_err());
        for name in ["working.pb", "report.json", MANIFEST] {
            std::fs::remove_file(folder.join(name))?;
        }
        std::fs::remove_dir(folder)?;
        Ok(())
    }
}
