//! Local filesystem boundary for reviewed edits. The record is written last.
//! A failure can leave an incomplete folder. Never merge into it on retry.
use crate::{archive::member, write_new};
use anyhow::{Context, Result, ensure};
use rigzen_core::{
    digest,
    stage::{Bundle, Preview},
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path};

const REVIEW: &str = "review.json";
const RECOVERY: &str = "recovery.json";

pub(crate) fn create(folder: &Path) -> Result<()> {
    let parent = folder.parent().context("expected a new output folder")?;
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    for ancestor in parent.canonicalize()?.ancestors() {
        for marker in ["manifest.json", REVIEW, RECOVERY, "copy.json", "edit.json"] {
            ensure!(
                !ancestor.join(marker).try_exists()?,
                "choose an output folder outside captures, stages and recoveries, and outside QC run folders"
            );
        }
    }
    fs::create_dir(folder).with_context(|| {
        format!(
            "creating new folder {} without overwriting",
            folder.display()
        )
    })
}

fn copy_checked(folder: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    write_new(&folder.join(name), bytes)?;
    ensure!(
        member(folder, name)? == bytes,
        "readback mismatch for {name}"
    );
    Ok(())
}

fn load(folder: &Path, id: &str) -> Result<Preview> {
    Preview::verified(&member(folder, REVIEW)?, id)
}

fn checked(folder: &Path, name: &str, hash: &str) -> Result<Vec<u8>> {
    let bytes = member(folder, name)?;
    ensure!(digest(&bytes) == hash, "checksum mismatch for {name}");
    Ok(bytes)
}

pub fn save(bundle: Bundle, id: &str, out: &Path) -> Result<Value> {
    create(out)?;
    // Finish every backup and read it back before writing any derivative.
    for (device, pair) in &bundle.files {
        copy_checked(out, device.original(), &pair.original)?;
    }
    for (device, pair) in &bundle.files {
        copy_checked(out, device.candidate(), &pair.candidate)?;
    }
    copy_checked(out, REVIEW, &bundle.review)?;
    verify(out, id)
}

pub fn verify(folder: &Path, id: &str) -> Result<Value> {
    let preview = load(folder, id)?;
    for (device, file) in &preview.files {
        checked(folder, device.original(), &file.original_sha256)?;
        checked(folder, device.candidate(), &file.candidate_sha256)?;
    }
    Ok(json!({"offline_only":true,"status":"verified","plan_id":id,"files":preview.files}))
}

pub fn recover(folder: &Path, id: &str, out: &Path) -> Result<Value> {
    let preview = load(folder, id)?;
    let mut originals = BTreeMap::new();
    let mut hashes = BTreeMap::new();
    // Validate every backup before creating anything. Damaged or absent
    // candidates do not prevent recovery of intact originals.
    for (device, file) in preview.files {
        let name = device.original();
        originals.insert(name, checked(folder, name, &file.original_sha256)?);
        hashes.insert(name, file.original_sha256);
    }
    create(out)?;
    for (name, bytes) in originals {
        copy_checked(out, name, &bytes)?;
    }
    let receipt =
        json!({"schema":1,"offline_only":true,"status":"recovered","plan_id":id,"sha256":hashes});
    copy_checked(out, RECOVERY, &serde_json::to_vec_pretty(&receipt)?)?;
    Ok(receipt)
}
