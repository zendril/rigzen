//! Collect notices only for normal and build dependencies reachable from rigzen.
use anyhow::{Context, Result, bail, ensure};
use regex::Regex;
use serde::Deserialize;
#[cfg(test)]
mod tests;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::LazyLock,
};

const REGISTRY: &str = "registry+https://github.com/rust-lang/crates.io-index";
// Reviewed upstream files missing from the corresponding registry archives.
// Git blobs 13562375ce8845bd1c0219b797ec4e693547e552 and 540ae4c81adb5f64a9f61e222b688880da24300e.
const COMPIO: &str = include_str!("../notices/compio.txt");
const OBJC: &str = include_str!("../notices/objc2.txt");
// Git blobs b35b54912ac435a64227b09c9347475caefa1cbd and eff62de93f8d891cdd48b24cd4f995522d87de8e.
const DASP: &str = include_str!("../notices/dasp.txt");
const ICED: &str = include_str!("../notices/iced.txt");
const CPAL: &str = "https://github.com/RustAudio/cpal";
const CPAL_REV: &str = "55607e502dbfcf6f80aaef114836fb83b5850978";

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<Package>,
    workspace_members: HashSet<String>,
    resolve: Resolve,
}
#[derive(Deserialize)]
struct Resolve {
    nodes: Vec<Node>,
}
#[derive(Deserialize)]
struct Node {
    id: String,
    deps: Vec<Dependency>,
}
#[derive(Deserialize)]
struct Dependency {
    pkg: String,
    dep_kinds: Vec<Kind>,
}
#[derive(Deserialize)]
struct Kind {
    kind: Option<String>,
}

#[derive(Deserialize)]
struct Package {
    id: String,
    name: String,
    version: String,
    license: Option<String>,
    repository: Option<String>,
    source: Option<String>,
    manifest_path: PathBuf,
    license_file: Option<PathBuf>,
}

fn dependencies(graph: Metadata) -> Result<Vec<Package>> {
    let nodes: HashMap<_, _> = graph
        .resolve
        .nodes
        .iter()
        .map(|n| (&n.id, &n.deps))
        .collect();
    let mut pending: Vec<_> = graph
        .packages
        .iter()
        .filter(|p| p.name == "rigzen" && graph.workspace_members.contains(&p.id))
        .map(|p| p.id.clone())
        .collect();
    ensure!(pending.len() == 1, "expected one Rigzen package");
    let mut reached = HashSet::new();
    while let Some(id) = pending.pop() {
        if !reached.insert(id.clone()) {
            continue;
        }
        for dep in *nodes.get(&id).context("missing dependency node")? {
            if dep
                .dep_kinds
                .iter()
                .any(|k| k.kind.as_deref() != Some("dev"))
            {
                pending.push(dep.pkg.clone());
            }
        }
    }
    let mut packages: Vec<_> = graph
        .packages
        .into_iter()
        .filter(|p| reached.remove(&p.id) && !graph.workspace_members.contains(&p.id))
        .collect();
    ensure!(
        reached.is_empty() && !packages.is_empty(),
        "incomplete package metadata"
    );
    packages.sort_by(|a, b| (&a.name, &a.version).cmp(&(&b.name, &b.version)));
    Ok(packages)
}

type Texts = Vec<(String, String)>;

fn upstream(p: &Package, root: &Path) -> Result<Texts> {
    let info: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join(".cargo_vcs_info.json"))?)?;
    let rev = info["git"]["sha1"]
        .as_str()
        .context("missing source revision")?;
    let repo = p
        .repository
        .as_deref()
        .context("missing upstream repository")?;
    let url = format!("{repo}/blob/{rev}");
    if p.license.as_deref() == Some("MIT OR Apache-2.0")
        && matches!(
            (p.name.as_str(), repo, rev),
            (
                "dasp_frame",
                "https://github.com/rustaudio/dasp.git",
                "221b81038c528bf3fc364a8ab5cc4b2e52f7dbfc"
            ) | (
                "dasp_sample",
                "https://github.com/rustaudio/sample.git",
                "97c3bb9b2363c0b46ac1633858bf1054fd02a980"
            )
        )
    {
        return Ok(vec![(
            format!("https://github.com/RustAudio/dasp/blob/{rev}/LICENSE-MIT"),
            DASP.into(),
        )]);
    }
    ensure!(p.license.as_deref() == Some("MIT"), "missing license text");
    let notice = match (repo, rev) {
        ("https://github.com/icedland/iced", "cae65b1e90451f22c65f580d4acc752c8a486754")
            if p.name == "iced-x86" =>
        {
            return Ok(vec![(format!("{url}/LICENSE.txt"), ICED.into())]);
        }
        (
            "https://github.com/compio-rs/compio",
            "13d847631b7b43ad00ba9253e22acfc8d49f2664" | "1ff9aedeaf69939459fa45aef664d0a7eec856a0",
        ) => return Ok(vec![(format!("{url}/LICENSE"), COMPIO.into())]),
        (
            "https://github.com/madsmtm/objc2",
            "b4167b582b2f75f9a1be75495c41b765344fd03c"
            | "8d214f5477365ffcbcbb7de058c86ed9a518efb7"
            | "d7d2fa23ceaa5e6096c923b081040e5d81b3b9df",
        ) => (format!("{url}/LICENSE.md"), OBJC.into()),
        ("https://github.com/George-Miao/mod_use", "77024c956c8e4b4e90dad9aedc82c1eda0723d65")
        | ("https://github.com/compio-rs/synchrony", "3996816da25d4f4c68f4a54b5d71186fee9492d3") => {
            (format!("{url}/Cargo.toml"), "license = \"MIT\"".into())
        }
        _ => bail!("unreviewed missing license text"),
    };
    eprintln!(
        "Review: {} {} declares MIT without a separate copyright notice.",
        p.name, p.version
    );
    let grant = &COMPIO[COMPIO.find("Permission is hereby granted").unwrap()..];
    Ok(vec![
        notice,
        (
            "Standard MIT terms (no copyright notice supplied)".into(),
            grant.into(),
        ),
    ])
}

fn find_docs(dir: &Path, files: &mut BTreeSet<PathBuf>) -> Result<()> {
    static NOTICE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^(?:licen[cs]es?|copying|unlicense|notices?|copyright|patents)(?:[._-]|$)")
            .unwrap()
    });
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            find_docs(&entry.path(), files)?
        } else if kind.is_file() && NOTICE.is_match(&entry.file_name().to_string_lossy()) {
            files.insert(entry.path());
        }
    }
    Ok(())
}

fn documents(p: &Package, target: &str) -> Result<Texts> {
    let root = p
        .manifest_path
        .parent()
        .context("missing package root")?
        .canonicalize()?;
    let mut files = BTreeSet::new();
    find_docs(&root, &mut files)?;
    if let Some(file) = &p.license_file {
        files.insert(root.join(file).canonicalize()?);
    }
    let mut docs = Texts::new();
    if p.license_file.is_none()
        && !files.iter().any(|path| {
            let name = path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .to_ascii_lowercase();
            path.parent() == Some(&root)
                && ["licen", "copying", "unlicense"]
                    .iter()
                    .any(|s| name.starts_with(s))
        })
    {
        docs = upstream(p, &root)?;
    }
    let mut local = BTreeMap::new();
    for path in files {
        let relative = path
            .strip_prefix(&root)?
            .to_str()
            .context("invalid license path")?
            .replace('\\', "/");
        let text = fs::read_to_string(&path)?;
        local.insert(
            relative,
            text.trim_start_matches('\u{feff}')
                .replace("\r\n", "\n")
                .replace('\r', "\n"),
        );
    }
    docs.extend(local);
    if p.name == "hidapi" && target.ends_with("-apple-darwin") {
        for source in ["mac/hid.c", "mac/hidapi_darwin.h", "hidapi/hidapi.h"] {
            let path = format!("etc/hidapi/{source}");
            let text = fs::read_to_string(root.join(&path))?.replace("\r\n", "\n");
            let (header, _) = text.split_once("*/").context("missing HIDAPI header")?;
            ensure!(
                header.starts_with("/*") && header.contains("Copyright"),
                "review updated HIDAPI headers"
            );
            docs.push((format!("{path} (header)"), format!("{header}*/")));
        }
    }
    Ok(docs)
}

fn source_url(p: &Package) -> Result<String> {
    if p.source.as_deref() == Some(REGISTRY) {
        return Ok(format!("https://crates.io/crates/{}/{}", p.name, p.version));
    }
    let pin = format!("git+{CPAL}?rev={CPAL_REV}#{CPAL_REV}");
    ensure!(
        p.name == "cpal"
            && p.version == "0.19.0"
            && p.license.as_deref() == Some("Apache-2.0")
            && p.source.as_ref() == Some(&pin),
        "{}: review non-crates.io source",
        p.name
    );
    Ok(format!("{CPAL}/tree/{CPAL_REV}"))
}

fn render(target: &str, packages: &[Package]) -> Result<String> {
    let mut lines = vec![
        "Rigzen third-party notices".into(),
        format!("Target: {target}"),
        format!("Cargo packages: {}", packages.len()),
        String::new(),
        "This inventory includes transitive and build dependencies. Some components".into(),
        "and alternative licenses in these source packages may not apply to the binary.".into(),
        "Identical texts share a numbered entry below.".into(),
    ];
    let repo = Regex::new(r"^https://[A-Za-z0-9.-]+(?::[0-9]+)?(?:/[^?#\s]*)?$")?;
    let mut texts = HashMap::new();
    for p in packages {
        let name = &p.name;
        let version = &p.version;
        let license = p
            .license
            .as_ref()
            .filter(|v| !v.is_empty())
            .with_context(|| format!("{name}: missing SPDX expression"))?;
        lines.extend([
            String::new(),
            format!("{name} {version}"),
            format!("SPDX: {}", license.replace('/', " OR ")),
            format!("Source: {}", source_url(p)?),
        ]);
        if let Some(url) = &p.repository {
            ensure!(repo.is_match(url), "{name}: review repository URL");
            lines.push(format!("Repository: {url}"));
        }
        for (file, body) in documents(p, target).with_context(|| format!("{name} {version}"))? {
            let body = body.trim_matches('\n');
            ensure!(
                !body.trim().is_empty() && !body.contains('\0'),
                "{name}: invalid notice"
            );
            let next = texts.len() + 1;
            let id = texts.entry(body.to_owned()).or_insert(next);
            lines.push(format!("  [{id}] {file}"));
        }
    }
    lines.extend([String::new(), "License and notice texts".into()]);
    let mut numbered: Vec<_> = texts.into_iter().collect();
    numbered.sort_by_key(|(_, n)| *n);
    for (text, n) in numbered {
        lines.extend([
            String::new(),
            format!("==================== [{n}] ===================="),
            text,
        ]);
    }
    Ok(lines.join("\n") + "\n")
}

pub fn write(root: &Path, target: &str, output: &Path) -> Result<()> {
    ensure!(
        Regex::new(r"^[A-Za-z0-9_]+(?:-[A-Za-z0-9_]+){2,}$")?.is_match(target),
        "expected a target triple"
    );
    let result = Command::new(env!("CARGO"))
        .current_dir(root)
        .args([
            "metadata",
            "--locked",
            "--format-version",
            "1",
            "--filter-platform",
            target,
        ])
        .output()?;
    ensure!(
        result.status.success(),
        "Cargo metadata failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    let packages = dependencies(serde_json::from_slice(&result.stdout)?)?;
    fs::write(output, render(target, &packages)?)?;
    println!("{target}: {} packages", packages.len());
    Ok(())
}
