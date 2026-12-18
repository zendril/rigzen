//! Public release notes are prompts for review, never device compatibility evidence.
use anyhow::{Context, Result, bail, ensure};
use rigzen_core::digest;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fmt, fs,
    num::NonZeroU64,
    path::{Path, PathBuf},
};

mod github;
mod patch;
#[cfg(test)]
mod tests;
mod vendors;

const CATALOG: &str = "docs/firmware.toml";

#[derive(clap::Args)]
pub struct Options {
    /// Select one indexed release, even if already known (e.g. qc/4.2.0).
    #[arg(long, default_value = "")]
    review: String,
    /// File issues from the main workflow. The default is a preview.
    #[arg(long, conflicts_with = "prepare")]
    publish: bool,
    /// Recheck the workflow findings and write the public notes for Codex.
    #[arg(long, conflicts_with = "review")]
    prepare: Option<PathBuf>,
}

#[derive(Deserialize)]
struct Entry {
    url: String,
    sha256: String,
    review: String,
}

type Catalog = BTreeMap<String, Entry>;

fn catalog(text: &str) -> Result<Catalog> {
    let devices: BTreeMap<String, BTreeMap<String, Entry>> =
        toml::from_str(text).map_err(|_| anyhow::anyhow!("Invalid firmware catalog"))?;
    for name in ["qc", "h90"] {
        ensure!(
            devices.get(name).is_some_and(|v| !v.is_empty()),
            "Missing {name} baseline"
        );
    }
    let mut entries = Catalog::new();
    for (device, versions) in devices {
        for (version, entry) in versions {
            let key = format!("{device}/{version}");
            vendors::validate(&key, &entry.url)?;
            ensure!(
                fingerprint(&entry.sha256) && !entry.review.trim().is_empty(),
                "Invalid fingerprint or review for {key}"
            );
            entries.insert(key, entry);
        }
    }
    Ok(entries)
}

fn fingerprint(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum State {
    New,
    Revised,
    Known,
}

impl fmt::Display for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::New => "new",
            Self::Revised => "revised",
            Self::Known => "known",
        })
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
struct Change {
    key: String,
    url: String,
    sha256: String,
    state: State,
}

#[derive(Debug, Deserialize, Serialize, PartialEq)]
struct Task {
    #[serde(flatten)]
    change: Change,
    issue: NonZeroU64,
}

fn tasks(json: &str) -> Result<Vec<Task>> {
    let tasks: Vec<Task> =
        serde_json::from_str(json).map_err(|_| anyhow::anyhow!("Invalid FIRMWARE_TASKS"))?;
    ensure!(!tasks.is_empty(), "Missing firmware tasks");
    for task in &tasks {
        let change = &task.change;
        vendors::validate(&change.key, &change.url)?;
        ensure!(fingerprint(&change.sha256), "Invalid release fingerprint");
    }
    Ok(tasks)
}

fn notes(key: &str, url: &str, get: &mut impl FnMut(&str) -> Result<String>) -> Result<String> {
    vendors::validate(key, url)?;
    let html = get(url)?;
    let body = if key.starts_with("qc/") {
        vendors::qc_notes(&html, url)?
    } else {
        vendors::h90_notes(&html)?
    };
    let normalized = body.split_whitespace().collect::<Vec<_>>().join(" ");
    ensure!(!normalized.is_empty(), "Empty firmware notes");
    Ok(normalized)
}

fn scan(
    known: &Catalog,
    review: &str,
    mut get: impl FnMut(&str) -> Result<String>,
) -> (Vec<Change>, Vec<String>) {
    let mut changes = Vec::new();
    let mut errors = Vec::new();
    for index in [vendors::QC, vendors::H90] {
        let mut check = || -> Result<()> {
            let page = get(index)?;
            let links = if index == vendors::QC {
                vendors::qc_links(&page)?
            } else {
                vendors::h90_links(&page)?
            };
            let mut keys = BTreeSet::new();
            ensure!(
                !links.is_empty() && links.iter().all(|(k, _)| keys.insert(k)),
                "Empty or ambiguous index"
            );
            for (key, url) in links {
                let sha256 = digest(notes(&key, &url, &mut get)?.as_bytes());
                let state = match known.get(&key) {
                    None => State::New,
                    Some(entry) if entry.sha256 != sha256 => State::Revised,
                    Some(_) => State::Known,
                };
                println!("{key} {state} {sha256} {url}");
                if key == review || (review.is_empty() && state != State::Known) {
                    changes.push(Change {
                        key,
                        url,
                        sha256,
                        state,
                    });
                }
            }
            Ok(())
        };
        // Do not echo text, URLs or diagnostics from untrusted pages into Actions.
        if check().is_err() {
            errors.push(format!("Check firmware source or parser for {index}"));
        }
    }
    if !review.is_empty() && changes.is_empty() {
        errors.push("The requested release is not on the current indexes.".to_owned());
    }
    (changes, errors)
}

fn prepare(path: &Path, tasks: &[Task], mut get: impl FnMut(&str) -> Result<String>) -> Result<()> {
    let mut records = Vec::new();
    for task in tasks {
        let change = &task.change;
        let body = notes(&change.key, &change.url, &mut get)?;
        ensure!(
            digest(body.as_bytes()) == change.sha256,
            "Release notes changed after issue creation"
        );
        let mut record = serde_json::to_value(task)?;
        record["vendor_text"] = body.into();
        records.push(record);
    }
    serde_json::to_writer_pretty(fs::File::create_new(path)?, &records)?;
    Ok(())
}

pub fn run(root: &Path, options: Options) -> Result<()> {
    if let Some(path) = &options.prepare {
        return prepare(path, &tasks(&env::var("FIRMWARE_TASKS")?)?, vendors::fetch);
    }
    let known = catalog(&fs::read_to_string(root.join(CATALOG))?)?;
    monitor(&known, options, vendors::fetch, github::publish)
}

fn monitor(
    known: &Catalog,
    options: Options,
    get: impl FnMut(&str) -> Result<String>,
    publish: impl FnOnce(Vec<Change>, bool) -> Result<()>,
) -> Result<()> {
    let (changes, errors) = scan(known, &options.review, get);
    println!("{} selected for review", changes.len());
    if options.publish {
        publish(changes, !options.review.is_empty())?;
    }
    if !errors.is_empty() {
        bail!("{}", errors.join("\n"));
    }
    Ok(())
}

pub fn stage(root: &Path, path: &Path) -> Result<()> {
    let json = env::var("FIRMWARE_TASKS").context("Firmware proposals require FIRMWARE_TASKS")?;
    patch::stage(root, path, &tasks(&json)?)
}
