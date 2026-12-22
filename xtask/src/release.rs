//! Only a locally built, byte-checked package may run a smoke test.
use crate::archive::{self, Files};
use anyhow::{Context, Result, ensure};
use regex::Regex;
use rigzen_core::digest;
use serde::Serialize;
use std::{
    collections::BTreeSet,
    env, fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::LazyLock,
};

#[cfg(test)]
mod tests;

const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const NOTICES: &str = "THIRD-PARTY-NOTICES.txt";
const DOCS: &[&str] = &[
    "README.md",
    "docs/inventory.md",
    "docs/qc-catalog.md",
    "docs/qc-meters.md",
    "docs/qc-coupled.md",
    "docs/qc-scenes.md",
    "docs/qc-dependent-scenes.md",
    "docs/qc-adoption.md",
    "docs/qc-reopen.md",
    "docs/qc-sidechain.md",
    "docs/qc-chain.md",
    "docs/qc-routing.md",
    "docs/qc-structure.md",
    "docs/build.md",
    "docs/recipes.md",
    "docs/qc.md",
    "docs/qc-usb.md",
    "docs/h90.md",
    "docs/h90-native.md",
    "docs/h90-live-save.md",
    "docs/scene-map.md",
    "docs/roadmap.md",
    "docs/profiles.md",
    "docs/device-profiles.md",
    "docs/source.md",
    "docs/install.md",
];

// A guide may land independently of the tooling. Only these named guides
// may be added. Collection uses the same list from its trusted checkout.
fn guides(root: &Path) -> Result<Vec<&'static str>> {
    let mut names = DOCS.to_vec();
    for name in ["docs/tone-parameters.md", "docs/audio.md", "docs/sweep.md"] {
        if root.join(name).try_exists()? {
            names.push(name);
        }
    }
    Ok(names)
}

#[derive(Clone, Copy, Serialize)]
pub struct Platform {
    platform: &'static str,
    runner: &'static str,
    target: &'static str,
}

const fn entry(platform: &'static str, runner: &'static str, target: &'static str) -> Platform {
    Platform {
        platform,
        runner,
        target,
    }
}

const PLATFORMS: [Platform; 5] = [
    entry("windows-x64", "windows-latest", "x86_64-pc-windows-msvc"),
    entry("macos-arm64", "macos-15", "aarch64-apple-darwin"),
    entry("macos-x64", "macos-15-intel", "x86_64-apple-darwin"),
    entry("linux-x64", "ubuntu-24.04", "x86_64-unknown-linux-gnu"),
    entry(
        "linux-arm64",
        "ubuntu-24.04-arm",
        "aarch64-unknown-linux-gnu",
    ),
];

pub fn platform(name: &str) -> Option<Platform> {
    PLATFORMS.into_iter().find(|p| p.platform == name)
}

impl Platform {
    pub fn windows(self) -> bool {
        self.platform.starts_with("windows-")
    }
    pub fn exe(self) -> &'static str {
        if self.windows() {
            "rigzen.exe"
        } else {
            "rigzen"
        }
    }
    pub fn members(self, guides: &[&'static str]) -> impl Iterator<Item = &'static str> {
        guides.iter().copied().chain([NOTICES, self.exe()])
    }
    fn filename(self) -> String {
        let ext = if self.windows() { "zip" } else { "tar.gz" };
        format!("rigzen-v{VERSION}-{}.{ext}", self.platform)
    }
}

pub fn plan(reference: &str) -> Result<String> {
    let tag = format!("v{VERSION}");
    ensure!(
        Regex::new(r"^v[0-9]+\.[0-9]+\.[0-9]+(?:-[a-zA-Z0-9_.-]+)?$")?.is_match(&tag),
        "Invalid release version"
    );
    if let Some(pushed) = reference.strip_prefix("refs/tags/") {
        ensure!(pushed == tag, "Tag does not match the workspace version");
    }
    let matrix = serde_json::json!({"include": PLATFORMS});
    Ok(format!("tag={tag}\nmatrix={matrix}"))
}

pub fn remap(root: &Path) -> Result<()> {
    let home = env::home_dir().context("home directory required")?;
    let roots = [
        (home.clone(), "home"),
        (
            env::var_os("CARGO_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(".cargo")),
            "cargo",
        ),
        (
            env::var_os("RUSTUP_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(".rustup")),
            "rustup",
        ),
        (root.to_owned(), "src"),
    ];
    let flags =
        roots.map(|(path, dest)| format!("--remap-path-prefix={}=/build/{dest}", path.display()));
    ensure!(
        flags.iter().all(|s| !s.contains(['\n', '\r', '\x1f'])),
        "invalid build root"
    );
    let mut file = fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(env::var("GITHUB_ENV")?)?;
    writeln!(file, "CARGO_ENCODED_RUSTFLAGS={}", flags.join("\x1f"))?;
    Ok(())
}

fn read(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let meta = path.symlink_metadata().context("missing release input")?;
    ensure!(
        meta.is_file() && (1..limit).contains(&meta.len()),
        "invalid release input"
    );
    let mut bytes = Vec::new();
    fs::File::open(path)?.take(limit).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 == meta.len(),
        "release input changed while reading"
    );
    Ok(bytes)
}

fn stage(path: &Path, data: &[u8]) -> Result<()> {
    let mut tmp =
        tempfile::NamedTempFile::new_in(path.parent().context("missing release directory")?)?;
    tmp.write_all(data)?;
    tmp.flush()?;
    tmp.persist_noclobber(path)?;
    Ok(())
}

fn check_doc_links(files: &Files) -> Result<()> {
    static LINKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\]\(([^\s()]+)\)").unwrap());
    for name in files.keys().filter(|path| path.ends_with(".md")) {
        for link in LINKS.captures_iter(std::str::from_utf8(&files[name])?) {
            let target = link[1].split('#').next().unwrap();
            if target.is_empty()
                || ["https://", "http://", "mailto:"]
                    .iter()
                    .any(|s| target.starts_with(s))
            {
                continue;
            }
            // Archive names use forward slashes even on Windows.
            let mut parts: Vec<_> = name.split('/').collect();
            parts.pop();
            ensure!(!target.starts_with('/'), "Unpackaged link in {name}");
            for part in target.split('/') {
                match part {
                    "." | "" => (),
                    ".." => {
                        parts
                            .pop()
                            .with_context(|| format!("Unpackaged link in {name}"))?;
                    }
                    _ => parts.push(part),
                }
            }
            ensure!(
                files.contains_key(&parts.join("/")),
                "Unpackaged link in {name}"
            );
        }
    }
    Ok(())
}

fn checksum(name: &str, data: &[u8]) -> String {
    format!("{}  {name}\n", digest(data))
}

pub fn pack(
    root: &Path,
    target: &Path,
    p: Platform,
    smoke: impl FnOnce(&Path) -> Result<()>,
) -> Result<()> {
    let out = root.join("dist");
    fs::create_dir_all(&out)?;
    let name = p.filename();
    let archive = out.join(&name);
    let sidecar = out.join(format!("{name}.sha256"));
    ensure!(
        !archive.try_exists()?
            && !sidecar.try_exists()?
            && !archive.is_symlink()
            && !sidecar.is_symlink(),
        "Existing package or checksum"
    );
    let source = |key: &str| {
        let path = if key == p.exe() {
            target.join(p.target).join("release").join(key)
        } else if key == NOTICES {
            target.join(key)
        } else {
            root.join(key)
        };
        read(&path, archive::MAX_FILE).with_context(|| format!("reading {key}"))
    };
    let docs = guides(root)?;
    let files = p
        .members(&docs)
        .map(|key| Ok((key.to_owned(), source(key)?)))
        .collect::<Result<Files>>()?;
    let data = archive::encode(&files, p)?;
    drop(files);
    verify_local(&data, p, &docs, source, smoke)?;
    stage(&archive, &data)?;
    ensure!(
        read(&archive, archive::MAX_PACKAGE)? == data,
        "Package changed after verification"
    );
    stage(&sidecar, checksum(&name, &data).as_bytes())
}

fn verify_local(
    data: &[u8],
    p: Platform,
    docs: &[&'static str],
    source: impl Fn(&str) -> Result<Vec<u8>>,
    smoke: impl FnOnce(&Path) -> Result<()>,
) -> Result<()> {
    let files = archive::contents(data, p, docs)?;
    for (key, bytes) in &files {
        ensure!(
            *bytes == source(key)?,
            "Archive differs from build for {key}"
        );
    }
    check_doc_links(&files)?;
    let work = tempfile::tempdir()?;
    let local = work.path().join(p.exe());
    fs::write(&local, &files[p.exe()])?;
    smoke(&local)
}

fn exact_entries(root: &Path, names: impl IntoIterator<Item = String>) -> Result<bool> {
    let actual = fs::read_dir(root)?
        .map(|e| e.map(|v| v.file_name()))
        .collect::<std::io::Result<BTreeSet<_>>>()?;
    Ok(actual == names.into_iter().map(std::ffi::OsString::from).collect())
}

fn check_paths(files: &Files) -> Result<()> {
    static PATHS: LazyLock<Vec<Vec<u8>>> = LazyLock::new(|| {
        [r"\Users\", "/Users/", "/home/runner/", r"\actions-runner\"]
            .into_iter()
            .flat_map(|s| {
                [
                    s.as_bytes().to_vec(),
                    s.encode_utf16().flat_map(u16::to_le_bytes).collect(),
                ]
            })
            .collect()
    });
    for bytes in files.values() {
        for marker in PATHS.iter() {
            ensure!(
                !bytes.windows(marker.len()).any(|window| window == marker),
                "Build profile path in archive"
            );
        }
    }
    Ok(())
}

/// Verify all downloaded data before creating the output. This path never runs a package.
pub fn collect(root: &Path, source: &Path, out: &Path) -> Result<()> {
    ensure!(
        exact_entries(source, PLATFORMS.map(|p| p.platform.to_owned()))?,
        "Incomplete build matrix"
    );
    let mut sums = String::new();
    let mut packages = Vec::new();
    let docs = guides(root)?;
    for p in PLATFORMS {
        let dir = source.join(p.platform);
        let name = p.filename();
        let sidecar = format!("{name}.sha256");
        ensure!(
            dir.symlink_metadata()?.is_dir()
                && exact_entries(&dir, [name.clone(), sidecar.clone()])?,
            "Unexpected artifact files"
        );
        let data = read(&dir.join(&name), archive::MAX_PACKAGE)?;
        let sum = checksum(&name, &data);
        ensure!(
            read(&dir.join(sidecar), 1024)? == sum.as_bytes(),
            "Checksum mismatch"
        );
        let files = archive::contents(&data, p, &docs)?;
        for &doc in &docs {
            let normalize = |s: &str| s.replace("\r\n", "\n");
            ensure!(
                normalize(std::str::from_utf8(&files[doc])?)
                    == normalize(&fs::read_to_string(root.join(doc))?),
                "Unexpected {doc}"
            );
        }
        check_doc_links(&files)?;
        check_paths(&files)?;
        sums.push_str(&sum);
        packages.push((name, data));
    }
    fs::create_dir(out)?;
    for (name, data) in packages {
        stage(&out.join(name), &data)?;
    }
    stage(&out.join("SHA256SUMS"), sums.as_bytes())?;
    println!("Verified {} archives for v{VERSION}", PLATFORMS.len());
    Ok(())
}
