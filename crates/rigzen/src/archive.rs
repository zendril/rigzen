//! Only fixed file names may be written or verified. The manifest goes last.
use crate::read;
use anyhow::{Context, Result, ensure};
use rigzen_core::{
    capture::{H90, Qc},
    digest,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Qc,
    QcTarget,
    QcVacant,
    QcCreated,
    H90,
    H90Playlist,
    H90Target,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    schema: u8,
    kind: Kind,
    #[serde(deserialize_with = "unique_digests")]
    sha256: BTreeMap<String, String>,
}

fn unique_digests<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<BTreeMap<String, String>, D::Error> {
    use serde::de::{Error, MapAccess, Visitor};
    struct Digests;
    impl<'de> Visitor<'de> for Digests {
        type Value = BTreeMap<String, String>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("one digest per capture file")
        }
        fn visit_map<M: MapAccess<'de>>(
            self,
            mut map: M,
        ) -> std::result::Result<Self::Value, M::Error> {
            let mut hashes = BTreeMap::new();
            while let Some((name, hash)) = map.next_entry()? {
                if hashes.len() >= 103 || hashes.insert(name, hash).is_some() {
                    return Err(M::Error::custom("duplicate or excessive capture entries"));
                }
            }
            Ok(hashes)
        }
    }
    d.deserialize_map(Digests)
}

impl Kind {
    fn qc(self) -> bool {
        matches!(self, Kind::Qc | Kind::QcTarget)
    }
    pub(crate) fn playlist(self) -> bool {
        matches!(self, Kind::H90Playlist | Kind::H90Target)
    }
    fn files(self) -> Vec<String> {
        let mut names = vec!["report.json".into()];
        match self {
            Kind::Qc | Kind::QcTarget | Kind::QcVacant | Kind::QcCreated => {
                names.push("working.pb".into())
            }
            Kind::H90 | Kind::H90Playlist | Kind::H90Target => names.push("snapshot.syx".into()),
        }
        if matches!(self, Kind::QcTarget | Kind::QcVacant | Kind::QcCreated) {
            names.extend(["setlist.pb".into(), "model-repo.bin".into()]);
        }
        if self == Kind::H90Target {
            names.extend(["identity.syx".into(), "effects.syx".into()]);
        }
        if self.playlist() {
            names.extend((1..=99).map(|i| format!("{i:02}.pgm90")));
        }
        names
    }
}

const MANIFEST: &str = "manifest.json";

fn save_grid(
    dir: &Path,
    kind: Kind,
    report: serde_json::Value,
    grid: &[u8],
    (listing, catalog): (&[u8], &[u8]),
) -> Result<Checked> {
    let data = serde_json::to_vec_pretty(&report)?;
    let files = BTreeMap::from([
        ("report.json".into(), data.as_slice()),
        ("working.pb".into(), grid),
        ("setlist.pb".into(), listing),
        ("model-repo.bin".into(), catalog),
    ]);
    save(dir, kind, &files)
}

pub(crate) fn save_created(sample: &rigzen_core::qc::wire::CreatedGrid, dir: &Path) -> Result<()> {
    save_grid(
        dir,
        Kind::QcCreated,
        sample.report(true)?,
        sample.working_grid(),
        sample.target_data(),
    )?
    .created()?;
    Ok(())
}

pub(crate) fn save_vacant(sample: &rigzen_core::qc::wire::VacantGrid, dir: &Path) -> Result<()> {
    save_grid(
        dir,
        Kind::QcVacant,
        sample.report(true)?,
        sample.working_grid(),
        sample.target_data(),
    )?
    .vacant()?;
    Ok(())
}

pub(crate) fn record_intent(folder: &Path) -> Result<()> {
    // This is an intent marker, never proof of delivery.
    let intent = crate::DELIVERY_INTENT;
    crate::write_new(&folder.join("intent.json"), intent)?;
    ensure!(
        member(folder, "intent.json")? == intent,
        "intent readback mismatch"
    );
    Ok(())
}

pub fn save(folder: &Path, kind: Kind, files: &BTreeMap<String, &[u8]>) -> Result<Checked> {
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
    let record = serde_json::to_vec_pretty(&manifest)?;
    write_new(&folder.join(MANIFEST), &record)?;
    let verified = checked(folder)?;
    ensure!(
        verified.fingerprint == digest(&record) && verified.matches(kind, files),
        "written archive differs from original observation"
    );
    Ok(verified)
}

pub struct Checked {
    manifest: Manifest,
    pub fingerprint: String,
    files: BTreeMap<String, Vec<u8>>,
}

impl Checked {
    /// In-memory mirror of the private manifest. This lets a working
    /// preview compare a fresh observation without exporting the playlist.
    #[cfg(windows)]
    pub(crate) fn observed_h90(kind: Kind, files: &BTreeMap<String, &[u8]>) -> Result<Self> {
        ensure!(
            kind == Kind::H90Target
                && files.len() == kind.files().len()
                && kind.files().iter().all(|k| files
                    .get(k)
                    .is_some_and(|v| (1..=rigzen_core::MAX_INPUT_BYTES).contains(&v.len()))),
            "incomplete H90 target reply"
        );
        let manifest = Manifest {
            schema: 1,
            kind,
            sha256: files.iter().map(|(k, v)| (k.clone(), digest(v))).collect(),
        };
        Ok(Self {
            fingerprint: digest(&serde_json::to_vec_pretty(&manifest)?),
            manifest,
            files: files.iter().map(|(k, v)| (k.clone(), v.to_vec())).collect(),
        })
    }

    // Duplicate only already checked members into a private installation
    // session. A changed manifest cannot silently rebind the review.
    pub(crate) fn duplicate(&self, folder: &Path) -> Result<()> {
        let files = self
            .files
            .iter()
            .map(|(k, v)| (k.clone(), v.as_slice()))
            .collect();
        let copy = save(folder, self.manifest.kind, &files)?;
        ensure!(
            copy.fingerprint == self.fingerprint,
            "archive digest changed while preparing installation"
        );
        Ok(())
    }

    pub(super) fn matches(&self, kind: Kind, observed: &BTreeMap<String, &[u8]>) -> bool {
        self.manifest.kind == kind
            && self.files.len() == observed.len()
            && self
                .files
                .iter()
                .all(|(file, data)| observed.get(file).copied() == Some(data.as_slice()))
    }

    pub(crate) fn h90_target(&self) -> bool {
        self.manifest.kind == Kind::H90Target
    }

    pub(crate) fn qc_catalog(&self) -> Result<&[u8]> {
        self.files
            .get("model-repo.bin")
            .map(Vec::as_slice)
            .context("expected a QC capture with a model repository")
    }

    pub fn checkpoint_grid(&self) -> Result<&[u8]> {
        if self.manifest.kind == Kind::QcVacant {
            self.vacant()?;
        } else {
            self.qc()?;
        }
        Ok(&self.files["working.pb"])
    }

    pub fn created(&self) -> Result<rigzen_core::qc::wire::CreatedGrid> {
        ensure!(
            self.manifest.kind == Kind::QcCreated,
            "expected a QC post-create observation"
        );
        rigzen_core::qc::wire::CreatedGrid::decode(
            &self.files["report.json"],
            &self.files["working.pb"],
            &self.files["setlist.pb"],
            &self.files["model-repo.bin"],
        )
    }

    pub fn vacant(&self) -> Result<rigzen_core::qc::wire::VacantGrid> {
        ensure!(
            self.manifest.kind == Kind::QcVacant,
            "expected a QC vacant-position observation"
        );
        rigzen_core::qc::wire::VacantGrid::decode(
            &self.files["report.json"],
            &self.files["working.pb"],
            &self.files["setlist.pb"],
            &self.files["model-repo.bin"],
        )
    }

    pub fn qc(&self) -> Result<Qc> {
        ensure!(self.manifest.kind.qc(), "expected a QC capture");
        let capture = Qc::decode(
            self.fingerprint.clone(),
            &self.files["report.json"],
            &self.files["working.pb"],
        )?;
        if self.manifest.kind == Kind::QcTarget {
            capture.with_target(&self.files["setlist.pb"], &self.files["model-repo.bin"])
        } else {
            Ok(capture)
        }
    }
    pub fn working_observation(&self) -> Result<rigzen_core::h90::install::WorkingObservation> {
        ensure!(
            self.manifest.kind.playlist(),
            "working observation needs a complete H90 playlist capture"
        );
        rigzen_core::h90::install::WorkingObservation::from_capture(
            self.fingerprint.clone(),
            &self.files,
        )
    }
    pub fn installation_playlist(&self) -> Result<rigzen_core::h90::install::Playlist> {
        ensure!(
            self.manifest.kind.playlist(),
            "installation needs a complete H90 playlist capture"
        );
        rigzen_core::h90::install::Playlist::from_capture(self.fingerprint.clone(), &self.files)
    }
    pub fn h90(&self, slot: Option<u32>) -> Result<H90> {
        ensure!(
            self.manifest.kind == Kind::H90 || self.manifest.kind.playlist(),
            "expected an H90 capture"
        );
        H90::decode(
            self.fingerprint.clone(),
            &self.files,
            self.manifest.kind.playlist(),
            slot,
        )
    }
}

/// Shared by the Windows H90 writer and offline replay on every platform.
pub(crate) fn h90_edit_proof_names(index: usize) -> [String; 2] {
    [
        format!("step-{index:02}-events.syx"),
        format!("step-{index:02}-snapshot.syx"),
    ]
}

pub(crate) fn member(folder: &Path, name: &str) -> Result<Vec<u8>> {
    let path = folder.join(name);
    ensure!(
        path.symlink_metadata()?.is_file(),
        "unexpected file type: {name}"
    );
    read(&path)
}

pub fn fingerprint(folder: &Path) -> Result<String> {
    Ok(digest(&member(folder, MANIFEST)?))
}

pub fn checked(folder: &Path) -> Result<Checked> {
    ensure!(
        folder.symlink_metadata()?.is_dir(),
        "expected a regular capture directory"
    );
    // The same buffers are used for the hash check and for decoding.
    let bytes = member(folder, MANIFEST)?;
    let manifest: Manifest = serde_json::from_slice(&bytes)?;
    ensure!(manifest.schema == 1, "unsupported manifest version");
    let names = manifest.kind.files();
    ensure!(
        manifest.sha256.len() == names.len(),
        "unexpected manifest entries"
    );
    let mut files = BTreeMap::new();
    let mut saved_bytes = 0;
    // Never follow filenames supplied by the manifest.
    for name in names {
        let expected = manifest
            .sha256
            .get(&name)
            .context("missing manifest entry")?;
        let data = member(folder, &name)?;
        if name.ends_with(".pgm90") {
            saved_bytes += data.len();
            ensure!(
                saved_bytes <= 32 * 1024 * 1024,
                "H90 playlist exceeds export limit"
            );
        }
        ensure!(
            !data.is_empty() && &digest(&data) == expected,
            "checksum mismatch: {name}"
        );
        files.insert(name, data);
    }
    let checked = Checked {
        manifest,
        fingerprint: digest(&bytes),
        files,
    };
    if checked.manifest.kind == Kind::QcCreated {
        checked.created()?;
    }
    if checked.manifest.kind == Kind::QcVacant {
        checked.vacant()?;
    }
    if checked.manifest.kind == Kind::QcTarget {
        checked.qc()?;
    }
    if checked.manifest.kind == Kind::H90Target {
        checked.installation_playlist()?;
    }
    Ok(checked)
}

pub fn verify(folder: &Path) -> Result<Manifest> {
    let capture = checked(folder)?;
    let kind = capture.manifest.kind;
    match kind {
        Kind::QcCreated => {
            capture.created()?;
        }
        Kind::QcVacant => {
            capture.vacant()?;
        }
        Kind::Qc | Kind::QcTarget => {
            capture.qc()?;
        }
        Kind::H90 | Kind::H90Playlist | Kind::H90Target => {
            H90::decode(capture.fingerprint, &capture.files, kind.playlist(), None)?;
        }
    }
    Ok(capture.manifest)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeated_manifest_keys_are_ambiguous() {
        let input = br#"{"schema":1,"kind":"qc","sha256":{"working.pb":"one","working.pb":"two"}}"#;
        assert!(serde_json::from_slice::<Manifest>(input).is_err());
    }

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
        let baseline = save(&folder, Kind::Qc, &files)?;
        assert!(baseline.matches(Kind::Qc, &files));
        assert!(!baseline.matches(Kind::H90, &files));
        let mut observed = files.clone();
        observed.insert("working.pb".into(), b"other");
        assert!(!baseline.matches(Kind::Qc, &observed));
        observed.remove("working.pb");
        assert!(!baseline.matches(Kind::Qc, &observed));
        observed = files.clone();
        observed.insert("extra".into(), b"unknown");
        assert!(!baseline.matches(Kind::Qc, &observed));
        assert!(save(&folder, Kind::Qc, &files).is_err());
        checked(&folder)?;
        // Matching file digests are insufficient to verify invalid device data.
        assert!(verify(&folder).is_err());
        std::fs::write(folder.join("working.pb"), b"changed")?;
        assert!(checked(&folder).is_err());
        for name in ["working.pb", "report.json", MANIFEST] {
            std::fs::remove_file(folder.join(name))?;
        }
        std::fs::remove_dir(folder)?;
        Ok(())
    }
}
