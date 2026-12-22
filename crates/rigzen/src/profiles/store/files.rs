//! A permanent, OS-locked file serializes updates across processes. Immutable
//! objects are published before the one atomic selection change. An interrupted
//! writer leaves either the old selection or the complete new one.
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::{Component, Path, PathBuf},
};

const LOCK: &str = "store.lock";
const STATE: &str = "selection.json";

fn plain(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Reject junctions and other reparse points as well as symlinks.
        meta.file_attributes() & 0x400 == 0
    }
    #[cfg(not(windows))]
    {
        !meta.is_symlink()
    }
}

fn directory(root: &Path, create: bool) -> Result<PathBuf> {
    ensure!(
        root.file_name().is_some(),
        "choose a dedicated profile directory"
    );
    for component in root.components() {
        match component {
            Component::ParentDir => anyhow::bail!("parent traversal in profile directory"),
            #[cfg(windows)]
            Component::Prefix(prefix) => {
                use std::path::Prefix;
                ensure!(
                    root.is_absolute()
                        && matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)),
                    "use a local profile directory"
                );
            }
            #[cfg(windows)]
            Component::Normal(part) => {
                let part = part.to_string_lossy();
                ensure!(
                    !part.contains([':', '/']) && !part.ends_with([' ', '.']),
                    "invalid profile directory name"
                );
            }
            _ => {}
        }
    }
    let root = std::env::current_dir()?.join(root);
    let mut path = PathBuf::new();
    for component in root.components() {
        path.push(component);
        if !matches!(component, Component::Normal(_)) {
            continue;
        }
        let metadata = match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == ErrorKind::NotFound && create => {
                let builder = &mut fs::DirBuilder::new();
                #[cfg(unix)]
                std::os::unix::fs::DirBuilderExt::mode(builder, 0o700);
                builder.create(&path)?;
                fs::symlink_metadata(&path)?
            }
            other => other.context("missing profile directory")?,
        };
        ensure!(
            metadata.is_dir() && plain(&metadata),
            "expected a profile directory without links"
        );
    }
    Ok(root)
}

fn regular(path: &Path) -> Result<File> {
    let meta = fs::symlink_metadata(path)?;
    ensure!(
        meta.is_file() && plain(&meta),
        "expected a regular profile store file"
    );
    let file = File::open(path)?;
    let meta = file.metadata()?;
    ensure!(meta.is_file() && plain(&meta), "profile store file changed");
    Ok(file)
}

fn read(path: &Path) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    let limit = rigzen_core::MAX_INPUT_BYTES;
    regular(path)?
        .take((limit + 1) as u64)
        .read_to_end(&mut data)?;
    ensure!(
        !data.is_empty() && data.len() <= limit,
        "empty or oversized profile store file"
    );
    Ok(data)
}

fn create_new(path: &Path) -> Result<File> {
    let mut opts = OpenOptions::new();
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    Ok(opts.read(true).write(true).create_new(true).open(path)?)
}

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
        let mut file = create_new(&temp)?;
        let result = (|| -> Result<()> {
            file.write_all(bytes)?;
            file.sync_all()?;
            drop(file);
            if replace {
                ensure!(
                    self.prior.as_deref() == Some(read(target)?.as_slice()),
                    "profile selection changed during update"
                );
                fs::rename(&temp, target)?;
            } else {
                // Same-directory hard linking publishes a complete file and
                // fails if any other file already owns the destination.
                fs::hard_link(&temp, target)?;
            }
            Ok(())
        })();
        if !replace || result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result?;
        #[cfg(unix)]
        File::open(&self.root)?.sync_all()?;
        Ok(())
    }
}
