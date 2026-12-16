//! Source builds consume one definition. No filenames from the document
//! influence where a candidate is read from or written.
use super::{ConfigFormat, read, write_new};
use anyhow::{Context, Result, ensure};
use clap::Subcommand;
use rigzen_core::{
    recipe::Recipe,
    source::{Load, Manual, Session, Source},
};
use std::{fs, path::PathBuf};

#[derive(Subcommand)]
pub enum Action {
    /// Convert an offline native export to a private, standalone JSON source.
    Draft {
        #[arg(long)]
        qc: Option<PathBuf>,
        /// Primary saved program. May also be used without a QC preset.
        #[arg(long)]
        h90: Option<PathBuf>,
        /// Intended primary program slot. Must agree with the QC on-load PC.
        #[arg(long,requires_all=["qc","h90","channel","first_pc"])]
        on_load_slot: Option<u8>,
        #[arg(long, requires = "on_load_slot")]
        channel: Option<u8>,
        #[arg(long, requires = "on_load_slot")]
        first_pc: Option<u8>,
        /// Second saved program, explicitly selected by hand.
        #[arg(long,requires_all=["on_load_slot","manual_slot","manual_scene"])]
        manual_h90: Option<PathBuf>,
        #[arg(long, requires = "manual_h90")]
        manual_scene: Option<char>,
        #[arg(long, requires = "manual_h90")]
        manual_slot: Option<u8>,
        /// Create this file exclusively, or print the definition to stdout.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Draft schema 1 YAML for a source. Use A or B to select an H90 side.
    Recipe {
        #[command(flatten)]
        selection: Selection,
        #[arg(long)]
        block: Option<String>,
        #[arg(long)]
        scene: Option<char>,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Review schema 1 values against this definition and program selection.
    Plan {
        #[command(flatten)]
        selection: Selection,
        recipe: PathBuf,
    },
    /// Write a new definition after reviewing an exact source plan.
    Apply {
        #[command(flatten)]
        selection: Selection,
        recipe: PathBuf,
        #[arg(long)]
        plan_id: String,
        #[arg(long)]
        out: PathBuf,
    },
    /// Serve an immutable source view over local MCP stdio.
    Mcp(Selection),
    /// Print client configuration after validating the chosen source.
    McpConfig {
        #[command(flatten)]
        selection: Selection,
        #[arg(long,value_enum,default_value_t=ConfigFormat::Json)]
        format: ConfigFormat,
    },
    /// Validate dependencies, rebuild in memory and show explicit blockers.
    Check { source: PathBuf },
    /// Reconstruct local candidates and read them back. Does not contact devices.
    Build {
        source: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Rebuild in memory and verify the files in an existing candidate directory.
    Verify {
        source: PathBuf,
        #[arg(long)]
        built: PathBuf,
    },
}

#[derive(clap::Args)]
pub struct Selection {
    source: PathBuf,
    /// Use the manually selected H90 program. QC controls are unchanged.
    #[arg(long)]
    manual: bool,
}

impl Selection {
    fn open(&self) -> Result<Session> {
        Source::parse(&read(&self.source)?)?.session(self.manual)
    }

    fn config(&self, format: ConfigFormat) -> Result<String> {
        self.open()?;
        let path = std::path::absolute(&self.source)?;
        let mut args = vec![
            "source".into(),
            "mcp".into(),
            path.to_str().context("MCP paths must be UTF-8")?.to_owned(),
        ];
        if self.manual {
            args.push("--manual".into());
        }
        super::Inputs::render_config(args, format)
    }
}

#[tokio::main(flavor = "current_thread")]
async fn serve(selection: Selection) -> Result<()> {
    super::mcp::serve_source(selection.open()?).await
}

fn save(path: &std::path::Path, bytes: &[u8]) -> Result<()> {
    write_new(path, bytes)?;
    ensure!(read(path)? == bytes, "new file readback failed");
    Ok(())
}

impl Action {
    pub fn run(self) -> Result<()> {
        let (source, dir, create) = match self {
            Self::Draft {
                qc,
                h90,
                manual_h90,
                on_load_slot,
                channel,
                first_pc,
                manual_scene,
                manual_slot,
                out,
            } => {
                let load =
                    on_load_slot
                        .zip(channel.zip(first_pc))
                        .map(|(slot, (channel, first_pc))| Load {
                            slot,
                            channel,
                            first_pc,
                        });
                let manual = manual_scene.zip(manual_slot).map(|(scene, slot)| Manual {
                    scene: scene.to_ascii_uppercase(),
                    slot,
                });
                let bytes = Source::draft(
                    qc.as_deref().map(read).transpose()?.as_deref(),
                    h90.as_deref().map(read).transpose()?.as_deref(),
                    manual_h90.as_deref().map(read).transpose()?.as_deref(),
                    load,
                    manual,
                )?
                .json()?;
                if let Some(path) = out {
                    save(&path, &bytes)?;
                } else {
                    println!("{}", std::str::from_utf8(&bytes)?);
                }
                return Ok(());
            }
            Self::Recipe {
                selection,
                block,
                scene,
                out,
            } => {
                let session = selection.open()?;
                let yaml = Recipe::focused(session.rig(), block.as_deref(), scene)?.yaml()?;
                if let Some(path) = out {
                    save(&path, yaml.as_bytes())?;
                } else {
                    print!("{yaml}");
                }
                return Ok(());
            }
            Self::Plan { selection, recipe } => {
                let plan = selection.open()?.plan(&Recipe::parse(&read(&recipe)?)?)?;
                println!("{}", serde_json::to_string_pretty(&plan)?);
                return Ok(());
            }
            Self::Apply {
                selection,
                recipe,
                plan_id,
                out,
            } => {
                let session = selection.open()?;
                let next = session.apply(&Recipe::parse(&read(&recipe)?)?, &plan_id)?;
                save(&out, &next)?;
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "plan_id":plan_id,"offline_only":true,"hardware_ready":false,
                        "file_readback_verified":true,"file_sha256":rigzen_core::digest(&next)
                    }))?
                );
                return Ok(());
            }
            Self::Mcp(selection) => return serve(selection),
            Self::McpConfig { selection, format } => {
                println!("{}", selection.config(format)?);
                return Ok(());
            }
            Self::Check { source } => (source, None, false),
            Self::Build { source, out } => (source, Some(out), true),
            Self::Verify { source, built } => (source, Some(built), false),
        };
        let input = read(&source)?;
        let product = Source::parse(&input)?.build()?;
        let mut report = product.report;
        if let Some(folder) = dir {
            if create {
                fs::create_dir(&folder).context("expected a new candidate directory")?;
            }
            ensure!(
                fs::symlink_metadata(&folder)?.file_type().is_dir(),
                "expected a candidate directory"
            );
            let expected = product.files.len() + 1;
            for (name, data) in product.files {
                let path = folder.join(name);
                if create {
                    write_new(&path, &data)?;
                }
                ensure!(
                    fs::symlink_metadata(&path)?.file_type().is_file() && read(&path)? == data,
                    "{name} differs from reconstruction"
                );
            }
            report["file_readback_verified"] = true.into();
            let path = folder.join("report.json");
            let bytes = serde_json::to_vec_pretty(&report)?;
            if create {
                write_new(&path, &bytes)?;
            }
            ensure!(
                fs::symlink_metadata(&path)?.file_type().is_file() && read(&path)? == bytes,
                "report.json differs from reconstruction"
            );
            ensure!(
                fs::read_dir(&folder)?
                    .collect::<std::io::Result<Vec<_>>>()?
                    .len()
                    == expected,
                "unexpected files in candidate directory"
            );
        }
        println!("{}", serde_json::to_string_pretty(&report)?);
        Ok(())
    }
}
