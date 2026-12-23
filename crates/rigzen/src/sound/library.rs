//! Only an operator may select the root. Sound keys cannot select
//! subdirectories, choose an extension, or name a staging file.
use crate::private_files::{directory, publish, read};
use anyhow::{Result, ensure};
use rigzen_core::sound::session::{Format, Key, Library, Stored};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(super) struct Directory(PathBuf);

impl Directory {
    pub(super) fn open(root: &Path) -> Result<Self> {
        Ok(Self(directory(root, false)?))
    }
}

impl Library for Directory {
    fn read(&self, key: &Key) -> Result<Option<Stored>> {
        let root = directory(&self.0, false)?;
        let mut found = None;
        for entry in fs::read_dir(&root)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some((stem, ext)) = name.to_str().and_then(|s| s.rsplit_once('.')) else {
                continue;
            };
            if !stem.eq_ignore_ascii_case(key.as_str())
                || !matches!(ext.to_ascii_lowercase().as_str(), "yaml" | "yml" | "json")
            {
                continue;
            }
            ensure!(
                found.is_none() && stem == key.as_str() && matches!(ext, "yaml" | "json"),
                "expected one lowercase .yaml or .json file for this key"
            );
            let bytes = read(&entry.path())?;
            let format = if ext == "json" {
                rigzen_core::device_profile::strict_json(&bytes)?;
                Format::Json
            } else {
                Format::Yaml
            };
            found = Some(Stored { format, bytes });
        }
        Ok(found)
    }

    fn publish(&self, key: &Key, expected: Option<&Stored>, next: &Stored) -> Result<()> {
        let root = directory(&self.0, false)?;
        let ext = match next.format {
            Format::Json => "json",
            Format::Yaml => "yaml",
        };
        let target = root.join(format!("{}.{ext}", key.as_str()));
        let temp = root.join(format!(".rigzen-{}.pending", key.as_str()));
        publish(&temp, &target, &next.bytes, expected.is_some(), || {
            ensure!(
                self.read(key)?.as_ref() == expected,
                "sound changed while saving"
            );
            Ok(())
        })
    }
}
