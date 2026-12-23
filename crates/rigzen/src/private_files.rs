//! Bounded private files under operator-selected local directories.
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::{Component, Path, PathBuf},
};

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

pub(crate) fn directory(root: &Path, create: bool) -> Result<PathBuf> {
    ensure!(
        root.file_name().is_some(),
        "choose a dedicated private directory"
    );
    for component in root.components() {
        match component {
            Component::ParentDir => anyhow::bail!("parent traversal in private directory"),
            #[cfg(windows)]
            Component::Prefix(prefix) => {
                use std::path::Prefix;
                ensure!(
                    root.is_absolute()
                        && matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)),
                    "use a local private directory"
                );
            }
            #[cfg(windows)]
            Component::Normal(part) => {
                let part = part.to_string_lossy();
                ensure!(
                    !part.contains([':', '/']) && !part.ends_with([' ', '.']),
                    "invalid private directory name"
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
            other => other.context("missing private directory")?,
        };
        ensure!(
            metadata.is_dir() && plain(&metadata),
            "expected a private directory without links"
        );
    }
    Ok(root)
}

pub(crate) fn regular(path: &Path) -> Result<File> {
    let meta = fs::symlink_metadata(path)?;
    ensure!(
        meta.is_file() && plain(&meta),
        "expected a regular private file"
    );
    let file = File::open(path)?;
    let meta = file.metadata()?;
    ensure!(meta.is_file() && plain(&meta), "private file changed");
    Ok(file)
}

pub(crate) fn read(path: &Path) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    let limit = rigzen_core::MAX_INPUT_BYTES;
    regular(path)?
        .take((limit + 1) as u64)
        .read_to_end(&mut data)?;
    ensure!(
        !data.is_empty() && data.len() <= limit,
        "empty or oversized private file"
    );
    Ok(data)
}

pub(crate) fn create_new(path: &Path) -> Result<File> {
    let mut opts = OpenOptions::new();
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    Ok(opts.read(true).write(true).create_new(true).open(path)?)
}

/// The caller owns the staging name. Reserving it with create_new serializes
/// cooperating writers using that name until the final link or rename.
pub(crate) fn publish(
    temp: &Path,
    target: &Path,
    bytes: &[u8],
    replace: bool,
    recheck: impl FnOnce() -> Result<()>,
) -> Result<()> {
    ensure!(
        !bytes.is_empty() && bytes.len() <= rigzen_core::MAX_INPUT_BYTES,
        "empty or oversized private file"
    );
    let mut file = create_new(temp)
        .context("cannot reserve staging file. Check for a concurrent or interrupted writer")?;
    let result = (|| -> Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        recheck()?;
        if replace {
            fs::rename(temp, target)?;
        } else {
            // Exclusive creation, even with a racing external creator.
            fs::hard_link(temp, target)?;
        }
        Ok(())
    })();
    if result.is_err() || !replace {
        let cleanup = fs::remove_file(temp);
        result?;
        cleanup?;
    }
    #[cfg(unix)]
    File::open(target.parent().context("missing destination directory")?)?.sync_all()?;
    Ok(())
}
