//! A permanent, OS-locked file serializes updates across processes. Immutable
//! objects are published before the one atomic selection change. An interrupted
//! writer leaves either the old selection or the complete new one.
use crate::private_files::{create_new, directory, publish, read, regular};
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File},
    io::ErrorKind,
    path::{Path, PathBuf},
};

const LOCK: &str = "store.lock";
const STATE: &str = "selection.json";

pub(super) struct Access {
    root: PathBuf,
    _lock: File,
    pub(super) prior: Option<Vec<u8>>,
}

impl Access {
    pub(super) fn open(root: &Path, create: bool, write: bool) -> Result<Self> {
        let root = directory(root, create)?;
        let fresh = create && fs::read_dir(&root)?.next().is_none();
        let marker = root.join(LOCK);
        let lock = if fresh {
            create_new(&marker)?
        } else {
            regular(&marker).context("expected an initialized Rigzen profile store")?
        };
        ensure!(lock.metadata()?.len() == 0, "invalid profile store lock");
        if write {
            lock.try_lock()
        } else {
            lock.try_lock_shared()
        }
        .context("profile store busy")?;
        let prior = if fresh {
            None
        } else {
            Some(read(&root.join(STATE)).context("missing or invalid profile selection")?)
        };
        Ok(Self {
            root,
            _lock: lock,
            prior,
        })
    }

    fn object(&self, sha: &str) -> Result<PathBuf> {
        ensure!(
            sha.len() == 64
                && sha
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            "invalid profile digest"
        );
        Ok(self.root.join(format!("{sha}.json")))
    }

    pub(super) fn read_object(&self, sha: &str) -> Result<Vec<u8>> {
        let bytes = read(&self.object(sha)?).context("missing or invalid stored profile")?;
        ensure!(
            rigzen_core::digest(&bytes) == sha,
            "stored profile checksum mismatch"
        );
        Ok(bytes)
    }

    pub(super) fn add_object(&self, sha: &str, bytes: &[u8]) -> Result<()> {
        let path = self.object(sha)?;
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == ErrorKind::NotFound => self.publish(&path, bytes, false),
            other => {
                other?;
                ensure!(
                    self.read_object(sha)? == bytes,
                    "different file at profile destination"
                );
                Ok(())
            }
        }
    }

    pub(super) fn commit(&self, bytes: &[u8]) -> Result<()> {
        ensure!(
            bytes.len() <= rigzen_core::MAX_INPUT_BYTES,
            "profile history too large"
        );
        self.publish(&self.root.join(STATE), bytes, self.prior.is_some())
    }

    fn publish(&self, target: &Path, bytes: &[u8], replace: bool) -> Result<()> {
        let temp = self.root.join(format!(
            ".pending-{}-{}",
            std::process::id(),
            rigzen_core::digest(bytes)
        ));
        publish(&temp, target, bytes, replace, || {
            if replace {
                ensure!(
                    self.prior.as_deref() == Some(read(target)?.as_slice()),
                    "profile selection changed during update"
                );
            }
            Ok(())
        })
    }
}
