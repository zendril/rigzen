//! Local simulation only. Directories are selected by the operator. A
//! report over MCP cannot advance a restore or access a different path.
use super::*;
use crate::private_files::{create_new, directory, publish, read, regular};
use rigzen_core::sound::deployment::restore::{self, Area, Boundary, Job, Mode, Stop, Storage};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::ErrorKind,
};

#[derive(Args)]
#[command(group(clap::ArgGroup::new("operation").args(["start","resume","audit"])))]
pub(super) struct Inputs {
    /// Versioned rigzen.deployment YAML or JSON.
    layout: PathBuf,
    #[command(flatten)]
    sources: deployment::Sources,
    /// Dedicated private restore journal. With no operation flag, inspect only.
    #[arg(long)]
    journal: PathBuf,
    /// Private directory representing one simulated QC.
    #[arg(long)]
    qc_sim: Option<PathBuf>,
    /// Private directory representing one simulated H90.
    #[arg(long)]
    h90_sim: Option<PathBuf>,
    /// Begin a new simulation. Empty receiver directories are new units.
    #[arg(long, conflicts_with = "mcp")]
    start: bool,
    /// Reopen the original simulation and perform only safe remaining work.
    #[arg(long, conflicts_with = "mcp")]
    resume: bool,
    /// Replay every journal event and compare fresh simulated observations.
    #[arg(long)]
    audit: bool,
    /// For interruption testing, name the sound whose save should stop.
    #[arg(long, requires = "stop_after")]
    at: Option<String>,
    /// Simulated interruption boundary for --at.
    #[arg(long,requires="at",value_parser=["preflight","intent","after-save","delivery","readback","persistence","complete"])]
    stop_after: Option<String>,
}

impl Inputs {
    pub(super) fn run(self) -> Result<Value> {
        let mode = if self.start {
            Mode::Start
        } else if self.resume {
            Mode::Resume
        } else if self.audit {
            Mode::Audit
        } else {
            Mode::Inspect
        };
        let write = self.start || self.resume;
        let stop = if let (Some(key), Some(after)) = (&self.at, self.stop_after) {
            ensure!(write, "a stop point requires --start or --resume");
            Some(Stop {
                key,
                after: serde_json::from_value::<Boundary>(Value::String(after))?,
            })
        } else {
            None
        };
        let job = self
            .sources
            .load(&self.layout, |bytes, scope, review, layout| {
                Job::prepare(bytes, scope, review, |file| {
                    deployment::member(layout, file)
                })
            })?;
        let mut roots = BTreeMap::from([(Area::Journal, self.journal)]);
        if let Some(q) = self.qc_sim {
            roots.insert(Area::Qc, q);
        }
        if let Some(h) = self.h90_sim {
            roots.insert(Area::H90, h);
        }
        ensure!(
            roots.keys().copied().collect::<BTreeSet<_>>() == job.areas(),
            "supply exactly one simulated directory per selected device, including dependencies (--qc-sim, --h90-sim)"
        );
        let mut store = Files::open(roots, self.start, write)?;
        job.run(&mut store, mode, stop)
    }
}

const LOCK: &str = "simulation.lock";
const MARKER: &str = "binding.json";
struct Folder {
    root: PathBuf,
    id: String,
    _lock: File,
}
struct Files {
    dirs: BTreeMap<Area, Folder>,
    write: bool,
}

fn publish_local(root: &Path, name: &str, bytes: &[u8], replace: bool) -> Result<()> {
    let temp = root.join(format!(
        ".pending-{}-{}",
        std::process::id(),
        rigzen_core::digest(bytes)
    ));
    publish(&temp, &root.join(name), bytes, replace, || Ok(()))
}

impl Files {
    fn open(paths: BTreeMap<Area, PathBuf>, start: bool, write: bool) -> Result<Self> {
        let mut dirs = BTreeMap::new();
        for (area, path) in paths {
            let root = directory(&path, start)?.canonicalize()?;
            ensure!(
                !dirs
                    .values()
                    .any(|other: &Folder| other.root.starts_with(&root)
                        || root.starts_with(&other.root)),
                "use separate private directories"
            );
            let marker = root.join(MARKER);
            let lock_path = root.join(LOCK);
            let lock = if start && fs::read_dir(&root)?.next().is_none() {
                create_new(&lock_path)?
            } else {
                regular(&lock_path).context("expected a dedicated Rigzen simulation directory")?
            };
            ensure!(lock.metadata()?.len() == 0, "invalid restore lock");
            if write {
                lock.try_lock()
            } else {
                lock.try_lock_shared()
            }
            .context("restore directory busy")?;
            if start && fs::read_dir(&root)?.all(|e| e.is_ok_and(|item| item.file_name() == LOCK)) {
                publish_local(&root, MARKER, &restore::new_binding(area)?, false)?;
            }
            let id = restore::binding_id(area, &read(&marker)?)?;
            dirs.insert(
                area,
                Folder {
                    root,
                    id,
                    _lock: lock,
                },
            );
        }
        Ok(Self { dirs, write })
    }

    fn folder(&self, area: Area) -> Result<&Path> {
        let dir = self.dirs.get(&area).context("missing simulated receiver")?;
        ensure!(
            rigzen_core::digest(&read(&dir.root.join(MARKER))?) == dir.id,
            "simulation directory changed"
        );
        Ok(&dir.root)
    }
}

impl Storage for Files {
    fn binding(&self, area: Area) -> Result<String> {
        self.folder(area)?;
        Ok(self.dirs[&area].id.clone())
    }
    fn names(&self, area: Area) -> Result<BTreeSet<String>> {
        let mut names = BTreeSet::new();
        for item in fs::read_dir(self.folder(area)?)? {
            let name = item?
                .file_name()
                .into_string()
                .map_err(|_| anyhow::anyhow!("unexpected receiver file"))?;
            // Pending staging files can survive process termination. They
            // are neither durable journal events nor saved observations.
            if name != LOCK && name != MARKER && !name.starts_with(".pending-") {
                names.insert(name);
            }
        }
        Ok(names)
    }
    fn read(&self, area: Area, name: &str) -> Result<Vec<u8>> {
        read(&self.folder(area)?.join(name))
    }
    fn create(&mut self, area: Area, name: &str, bytes: &[u8]) -> Result<()> {
        ensure!(self.write, "read-only restore");
        publish_local(self.folder(area)?, name, bytes, false)
    }
    fn checkpoint(&mut self, bytes: &[u8]) -> Result<()> {
        ensure!(self.write, "read-only restore");
        let dir = self.folder(Area::Journal)?;
        let path = dir.join("checkpoint.json");
        let replace = match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == ErrorKind::NotFound => false,
            other => {
                other?;
                regular(&path)?;
                true
            }
        };
        publish_local(dir, "checkpoint.json", bytes, replace)
    }
}
