//! Development and release commands for the Rigzen workspace.
use anyhow::{Context, Result};
use clap::Parser;
use std::{env, path::PathBuf};

mod archive;
mod editor;
mod notices;
mod release;
mod smoke;

#[derive(Parser)]
#[command(name = "cargo xtask")]
enum Task {
    /// Check the workspace tag and print the build matrix for Actions.
    Plan,
    /// Configure source path remapping for subsequent Actions steps.
    Remap,
    /// Exercise the local standalone CLI and read-only MCP server on synthetic data.
    Smoke,
    /// Write notices for the dependencies of the selected Rigzen target.
    Notices {
        #[arg(long)]
        target: String,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Test and stage one archive from this job's local release build.
    Pack { platform: String },
    /// Check the complete artifact set without starting any downloaded executable.
    Collect,
    /// Compare embedded editor mappings to a private, checked QC catalog.
    EditorMapping {
        #[arg(long)]
        editor: PathBuf,
        #[arg(long)]
        version: String,
        #[arg(long)]
        catalog: PathBuf,
    },
}

fn main() -> Result<()> {
    let task = Task::parse();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_owned();
    let target_dir = env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target"));
    match task {
        Task::Plan => println!(
            "{}",
            release::plan(&env::var("GITHUB_REF").unwrap_or_default())?
        ),
        Task::Remap => release::remap(&root)?,
        Task::Smoke => smoke::check(
            &target_dir
                .join("debug")
                .join(format!("rigzen{}", env::consts::EXE_SUFFIX)),
        )?,
        Task::Notices { target, output } => {
            let file = output.unwrap_or_else(|| target_dir.join(release::NOTICES));
            notices::write(&root, &target, &file)?;
        }
        Task::Pack { platform } => {
            let platform = release::platform(&platform).context("unknown release platform")?;
            release::pack(&root, &target_dir, platform, smoke::check)?;
        }
        Task::Collect => release::collect(&root, &root.join("artifacts"), &root.join("release"))?,
        Task::EditorMapping {
            editor,
            version,
            catalog,
        } => {
            let report = editor::inspect(&editor, &version, &catalog)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
    }
    Ok(())
}
