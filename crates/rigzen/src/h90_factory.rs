//! Private H90 reference files. No user-supplied paths or messages inside
//! the manifest. Rebuild the library from its directory on every load.
use crate::archive::member;
use anyhow::{Result, ensure};
use clap::Args;
use rigzen_core::{
    digest,
    h90::{
        factory::Library,
        install::{DeviceProfile, TargetRead},
    },
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Args)]
pub(crate) struct ReadLibrary {
    /// Explicit MIDI read. No edits, program changes or saves.
    #[arg(
        long,
        requires = "out",
        conflicts_with = "verify",
        required_unless_present = "verify"
    )]
    device: bool,
    /// New private output directory.
    #[arg(long, requires = "device")]
    out: Option<PathBuf>,
    /// Desired number of examples per algorithm (0 reads just the index, default 1).
    #[arg(long,requires="device",value_parser=clap::value_parser!(u8).range(0..=8))]
    examples_per_algorithm: Option<u8>,
    /// Include missing A and B references alongside the requested sample.
    #[arg(long, requires = "device")]
    both_sides: bool,
    /// Verify a local library offline.
    #[arg(long)]
    verify: Option<PathBuf>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Index {
    format: String,
    version: u8,
    examples_per_algorithm: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    both_sides: Option<bool>,
    count: String,
    directory: String,
    identity: String,
    effects: String,
    programs: BTreeMap<u32, String>,
}

fn program(n: u32) -> String {
    format!("program-{n:04}.pgm90")
}

fn checked(path: &Path, name: &str, expected: &str) -> Result<Vec<u8>> {
    let bytes = member(path, name)?;
    ensure!(
        digest(&bytes) == expected,
        "H90 library file changed: {name}"
    );
    Ok(bytes)
}

fn open(path: &Path, profile: Option<&DeviceProfile>) -> Result<Library> {
    ensure!(
        path.symlink_metadata()?.is_dir(),
        "expected a private H90 library"
    );
    let record = member(path, "library.json")?;
    let idx: Index = serde_json::from_slice(&record)?;
    ensure!(
        idx.format == "rigzen.h90-library-index"
            && matches!((idx.version, idx.both_sides), (1, None) | (2, Some(true)))
            && (idx.version == 1 || idx.examples_per_algorithm > 0)
            && idx.examples_per_algorithm <= 8
            && idx.programs.len() <= 8192
            && record == serde_json::to_vec_pretty(&idx)?,
        "invalid H90 library index"
    );
    let target = TargetRead {
        identity: checked(path, "identity.syx", &idx.identity)?,
        effects: checked(path, "effects.syx", &idx.effects)?,
    }
    .profile()?;
    ensure!(
        profile.is_none_or(|p| *p == target),
        "H90 library belongs to a different device or firmware"
    );
    let mut programs = BTreeMap::new();
    let mut remaining = 32usize * 1024 * 1024;
    for (n, sha) in idx.programs {
        ensure!((1..=8192).contains(&n), "invalid H90 library index");
        let bytes = checked(path, &program(n), &sha)?;
        ensure!(bytes.len() <= remaining, "H90 library exceeds export limit");
        remaining -= bytes.len();
        programs.insert(n, bytes);
    }
    Library::replay_selection(
        &target,
        idx.examples_per_algorithm.into(),
        idx.both_sides.unwrap_or(false),
        checked(path, "count.syx", &idx.count)?,
        checked(path, "directory.syx", &idx.directory)?,
        programs,
    )
}

pub(crate) fn load(path: &Path, profile: &DeviceProfile) -> Result<Library> {
    // An explicit archive manifest opts into private, slot-indexed references.
    // A broken library directory must never fall back to a different source.
    if path.file_name().is_some_and(|n| n == "manifest.json") {
        let dir = path
            .parent()
            .ok_or_else(|| anyhow::anyhow!("missing H90 archive directory"))?;
        let playlist = crate::archive::checked(dir)?.installation_playlist()?;
        ensure!(
            playlist.device_profile()? == profile,
            "different H90 playlist target"
        );
        return Library::from_playlist(playlist);
    }
    open(path, Some(profile))
}

#[cfg(any(windows, target_os = "macos"))]
fn collect(path: &Path, examples: u8, both_sides: bool) -> Result<Library> {
    use crate::{stage, write_new};
    ensure!(
        !both_sides || examples > 0,
        "--both-sides requires a nonzero example count"
    );
    stage::create(path)?;
    let (target, data) = crate::live::h90_library(examples.into(), both_sides)?;
    let store = |file: &str, bytes: &[u8]| -> Result<String> {
        write_new(&path.join(file), bytes)?;
        Ok(digest(bytes))
    };
    let index = Index {
        format: "rigzen.h90-library-index".into(),
        version: if both_sides { 2 } else { 1 },
        examples_per_algorithm: examples,
        both_sides: both_sides.then_some(true),
        identity: store("identity.syx", &target.identity)?,
        effects: store("effects.syx", &target.effects)?,
        count: store("count.syx", &data.count)?,
        directory: store("directory.syx", &data.directory)?,
        programs: data
            .programs
            .iter()
            .map(|(&n, v)| Ok((n, store(&program(n), v)?)))
            .collect::<Result<_>>()?,
    };
    write_new(
        &path.join("library.json"),
        &serde_json::to_vec_pretty(&index)?,
    )?;
    load(path, data.profile())
}

impl ReadLibrary {
    pub(crate) fn run(self) -> Result<Value> {
        if let Some(path) = self.verify {
            let mut r = open(&path, None)?.summary();
            r["device_access"] = false.into();
            return Ok(r);
        }
        #[cfg(any(windows, target_os = "macos"))]
        {
            let path = self
                .out
                .as_deref()
                .filter(|_| self.device)
                .ok_or_else(|| anyhow::anyhow!("expected --device and --out"))?;
            let mut r = collect(
                path,
                self.examples_per_algorithm.unwrap_or(1),
                self.both_sides,
            )?
            .summary();
            r["device_access"] = true.into();
            r["working_and_playlist_unchanged"] = true.into();
            Ok(r)
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        anyhow::bail!("live H90 library access requires Windows or macOS")
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;
    #[test]
    fn library_replay_cannot_open_the_device_or_request_other_files() {
        let parse = |args: &[&str]| {
            crate::Cli::try_parse_from(
                ["rigzen", "h90-library"]
                    .into_iter()
                    .chain(args.iter().copied()),
            )
        };
        assert!(parse(&["--verify", "private"]).is_ok());
        assert!(parse(&["--device", "--out", "new", "--both-sides"]).is_ok());
        assert!(parse(&["--verify", "private", "--both-sides"]).is_err());
        assert!(parse(&["--device", "--out", "private"]).is_ok());
        for invalid in [
            &[][..],
            &["--out", "folder"],
            &["--device"],
            &["--verify", "x", "--device", "--out", "folder"],
            &["--verify", "x", "--examples-per-algorithm", "0"],
            &[
                "--device",
                "--out",
                "folder",
                "--examples-per-algorithm",
                "9",
            ],
        ] {
            assert!(parse(invalid).is_err());
        }
    }
}
