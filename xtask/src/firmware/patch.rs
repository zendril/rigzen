//! Validate proposals in a private Git index. The writer never checks out generated code.
use super::{CATALOG, Task, catalog};
use anyhow::{Context, Result, ensure};
use regex::Regex;
use std::{fs, path::Path, process::Command};

fn git(root: &Path, index: Option<&Path>, args: &[&str]) -> Result<String> {
    let mut command = Command::new("git");
    command.current_dir(root).args(args);
    // Do not inherit a caller's repository/index when checking a disposable checkout.
    for key in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        command.env_remove(key);
    }
    if let Some(path) = index {
        command.env("GIT_INDEX_FILE", path);
    }
    let output = command.output()?;
    ensure!(
        output.status.success(),
        "Firmware proposal failed git {}",
        args[0]
    );
    Ok(String::from_utf8(output.stdout)?)
}

fn check_files(diff: &str) -> Result<()> {
    let allowed = Regex::new(concat!(
        r"^(?:docs/(?:firmware\.toml|[a-z0-9_-]+\.md)|",
        r"crates/rigzen(?:-core)?/(?:src|tests)/(?:[a-z0-9_]+/)*[a-z0-9_]+\.rs)$"
    ))?;
    let mut entries = diff.split_terminator('\0');
    let mut reviewed = false;
    while let Some(meta) = entries.next() {
        let name = entries.next().context("Missing Git path")?;
        ensure!(
            meta.split_ascii_whitespace().nth(1) == Some("100644") && allowed.is_match(name),
            "Unexpected path or file mode in firmware proposal"
        );
        reviewed |= name == CATALOG;
    }
    ensure!(reviewed, "Missing firmware review");
    Ok(())
}

pub(super) fn stage(root: &Path, path: &Path, tasks: &[Task]) -> Result<()> {
    let info = fs::symlink_metadata(path)?;
    ensure!(
        info.is_file() && (1..=1_048_576).contains(&info.len()),
        "Invalid proposal file or size"
    );
    let patch = std::path::absolute(path)?;
    let patch = patch.to_str().context("Invalid patch filename")?;
    let temp = tempfile::tempdir()?;
    let index = temp.path().join("index");
    let candidate = |args: &[&str]| git(root, Some(&index), args);

    git(root, None, &["diff", "--cached", "--quiet"])?;
    let base = git(root, None, &["write-tree"])?;
    candidate(&["read-tree", base.trim()])?;
    candidate(&["apply", "--cached", "--whitespace=error", "--", patch])?;
    check_files(&candidate(&[
        "diff",
        "--cached",
        "--raw",
        "--no-renames",
        "-z",
        base.trim(),
    ])?)?;
    let proposed = catalog(&candidate(&["show", &format!(":{CATALOG}")])?)?;
    for task in tasks {
        let change = &task.change;
        ensure!(
            proposed
                .get(&change.key)
                .is_some_and(|entry| entry.url == change.url && entry.sha256 == change.sha256),
            "Catalog does not match selected release notes"
        );
    }
    let tree = candidate(&["write-tree"])?;
    ensure!(
        git(root, None, &["write-tree"])? == base,
        "Index changed during review"
    );
    git(root, None, &["read-tree", tree.trim()])?;
    Ok(())
}
