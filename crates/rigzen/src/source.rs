//! Source builds consume a standalone definition. Only an explicit collection
//! index can name adjacent JSON or YAML files. Output paths always come from the CLI.
use super::{ConfigFormat, read, write_new};
use anyhow::{Context, Result, ensure};
use clap::Subcommand;
use rigzen_core::{
    recipe::Recipe,
    source::{Load, Manual, Revision, RevisionSnapshot, Session, Source, resolve_collection},
};
use std::{fs, path::PathBuf};

pub(crate) mod install;
pub(crate) use install::read_stage;

// Keep each option group in a separate clap parser frame. In Windows
// debug builds one large derived command can exhaust a test thread stack.
#[derive(clap::Args)]
pub struct YamlArgs {
    #[arg(required_unless_present = "example")]
    source: Option<PathBuf>,
    /// Choose a preset by exact key in a collection.
    #[arg(long, requires = "source")]
    preset: Option<String>,
    /// Generate a synthetic dual-amp rig with both H90 roles.
    #[arg(long,conflicts_with_all=["source","preset"])]
    example: bool,
    /// Convert every member to YAML in a new folder with a JSON index.
    #[arg(long,requires_all=["source","out"],conflicts_with_all=["preset","example"])]
    collection: bool,
    /// Write a new file exclusively. Otherwise print the complete YAML.
    #[arg(long)]
    out: Option<PathBuf>,
}

#[derive(clap::Args)]
pub struct AddArgs {
    /// An existing private collection index.
    index: PathBuf,
    /// A complete QC rig, a QC source without MIDI, or one H90 program.
    source: PathBuf,
    /// New collection key for a QC preset.
    #[arg(long, required_unless_present = "slot")]
    key: Option<String>,
    /// Logical position when adding an independent H90 program.
    #[arg(long,conflicts_with_all=["key","on_load_slot","manual_slot"])]
    slot: Option<u8>,
    /// Use this logical slot and remap only the new preset's existing on-load PC.
    #[arg(long, requires = "key")]
    on_load_slot: Option<u8>,
    /// Set the logical manual program without changing QC MIDI.
    #[arg(long, requires = "key")]
    manual_slot: Option<u8>,
    /// Refuse changed inputs, dependencies or options after preview.
    #[arg(long)]
    review_id: Option<String>,
    /// Write a new source directory exclusively. Omit to preview.
    #[arg(long, conflicts_with = "verify")]
    out: Option<PathBuf>,
    /// Verify an earlier addition against the current inputs.
    #[arg(long)]
    verify: Option<PathBuf>,
}

impl AddArgs {
    fn run(self) -> Result<()> {
        let index = IndexFiles::open(&self.index)?;
        let request = rigzen_core::source::Addition {
            key: self.key.as_deref(),
            slot: self.slot,
            on_load_slot: self.on_load_slot,
            manual_slot: self.manual_slot,
        };
        let result = request.review(&index.bytes, &read(&self.source)?, |name| {
            index.member(name)
        })?;
        if let Some(id) = self.review_id {
            ensure!(
                result.report["review_id"] == id,
                "collection addition differs from the reviewed inputs"
            );
        }
        emit_collection(result, self.out, self.verify)
    }
}

#[derive(clap::Args)]
pub struct ArrangeArgs {
    /// The explicitly selected collection. All references must be declared here.
    index: PathBuf,
    /// A block-style rigzen.arrangement YAML file.
    arrangement: PathBuf,
    /// Show dependency and layout checks, plus a source diff when resolvable.
    #[arg(long, conflicts_with = "out")]
    preview: bool,
    /// Write a new standalone YAML rig exclusively. Defaults to stdout.
    #[arg(long)]
    out: Option<PathBuf>,
}

impl ArrangeArgs {
    fn run(self) -> Result<()> {
        let index = IndexFiles::open(&self.index)?;
        let review =
            rigzen_core::source::arrange(&index.bytes, &read(&self.arrangement)?, |file| {
                index.member(file)
            })?;
        if self.preview {
            return emit(None, &serde_json::to_vec_pretty(&review.report)?);
        }
        let yaml = review
            .yaml
            .context("QC placement unresolved. Inspect --preview before exporting")?;
        emit(self.out, yaml.as_bytes())
    }
}

#[derive(clap::Args)]
pub struct CompareDefaultsArgs {
    /// A standalone source or collection index.
    source: PathBuf,
    /// Compare the grid models across every preset in a collection.
    #[arg(long, conflicts_with = "preset")]
    collection: bool,
    /// Compare one preset from a collection.
    #[arg(long)]
    preset: Option<String>,
    /// QC-only placement YAML or JSON. Repeat for more examples.
    #[arg(long, required = true)]
    defaults: Vec<PathBuf>,
    /// Also rehearse settings against a complete matching placement. Never combines examples.
    #[arg(long)]
    rehearse: bool,
}

impl CompareDefaultsArgs {
    fn run(self) -> Result<()> {
        let examples = self.defaults.iter().map(|p| read(p));
        let report = if self.collection {
            let index = IndexFiles::open(&self.source)?;
            resolve_collection(&index.bytes, None, |file| index.member(file))?
                .compare_defaults_with_rehearsal(examples, self.rehearse)?
        } else {
            Selection {
                source: self.source,
                preset: self.preset,
                manual: false,
            }
            .open()?
            .compare_defaults_with_rehearsal(examples, self.rehearse)?
        };
        emit(None, &serde_json::to_vec_pretty(&report)?)
    }
}

#[derive(clap::Args)]
pub struct AdaptQcArgs {
    /// A standalone source or collection index.
    source: PathBuf,
    /// A separate QC-only source with the exact same models and positions.
    placement: PathBuf,
    /// Use one preset from the collection.
    #[arg(long)]
    preset: Option<String>,
    /// Distinct name of the derived preset.
    #[arg(long)]
    name: String,
    /// Keep the placement's explicit notify flag at this cell (e.g. R1C2). Repeat per difference.
    #[arg(long, value_name = "CELL")]
    use_placement_notify: Vec<String>,
    /// Keep one supported set of original port pairs on a new QC-only trial after the serial rehearsal passes.
    #[arg(long)]
    keep_stored_ports: bool,
    /// Exclusively create the derived YAML. Omit to see the offline review.
    #[arg(long)]
    out: Option<PathBuf>,
}

impl AdaptQcArgs {
    fn run(self) -> Result<()> {
        let session = Selection {
            source: self.source,
            preset: self.preset,
            manual: false,
        }
        .open()?;
        let placement = read(&self.placement)?;
        let review = if self.keep_stored_ports {
            session.adapt_qc_stored_ports(&placement, &self.name, &self.use_placement_notify)?
        } else {
            session.adapt_qc_with_notify(&placement, &self.name, &self.use_placement_notify)?
        };
        if self.out.is_some() {
            return emit(self.out, review.yaml.as_bytes());
        }
        emit(None, &serde_json::to_vec_pretty(&review.report)?)
    }
}

#[derive(clap::Args)]
pub struct VaryArgs {
    /// A standalone source or collection index.
    source: PathBuf,
    /// A small rigzen.variation YAML file. No embedded files or device operations.
    variation: PathBuf,
    /// Use one complete preset from a collection.
    #[arg(long)]
    preset: Option<String>,
    /// Preview one H90 control against an existing verified working/playlist archive.
    #[arg(long, requires = "preview")]
    h90_working: Option<PathBuf>,
    /// Show an offline diff and installation limits instead of producing YAML.
    #[arg(long, conflicts_with = "out")]
    preview: bool,
    /// Create a new standalone YAML document exclusively. Defaults to stdout.
    #[arg(long)]
    out: Option<PathBuf>,
}

impl VaryArgs {
    fn run(self) -> Result<()> {
        let session = Selection {
            source: self.source,
            preset: self.preset,
            manual: false,
        }
        .open()?;
        let session = bind_working(session, self.h90_working)?;
        let changes = read(&self.variation)?;
        if self.preview {
            return emit(
                None,
                &serde_json::to_vec_pretty(&session.preview_variation(&changes)?)?,
            );
        }
        emit(self.out, session.variation_yaml(&changes)?.as_bytes())
    }
}

#[derive(clap::Args)]
pub struct ComposeArgs {
    /// Single-device QC source, YAML or JSON.
    #[arg(long)]
    qc: PathBuf,
    /// Primary single-device H90 source, YAML or JSON.
    #[arg(long)]
    h90: PathBuf,
    #[arg(long)]
    on_load_slot: u8,
    #[arg(long)]
    channel: u8,
    #[arg(long)]
    first_pc: u8,
    /// Explicitly add or replace the one bank-free on-load PC at index zero in the new file.
    #[arg(long)]
    set_on_load: bool,
    /// Optional second H90 source selected by hand.
    #[arg(long, requires_all=["manual_slot","manual_scene"])]
    manual_h90: Option<PathBuf>,
    #[arg(long, requires = "manual_h90")]
    manual_scene: Option<char>,
    #[arg(long, requires = "manual_h90")]
    manual_slot: Option<u8>,
    /// Create a new YAML file exclusively or print it to stdout.
    #[arg(long)]
    out: Option<PathBuf>,
}

impl ComposeArgs {
    fn run(self) -> Result<()> {
        let primary = read(&self.h90)?;
        let second = self.manual_h90.as_deref().map(read).transpose()?;
        let manual = second
            .as_deref()
            .zip(self.manual_slot.zip(self.manual_scene))
            .map(|(program, (slot, scene))| (program, Manual { scene, slot }));
        let on_load = Load {
            channel: self.channel,
            first_pc: self.first_pc,
            slot: self.on_load_slot,
        };
        let source = Source::compose(
            &read(&self.qc)?,
            &primary,
            on_load,
            manual,
            self.set_on_load,
        )?;
        emit(self.out, source.yaml()?.as_bytes())
    }
}

#[derive(clap::Args)]
pub struct CompileArgs {
    source: PathBuf,
    /// Convert every member to JSON in a new folder with a JSON index.
    #[arg(long, requires = "out")]
    collection: bool,
    #[arg(long)]
    out: Option<PathBuf>,
}

#[derive(clap::Args)]
pub struct DraftArgs {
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
}

#[derive(clap::Args)]
pub struct CollectionArgs {
    index: PathBuf,
    /// Reconstruct each program once and all presets into a new folder.
    #[arg(long,conflicts_with_all=["preset","verify"])]
    build: Option<PathBuf>,
    /// Rebuild in memory and check every candidate and the collection report.
    #[arg(long, conflicts_with = "preset")]
    verify: Option<PathBuf>,
    /// Return this complete source instead of the collection report.
    #[arg(long)]
    preset: Option<String>,
    /// Create an exclusive source file. Defaults to stdout.
    #[arg(long, requires = "preset")]
    out: Option<PathBuf>,
}

#[derive(clap::Args)]
pub struct RecipeArgs {
    #[command(flatten)]
    selection: Selection,
    #[arg(long)]
    block: Option<String>,
    #[arg(long)]
    scene: Option<char>,
    /// Only existing supported QC switch and bypass scene assignments.
    #[arg(long)]
    scene_states: bool,
    /// Supported shared switches and grid bypass. Affects every scene.
    #[arg(long,conflicts_with_all=["scene","scene_states","h90_performance","remap_slot"])]
    shared_states: bool,
    /// Reviewable H90 assignment and routing settings in the selected program.
    #[arg(long,conflicts_with_all=["scene_states","scene"])]
    h90_performance: bool,
    /// Move this program and all its references to an undeclared logical slot.
    #[arg(long,requires="preset",conflicts_with_all=["block","scene","scene_states","h90_performance"])]
    remap_slot: Option<u8>,
    /// Relocate an existing QC stomp group to a free index (both zero-based).
    #[arg(long,num_args=2,value_names=["FROM","TO"],conflicts_with_all=["block","scene","scene_states","shared_states","h90_performance","remap_slot"])]
    move_stomp: Option<Vec<u8>>,
    #[arg(long)]
    out: Option<PathBuf>,
}

#[derive(clap::Args)]
pub struct CompatibilityArgs {
    source: PathBuf,
    /// Check every preset and program in a collection.
    #[arg(long, conflicts_with = "preset")]
    collection: bool,
    /// Select a single preset and all its declared programs.
    #[arg(long)]
    preset: Option<String>,
    #[arg(long,default_value=rigzen_core::firmware::COROS)]
    coros: String,
    #[arg(long,default_value=rigzen_core::firmware::H90)]
    h90_firmware: String,
    /// Fail without JSON output if any section is incompatible.
    #[arg(long)]
    require_supported: bool,
}

#[derive(clap::Args)]
pub struct CapabilityArgs {
    source: PathBuf,
    /// Check a single named member and both of its program roles.
    #[arg(long, conflicts_with = "collection")]
    preset: Option<String>,
    /// Include the whole collection and all program users.
    #[arg(long)]
    collection: bool,
    /// Keep each model summary and omit the detailed control arrays.
    #[arg(long)]
    compact: bool,
    /// Group source blockers, dependencies and prior operation coverage across a collection.
    #[arg(long, requires = "collection", conflicts_with = "compact")]
    summary: bool,
}

#[derive(Subcommand)]
pub enum Action {
    /// Identify editable controls, construction limits and prior device evidence. File-only.
    Capabilities(Box<CapabilityArgs>),
    /// Offline installation rehearsals and private candidate staging. No device access.
    #[command(subcommand)]
    Install(Box<install::Command>),
    /// Export a standalone human-editable YAML rig from a source or selected collection preset.
    Yaml(Box<YamlArgs>),
    /// Compile a complete YAML rig to validated standalone JSON. No hardware access.
    Compile(Box<CompileArgs>),
    /// Combine standalone QC and H90 definitions into a new self-contained YAML rig.
    Compose(Box<ComposeArgs>),
    /// Apply a small YAML variation to a validated source, preserving all unrelated settings.
    Vary(Box<VaryArgs>),
    /// Create a separate QC source on a matching single or linked serial placement.
    AdaptQc(Box<AdaptQcArgs>),
    /// Compare model controls with one or more independent QC placements offline.
    CompareDefaults(Box<CompareDefaultsArgs>),
    /// Reuse complete QC blocks in one collection and check the resulting placement.
    Arrange(Box<ArrangeArgs>),
    /// Add a standalone rig or program to a new collection. Keep existing members unchanged.
    Add(Box<AddArgs>),
    /// Convert an offline native export to a private, standalone JSON source.
    Draft(Box<DraftArgs>),
    /// Check a collection, or assemble one preset with its declared programs.
    Collection(Box<CollectionArgs>),
    /// Generate a synthetic dual-amp collection and two programs for offline use.
    Example {
        /// Create a new folder with four standalone JSON files.
        #[arg(long, conflicts_with = "verify")]
        out: Option<PathBuf>,
        /// Compare a previously generated folder with this build's example.
        #[arg(long)]
        verify: Option<PathBuf>,
    },
    /// Isolate one preset and its referenced programs as a source-only collection.
    Isolate {
        index: PathBuf,
        #[arg(long)]
        preset: String,
        /// Create a new folder containing only the index and standalone members.
        #[arg(long, conflicts_with = "verify")]
        out: Option<PathBuf>,
        /// Rebuild from the original collection and compare an isolated folder byte for byte.
        #[arg(long)]
        verify: Option<PathBuf>,
    },
    /// Draft schema 1 YAML or a source-only JSON proposal.
    Recipe(Box<RecipeArgs>),
    /// Review a recipe or typed proposal against this source and role.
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
        /// New source file, or a new collection directory with --preset.
        #[arg(long)]
        out: PathBuf,
    },
    /// Serve an immutable source view over local MCP stdio.
    Mcp {
        #[command(flatten)]
        selection: Selection,
        /// Bind H90 variation previews to an existing playlist archive. Read-only.
        #[arg(long)]
        h90_working: Option<PathBuf>,
    },
    /// Print client configuration after validating the chosen source.
    McpConfig {
        #[command(flatten)]
        selection: Selection,
        #[arg(long,value_enum,default_value_t=ConfigFormat::Json)]
        format: ConfigFormat,
    },
    /// Compare a complete source with loose files or verified capture folders.
    Compare(Box<Observations>),
    /// Compare two standalone definitions or two complete collections.
    Diff {
        before: PathBuf,
        after: PathBuf,
        /// Each input is an index. Read and validate all its adjacent members.
        #[arg(long)]
        collection: bool,
    },
    /// Check the target firmware and source layouts without contacting a device.
    Compatibility(Box<CompatibilityArgs>),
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
pub struct Observations {
    source: PathBuf,
    /// Raw BinaryPreset or verified QC working capture directory.
    #[arg(long)]
    qc: Option<PathBuf>,
    /// Saved program file or verified full H90 playlist capture directory.
    #[arg(long)]
    h90: Option<PathBuf>,
    /// Additional native file. Capture folders already include both programs.
    #[arg(long)]
    manual_h90: Option<PathBuf>,
    /// Expect the manually paired scene and working program in capture mode.
    #[arg(long,requires_all=["qc","h90"],conflicts_with="manual_h90")]
    manual: bool,
    /// Standalone H90 source only. Defaults to the captured working slot.
    #[arg(long, requires = "h90")]
    slot: Option<u32>,
    /// Compare directory records with this earlier verified QC capture.
    #[arg(long,requires_all=["qc","position"])]
    before_qc: Option<PathBuf>,
    /// Only this zero-based position may differ. Must be selected in the later capture.
    #[arg(long, requires = "before_qc")]
    position: Option<u32>,
    /// Compare every saved program against this earlier full playlist capture.
    #[arg(long, requires = "h90")]
    before_h90: Option<PathBuf>,
}

impl Observations {
    fn compare(&self) -> Result<serde_json::Value> {
        let source = Source::parse(&read(&self.source)?)?;
        let paths = [
            self.qc.as_deref(),
            self.h90.as_deref(),
            self.manual_h90.as_deref(),
        ];
        if paths.iter().flatten().any(|p| p.is_dir()) {
            ensure!(
                paths.iter().flatten().all(|p| p.is_dir()) && self.manual_h90.is_none(),
                "use either loose files or capture directories, with one full H90 playlist"
            );
            let (first, second) = source.program_slots();
            ensure!(
                self.slot.is_none() || first.is_none(),
                "paired H90 slots are fixed by the source"
            );
            let qc = self
                .qc
                .as_deref()
                .map(super::archive::checked)
                .transpose()?
                .map(|c| c.qc())
                .transpose()?;
            let playlist = self
                .h90
                .as_deref()
                .map(super::archive::checked)
                .transpose()?;
            let primary = playlist
                .as_ref()
                .map(|p| p.h90(first.or(self.slot)))
                .transpose()?;
            let other = playlist
                .as_ref()
                .zip(second)
                .map(|(p, slot)| p.h90(Some(slot)))
                .transpose()?;
            let mut report = source.compare_captures(
                qc.as_ref(),
                primary.as_ref(),
                other.as_ref(),
                self.manual,
            )?;
            if let Some(path) = &self.before_qc {
                let before = super::archive::checked(path)?.qc()?;
                let position = self.position.context("expected zero-based QC position")?;
                report["preservation"]["qc"] = qc
                    .as_ref()
                    .context("missing later QC capture")?
                    .compare_directory(&before, position)?;
            }
            if let Some(path) = &self.before_h90 {
                let before = super::archive::checked(path)?.h90(first.or(self.slot))?;
                report["preservation"]["h90"] = source.compare_playlists(
                    &before,
                    primary.as_ref().context("missing later H90 playlist")?,
                )?;
            }
            Ok(report)
        } else {
            ensure!(
                !self.manual
                    && self.slot.is_none()
                    && self.before_qc.is_none()
                    && self.before_h90.is_none()
                    && self.position.is_none(),
                "slot, working selection and preservation checks require capture folders"
            );
            source.compare_files(
                self.qc.as_deref().map(read).transpose()?.as_deref(),
                self.h90.as_deref().map(read).transpose()?.as_deref(),
                self.manual_h90.as_deref().map(read).transpose()?.as_deref(),
            )
        }
    }
}

#[derive(clap::Args)]
pub struct Selection {
    source: PathBuf,
    /// Select a key when the input is a collection index.
    #[arg(long)]
    preset: Option<String>,
    /// Use the manually selected H90 program. QC controls are unchanged.
    #[arg(long)]
    manual: bool,
}

impl Selection {
    pub(crate) fn original(index: PathBuf, key: String) -> Result<Session> {
        Self {
            source: index,
            preset: Some(key),
            manual: false,
        }
        .open()
    }

    fn open(&self) -> Result<Session> {
        if let Some(key) = &self.preset {
            let name = self
                .source
                .file_name()
                .and_then(|n| n.to_str())
                .context("expected a portable collection index filename")?;
            let index = IndexFiles::open(&self.source)?;
            Session::from_collection(name, &index.bytes, key, self.manual, |n| index.member(n))
        } else {
            Source::parse(&read(&self.source)?)?.session(self.manual)
        }
    }

    fn config(&self, format: ConfigFormat, profiles: crate::profiles::Selection) -> Result<String> {
        self.open()?;
        let path = std::path::absolute(&self.source)?;
        let mut args = profiles.config_args()?;
        args.extend([
            "source".to_string(),
            "mcp".into(),
            path.to_str().context("MCP paths must be UTF-8")?.to_owned(),
        ]);
        if let Some(preset) = &self.preset {
            args.push(format!("--preset={preset}"));
        }
        if self.manual {
            args.push("--manual".into());
        }
        super::Inputs::render_config(args, format)
    }
}

fn bind_working(session: Session, archive: Option<PathBuf>) -> Result<Session> {
    match archive {
        None => Ok(session),
        Some(dir) => {
            session.with_h90_working(crate::archive::checked(&dir)?.working_observation()?)
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn serve(selection: Selection, h90_working: Option<PathBuf>) -> Result<()> {
    super::mcp::serve_source(bind_working(selection.open()?, h90_working)?).await
}

fn save(path: &std::path::Path, bytes: &[u8]) -> Result<()> {
    write_new(path, bytes)?;
    ensure!(read(path)? == bytes, "new file readback failed");
    Ok(())
}

pub(crate) struct IndexFiles {
    pub(crate) bytes: Vec<u8>,
    path: PathBuf,
    names: std::collections::BTreeSet<std::ffi::OsString>,
}

impl IndexFiles {
    pub(crate) fn open(index: &std::path::Path) -> Result<Self> {
        ensure!(
            fs::symlink_metadata(index)?.is_file(),
            "expected a collection index file"
        );
        let index = index.canonicalize()?;
        let parent = index.parent().context("missing collection directory")?;
        // Match names exactly even on case-insensitive filesystems.
        let names = fs::read_dir(parent)?
            .map(|e| e.map(|p| p.file_name()))
            .collect::<std::io::Result<std::collections::BTreeSet<_>>>()?;
        Ok(Self {
            bytes: read(&index)?,
            path: index,
            names,
        })
    }

    pub(crate) fn member(&self, file: &str) -> Result<Vec<u8>> {
        let parent = self.path.parent().context("missing collection directory")?;
        ensure!(
            self.names.contains(std::ffi::OsStr::new(file)),
            "missing adjacent file {file}"
        );
        let path = parent.join(file);
        ensure!(
            path != self.path
                && fs::symlink_metadata(&path)?.is_file()
                && path.canonicalize()?.parent() == Some(parent),
            "expected an adjacent regular source file"
        );
        read(&path)
    }
}

fn collection(
    index: &std::path::Path,
    preset: Option<&str>,
    build: Option<PathBuf>,
    verify: Option<PathBuf>,
) -> Result<Vec<u8>> {
    let index = IndexFiles::open(index)?;
    let result = resolve_collection(&index.bytes, preset, |name| index.member(name))?;
    match result.selected {
        Some(source) => source.json(),
        None => {
            let create = build.is_some();
            let report = candidates(build.or(verify), create, result.report, result.files)?;
            Ok(serde_json::to_vec_pretty(&report)?)
        }
    }
}

fn candidates(
    dir: Option<PathBuf>,
    create: bool,
    mut report: serde_json::Value,
    files: std::collections::BTreeMap<impl AsRef<str>, Vec<u8>>,
) -> Result<serde_json::Value> {
    let Some(folder) = dir else { return Ok(report) };
    report["file_readback_verified"] = true.into();
    let bytes = serde_json::to_vec_pretty(&report)?;
    ensure!(
        bytes.len() <= super::MAX_INPUT_BYTES,
        "candidate report exceeds 4 MiB"
    );
    directory(folder, create, files, Some(&bytes))?;
    Ok(report)
}

fn directory(
    folder: PathBuf,
    create: bool,
    files: std::collections::BTreeMap<impl AsRef<str>, Vec<u8>>,
    report: Option<&[u8]>,
) -> Result<()> {
    if create {
        fs::create_dir(&folder).context("expected a new candidate directory")?;
    }
    ensure!(
        fs::symlink_metadata(&folder)?.file_type().is_dir(),
        "expected a candidate directory"
    );
    let mut expected = std::collections::BTreeSet::new();
    let mut check = |name: &str, data: &[u8]| -> Result<()> {
        let path = folder.join(name);
        if create {
            write_new(&path, data)?;
        }
        ensure!(
            fs::symlink_metadata(&path)?.is_file() && read(&path)? == data,
            "{name} differs from reconstruction"
        );
        expected.insert(std::ffi::OsString::from(name));
        Ok(())
    };
    for (name, data) in files {
        check(name.as_ref(), &data)?;
    }
    if let Some(data) = report {
        check("report.json", data)?;
    }
    let actual = fs::read_dir(&folder)?
        .map(|e| e.map(|p| p.file_name()))
        .collect::<std::io::Result<std::collections::BTreeSet<_>>>()?;
    ensure!(
        actual == expected,
        "unexpected files in candidate directory"
    );
    Ok(())
}

// A checkout can contain Git metadata. Never enter it, run Git, accept
// arbitrary output members or relax the regular staging directory checks.
fn verify_isolated(
    dir: &std::path::Path,
    files: &std::collections::BTreeMap<String, Vec<u8>>,
) -> Result<()> {
    ensure!(
        dir.symlink_metadata()?.is_dir(),
        "expected an isolated source directory"
    );
    let mut remaining = files
        .iter()
        .map(|(k, v)| (k.as_str(), v))
        .collect::<std::collections::BTreeMap<_, _>>();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| anyhow::anyhow!("invalid source filename"))?;
        let ty = entry.file_type()?;
        if name == ".git" && ty.is_dir() {
            continue;
        }
        let expected = remaining
            .remove(name.as_str())
            .context("unexpected file in isolated collection")?;
        ensure!(
            ty.is_file() && &read(&entry.path())? == expected,
            "isolated source file differs from reconstruction"
        );
    }
    ensure!(remaining.is_empty(), "missing file in isolated collection");
    Ok(())
}

fn emit_collection(
    mut isolated: rigzen_core::source::Rehearsal,
    out: Option<PathBuf>,
    verify: Option<PathBuf>,
) -> Result<()> {
    let create = out.is_some();
    if let Some(dir) = out.or(verify) {
        if create {
            directory(dir, true, isolated.files, None)?;
        } else {
            verify_isolated(&dir, &isolated.files)?;
        }
        isolated.report["file_readback_verified"] = true.into();
    }
    emit(None, &serde_json::to_vec_pretty(&isolated.report)?)
}

fn convert(index: PathBuf, out: Option<PathBuf>, yaml: bool) -> Result<()> {
    let folder = out.context("missing output directory")?;
    let index = IndexFiles::open(&index)?;
    let product =
        rigzen_core::source::convert_collection(&index.bytes, yaml, |file| index.member(file))?;
    emit_collection(product, Some(folder), None)
}

fn emit(path: Option<PathBuf>, bytes: &[u8]) -> Result<()> {
    if let Some(path) = path {
        save(&path, bytes)?;
    } else {
        println!("{}", std::str::from_utf8(bytes)?);
    }
    Ok(())
}

impl Action {
    pub fn run(self, profiles: crate::profiles::Selection) -> Result<()> {
        let (source, dir, create) = match self {
            Self::Capabilities(args) => {
                let report = if args.collection {
                    let index = IndexFiles::open(&args.source)?;
                    let group = resolve_collection(&index.bytes, None, |name| index.member(name))?;
                    if args.summary {
                        group.coverage_summary()?
                    } else {
                        group.capabilities(args.compact)?
                    }
                } else {
                    Selection {
                        source: args.source,
                        preset: args.preset,
                        manual: false,
                    }
                    .open()?
                    .capabilities(args.compact)?
                };
                return emit(None, &serde_json::to_vec_pretty(&report)?);
            }
            Self::Yaml(args) => {
                let YamlArgs {
                    source,
                    preset,
                    example,
                    collection,
                    out,
                } = *args;
                if collection {
                    return convert(source.context("missing index")?, out, true);
                }
                let text = if example {
                    rigzen_core::source::example_yaml()?
                } else {
                    Selection {
                        source: source.context("missing source")?,
                        preset,
                        manual: false,
                    }
                    .open()?
                    .yaml()?
                };
                return emit(out, text.as_bytes());
            }
            Self::Arrange(args) => return args.run(),
            Self::Add(args) => return args.run(),
            Self::Vary(args) => return args.run(),
            Self::AdaptQc(args) => return args.run(),
            Self::CompareDefaults(args) => return args.run(),
            Self::Compose(args) => return args.run(),
            Self::Compile(args) => {
                let CompileArgs {
                    source,
                    out,
                    collection,
                } = *args;
                if collection {
                    return convert(source, out, false);
                }
                let defined = Source::from_yaml(&read(&source)?)?;
                return emit(out, &defined.json()?);
            }
            Self::Draft(args) => {
                let DraftArgs {
                    qc,
                    h90,
                    manual_h90,
                    on_load_slot,
                    channel,
                    first_pc,
                    manual_scene,
                    manual_slot,
                    out,
                } = *args;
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
                return emit(out, &bytes);
            }
            Self::Example { out, verify } => {
                return emit_collection(rigzen_core::source::example()?, out, verify);
            }
            Self::Isolate {
                index,
                preset,
                out,
                verify,
            } => {
                let selected = Selection {
                    source: index,
                    preset: Some(preset),
                    manual: false,
                }
                .open()?;
                return emit_collection(selected.isolate()?, out, verify);
            }
            Self::Collection(args) => {
                let CollectionArgs {
                    index,
                    preset,
                    out,
                    build,
                    verify,
                } = *args;
                return emit(out, &collection(&index, preset.as_deref(), build, verify)?);
            }
            Self::Recipe(args) => {
                let RecipeArgs {
                    selection,
                    block,
                    scene,
                    scene_states,
                    shared_states,
                    h90_performance,
                    remap_slot,
                    move_stomp,
                    out,
                } = *args;
                let session = selection.open()?;
                if let Some(indices) = move_stomp {
                    let [from, to]: [u8; 2] = indices
                        .try_into()
                        .map_err(|_| anyhow::anyhow!("expected two stomp indices"))?;
                    return emit(out, &session.move_stomp(from, to)?);
                }
                if let Some(to) = remap_slot {
                    return emit(out, &session.remap_slot(to)?);
                }
                if shared_states {
                    return emit(out, &session.shared_states(block.as_deref())?);
                }
                if scene_states {
                    return emit(out, &session.scene_states(block.as_deref(), scene)?);
                }
                if h90_performance {
                    return emit(out, &session.h90_performance(block.as_deref())?);
                }
                let yaml = Recipe::focused(session.rig(), block.as_deref(), scene)?.yaml()?;
                if let Some(path) = out {
                    save(&path, yaml.as_bytes())?;
                } else {
                    print!("{yaml}");
                }
                return Ok(());
            }
            Self::Diff {
                before,
                after,
                collection,
            } => {
                let snapshot = |path: &std::path::Path| -> Result<RevisionSnapshot> {
                    if collection {
                        let index = IndexFiles::open(path)?;
                        RevisionSnapshot::collection(&index.bytes, |name| index.member(name))
                    } else {
                        RevisionSnapshot::source(read(path)?)
                    }
                };
                let report = snapshot(&before)
                    .context("checking earlier revision")?
                    .diff(&snapshot(&after).context("checking later revision")?)?;
                println!("{}", serde_json::to_string_pretty(&report)?);
                return Ok(());
            }
            Self::Compare(observations) => {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&observations.compare()?)?
                );
                return Ok(());
            }
            Self::Plan { selection, recipe } => {
                let plan = selection.open()?.plan_document(&read(&recipe)?)?;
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
                let mut result = serde_json::json!({
                    "plan_id":plan_id,"offline_only":true,"hardware_ready":false,
                    "file_readback_verified":true
                });
                match session.apply_revision(&read(&recipe)?, &plan_id)? {
                    Revision::Source(next) => {
                        let next = if out.extension().is_some_and(|ext| ext == "yaml") {
                            Source::parse(&next)?.yaml()?.into_bytes()
                        } else {
                            next
                        };
                        save(&out, &next)?;
                        result["file_sha256"] = rigzen_core::digest(&next).into();
                    }
                    Revision::Collection { files, review } => {
                        directory(out, true, files, None)?;
                        result["collection_revision"] = review;
                    }
                }
                println!("{}", serde_json::to_string_pretty(&result)?);
                return Ok(());
            }
            Self::Mcp {
                selection,
                h90_working,
            } => return serve(selection, h90_working),
            Self::McpConfig { selection, format } => {
                println!("{}", selection.config(format, profiles)?);
                return Ok(());
            }
            Self::Install(action) => return action.run(),
            Self::Compatibility(args) => {
                let CompatibilityArgs {
                    source,
                    collection,
                    preset,
                    coros,
                    h90_firmware,
                    require_supported,
                } = *args;
                let target = rigzen_core::firmware::Target {
                    coros,
                    h90: h90_firmware,
                };
                let review = if collection {
                    let index = IndexFiles::open(&source)?;
                    resolve_collection(&index.bytes, None, |n| index.member(n))?
                        .compatibility(&target)?
                } else {
                    Selection {
                        source,
                        preset,
                        manual: false,
                    }
                    .open()?
                    .compatibility(&target)
                };
                if require_supported {
                    review.require_supported()?;
                }
                println!("{}", serde_json::to_string_pretty(&review)?);
                return Ok(());
            }
            Self::Check { source } => (source, None, false),
            Self::Build { source, out } => (source, Some(out), true),
            Self::Verify { source, built } => (source, Some(built), false),
        };
        let input = read(&source)?;
        let product = Source::parse(&input)?.build()?;
        let report = candidates(dir, create, product.report, product.files)?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        Ok(())
    }
}
