//! Profile files are private and only resolved by an explicit CLI argument.
//! No MCP tool can select a path or replace an input after startup.
use crate::{archive, read, write_new};
use anyhow::{Context, Result, ensure};
use clap::Args;
use rigzen_core::{Rig, capture::Policy, digest};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Args)]
pub struct Create {
    /// First QC capture is the target. Repeat for other possible H90 users.
    #[arg(long, required = true)]
    qc: Vec<PathBuf>,
    /// Historical QC binary export for dependency checks only. Repeat as needed.
    #[arg(long)]
    reference_qc: Vec<PathBuf>,
    /// Capture produced by read h90 --playlist.
    #[arg(long)]
    h90: PathBuf,
    /// Saved H90 position to review, numbered 1 through 99.
    #[arg(long)]
    slot: u32,
    /// MIDI channel, 1 through 16.
    #[arg(long)]
    channel: u8,
    /// Raw program number for H90 slot 1.
    #[arg(long)]
    first_pc: u8,
    /// Protected zero-based QC positions across all included setlists.
    #[arg(long, value_delimiter = ',')]
    protect_qc: Vec<u32>,
    /// Protected one-based H90 positions. Also covers their aliases.
    #[arg(long, value_delimiter = ',')]
    protect_h90: Vec<u32>,
    /// Private QC alias. This does not establish hardware identity.
    #[arg(long, default_value = "qc")]
    qc_device: String,
    /// Private H90 alias.
    #[arg(long, default_value = "h90")]
    h90_device: String,
    /// A new private JSON profile. Existing files are never replaced.
    #[arg(long)]
    out: PathBuf,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pin {
    folder: PathBuf,
    manifest_sha256: String,
}

fn portable_path(absolute: &Path, base: &Path) -> Result<PathBuf> {
    let relative = absolute.strip_prefix(base).unwrap_or(absolute);
    let path = if relative.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        relative.to_owned()
    };
    // Relative references remain usable if a capture set is moved to another OS.
    #[cfg(windows)]
    let path = PathBuf::from(
        path.to_str()
            .context("profile paths must be UTF-8")?
            .replace('\\', "/"),
    );
    Ok(path)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Reference {
    file: PathBuf,
    sha256: String,
}

impl Reference {
    fn new(file: &Path, base: &Path) -> Result<Self> {
        let absolute = std::path::absolute(file)?;
        Ok(Self {
            file: portable_path(&absolute, base)?,
            sha256: digest(&read(&absolute)?),
        })
    }

    fn open(&self, base: &Path) -> Result<rigzen_core::capture::Qc> {
        let data = read(&base.join(&self.file))?;
        ensure!(
            digest(&data) == self.sha256,
            "QC reference changed. Review the export and create a new profile"
        );
        rigzen_core::capture::Qc::historical(&data)
    }
}

impl Pin {
    fn new(folder: &Path, base: &Path) -> Result<Self> {
        let absolute = std::path::absolute(folder)?;
        let path = portable_path(&absolute, base)?;
        let manifest_sha256 = archive::fingerprint(&absolute)?;
        Ok(Self {
            folder: path,
            manifest_sha256,
        })
    }
    fn open(&self, base: &Path) -> Result<archive::Checked> {
        ensure!(!self.folder.as_os_str().is_empty(), "empty capture path");
        let data = archive::checked(&base.join(&self.folder))?;
        ensure!(
            data.fingerprint == self.manifest_sha256,
            "capture manifest changed. Review the capture and create a new profile"
        );
        Ok(data)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    schema: u8,
    qc_device: String,
    h90_device: String,
    qc: Vec<Pin>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    reference_qc: Vec<Reference>,
    h90: Pin,
    slot: u32,
    policy: Policy,
}

fn count(captures: usize, references: usize) -> Result<()> {
    ensure!(
        captures >= 1 && captures + references <= 32,
        "a profile requires a QC capture and at most 32 QC inputs"
    );
    Ok(())
}

fn base(file: &Path) -> Result<PathBuf> {
    Ok(std::path::absolute(file)?
        .parent()
        .context("missing profile parent")?
        .to_owned())
}

impl Create {
    pub fn save(self) -> Result<serde_json::Value> {
        let base = base(&self.out)?;
        ensure!(
            self.out
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json")),
            "use a new .json file for the private profile"
        );
        count(self.qc.len(), self.reference_qc.len())?;
        let data = Profile {
            schema: 1,
            qc_device: self.qc_device,
            h90_device: self.h90_device,
            qc: self
                .qc
                .iter()
                .map(|path| Pin::new(path, &base))
                .collect::<Result<_>>()?,
            reference_qc: self
                .reference_qc
                .iter()
                .map(|path| Reference::new(path, &base))
                .collect::<Result<_>>()?,
            h90: Pin::new(&self.h90, &base)?,
            slot: self.slot,
            policy: Policy {
                channel: self.channel,
                first_pc: self.first_pc,
                protected_qc_positions: self.protect_qc,
                protected_h90_slots: self.protect_h90,
            },
        };
        let bytes = serde_json::to_vec_pretty(&data)?;
        let rig = decode(&bytes, &base)?;
        write_new(&self.out, &bytes)?;
        ensure!(read(&self.out)? == bytes, "profile readback mismatch");
        Ok(rig.summary())
    }
}

pub fn load(path: &Path) -> Result<Rig> {
    decode(&read(path)?, &base(path)?)
}

fn decode(bytes: &[u8], base: &Path) -> Result<Rig> {
    ensure!(bytes.len() <= 256 * 1024, "profile exceeds 256 KiB");
    let profile: Profile = serde_json::from_slice(bytes)?;
    ensure!(profile.schema == 1, "unsupported profile schema");
    count(profile.qc.len(), profile.reference_qc.len())?;
    for label in [&profile.qc_device, &profile.h90_device] {
        ensure!(
            !label.trim().is_empty() && label.len() <= 128 && !label.contains(char::is_control),
            "invalid private device alias"
        );
    }
    let mut qc = profile
        .qc
        .iter()
        .enumerate()
        .map(|(i, pin)| {
            pin.open(base)
                .and_then(|checked| checked.qc())
                .with_context(|| format!("invalid QC capture at index {i}"))
        })
        .collect::<Result<Vec<_>>>()?;
    for (i, reference) in profile.reference_qc.iter().enumerate() {
        qc.push(
            reference
                .open(base)
                .with_context(|| format!("invalid historical QC reference at index {i}"))?,
        );
    }
    let h90 = profile.h90.open(base)?.h90(Some(profile.slot))?;
    Rig::from_captures(qc, Some(h90), Some((&profile.policy, &digest(bytes))))
}
