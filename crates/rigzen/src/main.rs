mod archive;
mod audio;
mod h90_create;
mod h90_edit;
mod h90_factory;
mod h90_init;
mod h90_library_audit;
mod h90_library_create;
mod h90_library_edit;
mod h90_live;
mod h90_pair;
mod h90_select;
mod inventory;
#[cfg(any(windows, target_os = "macos"))]
mod live;
mod private_files;
mod profile;
mod profiles;
mod qc_build;
mod qc_catalog;
mod qc_meter;
mod qc_select;
const DELIVERY_INTENT: &[u8] = br#"{"delivery":"unknown","automatic_retry":false}"#;
mod rig_audit;
mod rig_install;
mod rig_scene;
mod sound;
mod stage;
mod survey;
mod tone;
#[cfg(not(any(windows, target_os = "macos")))]
mod live {
    use super::*;
    pub(crate) use crate::archive::{record_intent, save_created, save_vacant};

    // The portable journal is usable offline, but no QC transport can
    // exist on this platform. Never call the device closure here.
    pub(crate) enum Queue {}
    impl rigzen_core::qc::wire::Transport for Queue {
        fn send(&mut self, _: &[u8; 129]) -> Result<()> {
            match *self {}
        }
        fn receive(&mut self, _: std::time::Duration) -> Result<Option<[u8; 129]>> {
            match *self {}
        }
    }
    pub(crate) fn exclusive_session<T: Send>(
        _: impl FnOnce(&mut Queue) -> Result<T> + Send,
    ) -> Result<T> {
        anyhow::bail!("live QC tones require Windows")
    }
    pub(crate) fn observe_tone(_: u8) -> Result<rigzen_core::qc::wire::VacantGrid> {
        anyhow::bail!("live QC tones require Windows")
    }
    pub fn save(_: &rigzen_core::qc::wire::SavePermit<'_>, _: &Path) -> Result<serde_json::Value> {
        anyhow::bail!("live QC creation requires Windows or macOS")
    }
    pub fn leave(
        _: &rigzen_core::qc::wire::LeavePermit<'_>,
        _: &Path,
    ) -> Result<serde_json::Value> {
        anyhow::bail!("QC selection requires Windows or macOS")
    }
    pub fn read_created(_: u8, _: &Path) -> Result<serde_json::Value> {
        anyhow::bail!("QC observations require Windows or macOS")
    }
    pub fn build_working(
        _: rigzen_core::qc::wire::WorkingPermit,
        _: &Path,
    ) -> Result<serde_json::Value> {
        anyhow::bail!("live working construction requires Windows or macOS")
    }
    pub fn discard(_: rigzen_core::capture::DiscardPermit, _: &Path) -> Result<serde_json::Value> {
        anyhow::bail!("live QC trial discard requires Windows or macOS")
    }
    pub fn select(_: rigzen_core::capture::SelectionPermit, _: &Path) -> Result<serde_json::Value> {
        anyhow::bail!("live QC selection requires Windows or macOS")
    }
    pub fn select_from_vacant(
        _: rigzen_core::capture::VacantSelectionPermit,
        _: &Path,
    ) -> Result<serde_json::Value> {
        anyhow::bail!("live QC selection requires Windows or macOS")
    }
    pub fn edit(
        _: rigzen_core::capture::EditPermit,
        _: &Path,
    ) -> Result<rigzen_core::capture::EditCheck> {
        anyhow::bail!("live QC editing requires Windows or macOS")
    }
    pub fn copy(
        _: rigzen_core::capture::CopyPermit,
        _: &Path,
    ) -> Result<rigzen_core::capture::CopyCheck> {
        anyhow::bail!("live QC copy requires Windows or macOS")
    }
    pub fn devices() -> Result<serde_json::Value> {
        anyhow::bail!("live support requires Windows or macOS")
    }
    pub fn monitor(_: Option<&str>, _: u8) -> Result<serde_json::Value> {
        devices()
    }
    pub fn read(
        _: Device,
        _: Option<&Path>,
        _: bool,
        _: bool,
        _: Option<u8>,
    ) -> Result<serde_json::Value> {
        devices()
    }
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum Device {
    Qc,
    H90,
}
#[derive(Clone, Copy, clap::ValueEnum)]
enum Kind {
    Qc,
    H90,
    Sysex,
    Hid,
}

impl Kind {
    fn load(self, path: &Path) -> Result<Rig> {
        let bytes = read(path)?;
        match self {
            Self::Qc => Rig::inspect(Some(&bytes), None),
            Self::H90 => Rig::inspect(None, Some(&bytes)),
            Self::Sysex => Rig::from_files(None, None, Some(&bytes), None),
            Self::Hid => Rig::from_files(None, None, None, Some(&bytes)),
        }
    }
}

mod mcp;
mod source;
use anyhow::{Context, Result, ensure};
use clap::{Args, Parser, Subcommand};
use rigzen_core::{MAX_INPUT_BYTES, Rig, recipe::Recipe};
use std::{
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
};

#[derive(Parser)]
#[command(version, about = "Inspect, compare and plan guitar rig settings")]
struct Cli {
    #[command(flatten)]
    profiles: profiles::Selection,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Start a QC or H90 library conversation, offline unless attached to an authorized working session.
    Sound(Box<sound::Inputs>),
    /// Manage and review device support data offline.
    Profiles(Box<profiles::Inputs>),
    /// Rebuild the offline capability inventory and gap list from private inputs.
    Inventory(Box<inventory::Inputs>),
    /// Discover, compare and verify versioned full-size QC models.
    #[command(subcommand)]
    QcCatalog(qc_catalog::Action),
    /// Read QC hardware meters or compare saved readings without recording audio.
    #[command(subcommand)]
    QcMeter(qc_meter::Action),
    /// Prepare, measure or compare repeatable QC reamp passes.
    #[command(subcommand)]
    Audio(audio::Action),

    /// Author, validate and iterate on one QC sound from YAML or JSON.
    #[command(subcommand)]
    Tone(Box<tone::Action>),
    /// Draft, check or build independent offline source definitions.
    #[command(subcommand)]
    Source(Box<source::Action>),
    /// List reviewed models or inspect one model and its control permissions offline.
    Models {
        /// QC model ID. Use with --capture for observed declarations.
        #[arg(long, conflicts_with = "h90")]
        qc: Option<u32>,
        /// H90 algorithm name. Use with --capture for observed presence.
        #[arg(long)]
        h90: Option<String>,
        /// Private QC or H90 target archive. Never opens hardware.
        #[arg(long)]
        capture: Option<PathBuf>,
    },
    /// Show decoded settings as JSON.
    Inspect(ReviewInputs),
    /// List QC blocks and scenes, H90 sides and capture contents.
    Summary(ReviewInputs),
    /// Compare two files of the same kind, including their raw SHA-256.
    Diff {
        kind: Kind,
        before: PathBuf,
        after: PathBuf,
    },
    /// Compare QC scene parameters and bypass flags (A through H).
    Compare {
        from: String,
        to: String,
        #[arg(long, conflicts_with_all=["qc","demo"])]
        profile: Option<PathBuf>,
        #[arg(long, conflicts_with = "demo")]
        qc: Option<PathBuf>,
        #[arg(long)]
        demo: bool,
    },
    /// Export a read-only QC patch with switch states, bypass and recipe gaps.
    QcPatch {
        #[arg(long, conflicts_with_all=["qc","demo"])]
        profile: Option<PathBuf>,
        #[arg(long, conflicts_with = "demo")]
        qc: Option<PathBuf>,
        #[arg(long)]
        demo: bool,
        /// Restrict scene tables to one letter A-H. Keep shared controls.
        #[arg(long)]
        scene: Option<char>,
        /// New private JSON file. Defaults to stdout.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Review H90 routing, saved mappings and schema 1 coverage offline.
    H90Patch {
        #[arg(long,conflicts_with_all=["h90","sysex"])]
        profile: Option<PathBuf>,
        #[arg(long, conflicts_with = "sysex")]
        h90: Option<PathBuf>,
        /// Select one saved file from a playlist capture.
        #[arg(long, requires = "h90")]
        slot: Option<u32>,
        /// A recorded saved-program reply.
        #[arg(long)]
        sysex: Option<PathBuf>,
        /// New private JSON file. Defaults to stdout.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Extract a saved H90 reply to a new .pgm90 file. No pedal access.
    Extract {
        #[arg(long)]
        sysex: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Discover QC and H90 candidates on this machine (live).
    Devices,
    /// Offline H90 creation preview. Requires --execute and explicit approval to open MIDI.
    H90Create(Box<h90_create::Create>),
    /// Preview initialization of one inactive H90 slot. Replacement requires explicit approval.
    H90Init(Box<h90_init::Init>),
    /// Review both H90 creations in role order. File-only unless explicitly executed.
    H90Install(Box<h90_pair::Install>),
    /// Preview or verify the recall of one exact saved H90 source. Windows execution is explicit.
    H90Select(Box<h90_select::Select>),
    /// Read private native H90 library examples or replay a completed read offline.
    H90Library(Box<h90_factory::ReadLibrary>),
    /// Replay an ordered series of H90 library saves, selections and returns offline.
    H90LibraryAudit(Box<h90_library_audit::Audit>),
    /// Stage a native library draft for one inactive INIT. Only --execute can open MIDI.
    H90LibraryCreate(Box<h90_library_create::Create>),
    /// Review, verify or explicitly trial Hall A Mod Level on one selected library draft.
    H90LibraryEdit(Box<h90_library_edit::Edit>),
    /// Inspect or revise the working controls of a recalled library program.
    H90Live(Box<h90_live::Edit>),
    /// Save an accepted H90 live definition to an inactive INIT. Recall and return separately.
    H90LiveSave(Box<h90_live::Save>),
    /// Trial one unsaved, reversible Room A Mix change. Offline until --execute.
    H90Edit(Box<h90_edit::Edit>),
    /// Compare two complete H90 working and saved observations offline.
    H90WorkingCheck {
        before: PathBuf,
        after: PathBuf,
        /// Require an unchanged marked knob difference from the saved program.
        #[arg(long)]
        require_edit: bool,
    },
    /// Compare captured H90 selection notifications with a separate target archive offline.
    H90RecallCheck {
        /// Raw pair of post-selection H90 notifications in wire order.
        #[arg(long)]
        events: PathBuf,
        /// Complete H90 target observation including the saved playlist.
        #[arg(long)]
        after: PathBuf,
        /// Expected displayed program number.
        #[arg(long,value_parser=clap::value_parser!(u8).range(1..=99))]
        slot: u8,
    },
    /// Check target choices for a collection. Only --read can open the devices.
    RigSurvey(Box<survey::Survey>),
    /// Stage two H90 roles and review the whole installation offline in a private folder.
    RigPrepare(Box<rig_install::Prepare>),
    /// Review one staged installation. Only explicit execution on Windows can change either device.
    RigInstall(Box<rig_install::Install>),
    /// Recompute a complete rig trial from the source and private evidence. No device access.
    RigAudit(Box<rig_audit::Audit>),
    /// Preview a manual pairing check. Requires --observe for read-only hardware access.
    RigObserve(Box<rig_audit::Observe>),
    /// Match a QC scene to one saved H90 program. Hardware requires a reviewed --execute.
    RigScene(Box<rig_scene::Args>),
    /// List MIDI input names or record a short input-only PC/CC window (live).
    Monitor {
        /// List input names without opening any input.
        #[arg(long, conflicts_with_all=["input","seconds","out"])]
        list: bool,
        /// Exact name of a unique MIDI input. No MIDI output is opened.
        #[arg(long, required_unless_present = "list", requires = "out")]
        input: Option<String>,
        /// Observation time, 1 through 60 seconds. Defaults to 10.
        #[arg(long, value_parser=clap::value_parser!(u8).range(1..=60))]
        seconds: Option<u8>,
        /// New private JSON log. Only PC and CC events are retained.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Query a connected device without changing presets (experimental).
    Read {
        device: Device,
        /// Create a new private capture folder and verify its files.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Include all 99 saved H90 files. Requires a new output folder.
        #[arg(long, requires = "out")]
        playlist: bool,
        /// Keep the QC setlist and model data or include H90 identity and effects with --playlist.
        #[arg(long, requires = "out")]
        target: bool,
        /// QC only. Require the already selected zero-based position to have a blank directory entry.
        #[arg(long,requires_all=["target","out"],conflicts_with="playlist")]
        vacant_position: Option<u8>,
        /// Diagnose a QC creation without assuming the working title has refreshed.
        #[arg(long,requires_all=["target","out"],conflicts_with_all=["playlist","vacant_position"])]
        post_create_position: Option<u8>,
    },
    /// Verify capture checksums, report consistency and saved program identities.
    Verify { folder: PathBuf },
    /// Pin verified captures, MIDI mapping and protected slots in a private profile.
    Profile(profile::Create),
    /// Write an editable version 1 YAML recipe to stdout or a new file.
    Recipe {
        #[command(flatten)]
        inputs: Inputs,
        /// One exact QC block (e.g. R1C1 or R3.mixer[0]) or H90 side A or B.
        #[arg(long)]
        block: Option<String>,
        /// Only QC scene-assigned controls for this scene (A-H).
        #[arg(long)]
        scene: Option<char>,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Preview one guarded QC position change. No save, edit or automatic return.
    QcSelect(Box<qc_select::Select>),
    /// Preview discarding one exact unnamed, unsaved QC trial by switching away.
    QcDiscard(Box<qc_select::Discard>),
    /// Preview or apply one verified unsaved QC construction phase. Never saves.
    QcBuild(Box<qc_build::Build>),
    /// Select a verified blank, build an unsaved QC trial and check two fresh reads.
    QcTrial(Box<qc_build::Trial>),
    /// Isolate model placement on a reviewed test layout. No settings or save.
    QcStudy(Box<qc_build::Study>),
    /// Study stored ports on a completed serial trial. No save or MIDI.
    QcPorts(Box<qc_build::Ports>),
    /// Configure the verified H90 load role on a finished, still-unsaved QC build.
    QcOnLoad(Box<qc_build::OnLoad>),
    /// Save a completed QC build once, optionally verify a paired round trip.
    QcFinish(Box<qc_build::Finish>),
    /// Review a complete paired QC installation, from a vacant position through recall.
    QcInstall(Box<qc_build::Install>),
    /// Preview one unsaved QC control. Static settings affect all scenes.
    QcEdit(Box<QcEdit>),
    /// Compare the full QC working readback against a reviewed edit offline.
    QcEditCheck {
        folder: PathBuf,
        #[arg(long)]
        edit_id: String,
        /// Defaults to the run's after folder. May be a later QC capture.
        #[arg(long)]
        after: Option<PathBuf>,
    },
    /// Preview a native save of the unedited working grid. Requires --execute to open USB.
    QcCopy {
        /// Verified source capture. Prefer a profile to include protected positions.
        #[arg(long, conflicts_with = "profile", required_unless_present = "profile")]
        qc: Option<PathBuf>,
        #[arg(long)]
        profile: Option<PathBuf>,
        /// Second, later QC capture of the same source.
        #[arg(long)]
        check: PathBuf,
        /// Zero-based slot in the same setlist. Must still be empty on the device.
        #[arg(long)]
        destination: u32,
        #[arg(long)]
        name: String,
        /// Send one persistent native save. This can change the active preset.
        #[arg(long,requires_all=["copy_id","out"])]
        execute: bool,
        /// Complete ID printed by a reviewed qc-copy preview.
        #[arg(long, requires = "execute")]
        copy_id: Option<String>,
        /// New private run directory for the backup and verification records.
        #[arg(long, requires = "execute")]
        out: Option<PathBuf>,
    },
    /// Reconcile a copy attempt offline using its before capture and a later observation.
    QcCopyCheck {
        folder: PathBuf,
        #[arg(long)]
        copy_id: String,
        /// Defaults to the run's after folder. May be a later QC capture.
        #[arg(long)]
        after: Option<PathBuf>,
    },
    /// Compare QC working captures before, away from and back on a preset.
    QcReloadCheck {
        before: PathBuf,
        away: PathBuf,
        after: PathBuf,
    },
    /// Check a reviewed QC edit and proposed copy destination against another capture.
    QcPreflight {
        recipe: PathBuf,
        #[command(flatten)]
        inputs: Inputs,
        #[arg(long)]
        plan_id: String,
        /// A second QC capture folder from a later observation.
        #[arg(long)]
        check: PathBuf,
        /// Proposed new zero-based directory position (0 through 255).
        #[arg(long)]
        destination: u32,
        /// Proposed new preset name, checked for collisions.
        #[arg(long)]
        name: String,
    },
    /// Preview an offline recipe with three-way conflict detection.
    Plan {
        recipe: PathBuf,
        #[command(flatten)]
        inputs: Inputs,
    },
    /// Make a new offline folder of reviewed candidates and original bytes.
    Stage {
        recipe: PathBuf,
        #[command(flatten)]
        inputs: Inputs,
        /// Pin the ID returned by plan after reviewing every change.
        #[arg(long)]
        plan_id: String,
        #[arg(long)]
        out: PathBuf,
    },
    /// Check a staged review, originals and candidates against a retained ID.
    VerifyStage {
        folder: PathBuf,
        #[arg(long)]
        plan_id: String,
    },
    /// Copy verified originals to a fresh folder without touching a device.
    Recover {
        folder: PathBuf,
        #[arg(long)]
        plan_id: String,
        #[arg(long)]
        out: PathBuf,
    },
    /// Render a reviewed H90-only plan to a new .pgm90 file.
    Render {
        recipe: PathBuf,
        #[arg(long)]
        h90: PathBuf,
        /// Exact ID from a reviewed H90-only plan.
        #[arg(long)]
        plan_id: String,
        #[arg(long)]
        out: PathBuf,
    },
    /// Find possible shared H90 programs from QC on-load MIDI messages.
    Links {
        #[arg(long,conflicts_with_all=["qc","sysex","channel","first_pc"])]
        profile: Option<PathBuf>,
        #[arg(long, required_unless_present = "profile")]
        qc: Vec<PathBuf>,
        #[arg(long, required_unless_present = "profile")]
        sysex: Option<PathBuf>,
        #[arg(long, required_unless_present = "profile")]
        channel: Option<u8>,
        /// Raw MIDI program number that selects displayed slot 1.
        #[arg(long, required_unless_present = "profile")]
        first_pc: Option<u8>,
    },
    /// Serve immutable snapshots over local MCP stdio.
    Mcp(ReviewInputs),
    /// Print a local MCP configuration with validated, absolute paths.
    McpConfig {
        #[command(flatten)]
        inputs: ReviewInputs,
        #[arg(long, value_enum, default_value_t = ConfigFormat::Json)]
        format: ConfigFormat,
    },
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum ConfigFormat {
    Json,
    Toml,
}

#[derive(Args, Default)]
struct Inputs {
    /// Private JSON profile with pinned QC and H90 captures.
    #[arg(long,conflicts_with_all=["qc","h90","sysex","hid","demo","slot","before_qc","before_h90","midi_log"])]
    profile: Option<PathBuf>,
    /// QC capture folder, diagnostic JSON or raw CorOS 4.1 BinaryPreset (.pb).
    #[arg(long)]
    qc: Option<PathBuf>,
    /// Saved slot from a playlist capture. Defaults to the working slot's saved file.
    #[arg(long, requires = "h90")]
    slot: Option<u32>,
    /// H90 capture folder or native .pgm90 program export.
    #[arg(long)]
    h90: Option<PathBuf>,
    /// Earlier QC capture for a scene or preset check. Use --qc for the later capture.
    #[arg(long, requires_all=["before_h90","qc","h90"])]
    before_qc: Option<PathBuf>,
    /// Earlier H90 capture. Use --h90 for the later capture.
    #[arg(long, requires = "before_qc")]
    before_h90: Option<PathBuf>,
    /// Optional input-only JSON log for the interval between the two captures.
    #[arg(long, requires = "before_qc")]
    midi_log: Option<PathBuf>,
    /// Compare different QC positions and the predicted H90 selection.
    #[arg(long,requires_all=["before_qc","channel","first_pc"])]
    preset_change: bool,
    /// QC preset-load message channel for --preset-change (1 through 16).
    #[arg(long, requires = "preset_change")]
    channel: Option<u8>,
    /// Raw PC that maps to H90 slot 1 under the assumed linear mapping.
    #[arg(long, requires = "preset_change")]
    first_pc: Option<u8>,
    /// Captured H90 replies (.syx), distinct from a native program export.
    #[arg(long)]
    sysex: Option<PathBuf>,
    /// Contiguous 129-byte QC HID reports including report IDs.
    #[arg(long)]
    hid: Option<PathBuf>,
    /// Use a synthetic QC example without reading files.
    #[arg(long,conflicts_with_all=["qc","h90","sysex","hid","before_qc","before_h90","midi_log"])]
    demo: bool,
}

fn read(path: &Path) -> Result<Vec<u8>> {
    let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    ensure!(file.metadata()?.is_file(), "expected a regular file");
    let mut bytes = Vec::new();
    file.take(MAX_INPUT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= MAX_INPUT_BYTES, "input exceeds 4 MiB");
    Ok(bytes)
}

fn write_new(path: &Path, data: &[u8]) -> Result<()> {
    let mut file = File::create_new(path)
        .with_context(|| format!("creating {} without overwriting", path.display()))?;
    file.write_all(data)?;
    file.sync_all()?;
    Ok(())
}

#[derive(Args)]
struct ReviewInputs {
    #[command(flatten)]
    inputs: Inputs,
    /// Optional private reamp session. Only its offline comparison is exposed.
    #[arg(long)]
    audio: Option<PathBuf>,
}

impl ReviewInputs {
    fn load(self) -> Result<Rig> {
        let Some(folder) = self.audio else {
            return self.inputs.load();
        };
        let report = audio::load(&folder)?;
        let inputs = self.inputs;
        if !inputs.demo
            && inputs.profile.is_none()
            && inputs.qc.is_none()
            && inputs.h90.is_none()
            && inputs.sysex.is_none()
            && inputs.hid.is_none()
        {
            return Ok(Rig::audio_only(report));
        }
        let mut rig = inputs.load()?;
        rig.audio = Some(Box::new(report));
        Ok(rig)
    }

    fn config(self, format: ConfigFormat, profiles: profiles::Selection) -> Result<String> {
        let mut args = profiles.config_args()?;
        args.push("mcp".to_owned());
        let inputs = &self.inputs;
        if inputs.demo {
            args.push("--demo".to_owned());
        }
        if inputs.preset_change {
            args.extend([
                "--preset-change".into(),
                "--channel".into(),
                inputs.channel.context("missing MIDI channel")?.to_string(),
                "--first-pc".into(),
                inputs.first_pc.context("missing first PC")?.to_string(),
            ]);
        }
        if let Some(slot) = inputs.slot {
            args.extend(["--slot".to_owned(), slot.to_string()]);
        }
        for (flag, path) in [
            ("--profile", &inputs.profile),
            ("--qc", &inputs.qc),
            ("--h90", &inputs.h90),
            ("--before-qc", &inputs.before_qc),
            ("--before-h90", &inputs.before_h90),
            ("--midi-log", &inputs.midi_log),
            ("--sysex", &inputs.sysex),
            ("--hid", &inputs.hid),
            ("--audio", &self.audio),
        ] {
            if let Some(path) = path {
                let absolute = std::path::absolute(path)?;
                args.push(flag.to_owned());
                args.push(
                    absolute
                        .to_str()
                        .context("MCP paths must be UTF-8")?
                        .to_owned(),
                );
            }
        }
        // Fail with the same diagnostic as the eventual server before printing
        // a configuration. No shell invocation or changes to client settings.
        self.load()?;
        Inputs::render_config(args, format)
    }
}

impl Inputs {
    fn render_config(args: Vec<String>, format: ConfigFormat) -> Result<String> {
        let exe = std::env::current_exe()?;
        let command = exe.to_str().context("MCP command must be UTF-8")?;
        match format {
            ConfigFormat::Json => Ok(serde_json::to_string_pretty(&serde_json::json!({
                "mcpServers": {"rigzen": {"command":command,"args":args}}
            }))?),
            ConfigFormat::Toml => {
                // A JSON string or string array also works as a single-line
                // TOML value after escaping DEL, which TOML prohibits.
                Ok(format!(
                    "[mcp_servers.rigzen]\ncommand = {}\nargs = {}",
                    serde_json::to_string(command)?,
                    serde_json::to_string(&args)?
                )
                .replace('\u{7f}', "\\u007f"))
            }
        }
    }

    fn load(self) -> Result<Rig> {
        if self.demo {
            return Ok(Rig::demo());
        }
        if let Some(path) = &self.profile {
            return profile::load(path);
        }
        let qc_dir = self.qc.as_deref().is_some_and(Path::is_dir);
        let h90_dir = self.h90.as_deref().is_some_and(Path::is_dir);
        ensure!(
            self.slot.is_none() || h90_dir,
            "--slot requires an H90 playlist folder"
        );
        if let (Some(before_qc), Some(before_h90)) = (&self.before_qc, &self.before_h90) {
            ensure!(
                qc_dir
                    && h90_dir
                    && self.sysex.is_none()
                    && self.hid.is_none()
                    && self.slot.is_none(),
                "scene or preset check requires four capture folders and no slot override or loose exports"
            );
            let prior = archive::checked(before_qc)?.qc()?;
            let pedal = archive::checked(before_h90)?.h90(None)?;
            let qc = archive::checked(self.qc.as_deref().context("missing QC capture")?)?.qc()?;
            let h90 =
                archive::checked(self.h90.as_deref().context("missing H90 capture")?)?.h90(None)?;
            let log = self.midi_log.as_deref().map(read).transpose()?;
            return if self.preset_change {
                Rig::preset_check(
                    prior,
                    pedal,
                    qc,
                    h90,
                    log.as_deref(),
                    self.channel.context("missing MIDI channel")?,
                    self.first_pc.context("missing first PC")?,
                )
            } else {
                Rig::scene_check(prior, pedal, qc, h90, log.as_deref())
            };
        }
        if qc_dir || h90_dir {
            ensure!(
                self.sysex.is_none()
                    && self.hid.is_none()
                    && (self.qc.is_none() || qc_dir)
                    && (self.h90.is_none() || h90_dir),
                "capture folders cannot be combined with loose files"
            );
            let qc = self
                .qc
                .iter()
                .map(|p| archive::checked(p)?.qc())
                .collect::<Result<_>>()?;
            let h90 = self
                .h90
                .map(|p| archive::checked(&p)?.h90(self.slot))
                .transpose()?;
            return Rig::from_captures(qc, h90, None);
        }
        let qc = self.qc.as_deref().map(read).transpose()?;
        let h90 = self.h90.as_deref().map(read).transpose()?;
        let sysex = self.sysex.as_deref().map(read).transpose()?;
        let hid = self.hid.as_deref().map(read).transpose()?;
        Rig::from_files(
            qc.as_deref(),
            h90.as_deref(),
            sysex.as_deref(),
            hid.as_deref(),
        )
    }
}

fn show_copy(result: &rigzen_core::capture::CopyCheck) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(result)?);
    ensure!(
        result.working_copy_observed,
        "copy unconfirmed, unchanged source observed. Do not retry automatically"
    );
    Ok(())
}

#[derive(Args)]
struct QcEdit {
    recipe: PathBuf,
    /// Clean working capture of the copy, also used for an inverse preview.
    #[arg(long)]
    qc: PathBuf,
    /// Original native copy run and its reviewed ID.
    #[arg(long)]
    copy: PathBuf,
    #[arg(long)]
    copy_id: String,
    /// Earlier verified edit run, once per preceding control in recipe order.
    #[arg(long)]
    prior: Vec<PathBuf>,
    /// Preview the inverse of a verified edit run. Requires its own edit ID to execute.
    #[arg(long)]
    undo: Option<PathBuf>,
    /// Later matching readback when the edit run lacks an after capture.
    #[arg(long, requires = "undo")]
    undo_after: Option<PathBuf>,
    /// Send one unsaved change. Keep all controls still and mute monitoring.
    #[arg(long,requires_all=["edit_id","out"])]
    execute: bool,
    #[arg(long, requires = "execute")]
    edit_id: Option<String>,
    /// New private run folder for the backup, intent and readback.
    #[arg(long, requires = "execute")]
    out: Option<PathBuf>,
}
impl QcEdit {
    fn run(self) -> Result<()> {
        let Self {
            recipe,
            qc,
            copy,
            copy_id,
            prior,
            undo,
            undo_after,
            execute,
            edit_id,
            out,
        } = self;
        let mut plan = rigzen_core::capture::plan_qc_edit(
            &archive::member(&copy, "copy.json")
                .context("opening copy.json in the native copy run")?,
            &copy_id,
            &archive::checked(&copy.join("before"))?.qc()?,
            archive::checked(&qc)?.qc()?,
            &Recipe::parse(&read(&recipe)?)?,
        )?;
        for run in prior {
            plan = plan.advance(
                &archive::member(&run, "edit.json")?,
                &archive::checked(&run.join("before"))?.qc()?,
                &archive::checked(&run.join("after"))?.qc()?,
            )?;
        }
        if let Some(run) = undo {
            plan = plan.undo(
                &archive::member(&run, "edit.json")?,
                &archive::checked(&run.join("before"))?.qc()?,
                &archive::checked(&undo_after.unwrap_or_else(|| run.join("after")))?.qc()?,
            )?;
        }
        if execute {
            let permit = plan.authorize(edit_id.as_deref().context("missing edit ID")?)?;
            let result = live::edit(permit, out.as_deref().context("missing run folder")?)?;
            println!("{}", serde_json::to_string_pretty(&result)?);
        } else {
            println!("{}", serde_json::to_string_pretty(&plan)?);
        }

        Ok(())
    }
}

// Only the MCP server needs an async runtime. Keep command parsing and
// synchronous device operations off the runtime's stack.
#[tokio::main(flavor = "current_thread")]
async fn serve_mcp(inputs: ReviewInputs) -> Result<()> {
    mcp::serve(inputs.load()?).await
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    cli.profiles.activate(&cli.command)?;
    dispatch(cli.command, cli.profiles)
}

// CLI construction and execution have independent stack requirements in
// Windows debug builds. Release the parser's frame before dispatch.
#[inline(never)]
fn dispatch(command: Command, profiles: profiles::Selection) -> Result<()> {
    match command {
        Command::Sound(inputs) => inputs.run()?,
        Command::Profiles(inputs) => inputs.run()?,
        Command::Inventory(inputs) => inputs.run()?,
        Command::QcCatalog(action) => action.run()?,
        Command::QcMeter(action) => action.run()?,
        Command::Audio(action) => action.run()?,
        Command::Source(action) => action.run(profiles)?,
        Command::Tone(action) => action.run()?,
        Command::Models { qc, h90, capture } => {
            let target = capture.as_deref().map(archive::checked).transpose()?;
            let report = match target {
                Some(t) if t.h90_target() => {
                    anyhow::ensure!(qc.is_none(), "a QC model needs a QC capture");
                    rigzen_core::models::h90_target(&t.installation_playlist()?, h90.as_deref())?
                }
                other => {
                    let catalog = other
                        .as_ref()
                        .map(archive::Checked::qc_catalog)
                        .transpose()?;
                    rigzen_core::models::describe(qc, h90.as_deref(), catalog)?
                }
            };
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Command::Inspect(inputs) => println!("{}", serde_json::to_string_pretty(&inputs.load()?)?),
        Command::Summary(inputs) => println!(
            "{}",
            serde_json::to_string_pretty(&inputs.load()?.summary())?
        ),
        Command::Diff {
            kind,
            before,
            after,
        } => {
            let report = rigzen_core::diff::compare(&kind.load(&before)?, &kind.load(&after)?)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Command::Compare {
            from,
            to,
            qc,
            demo,
            profile,
        } => {
            let rig = Inputs {
                profile,
                qc,
                demo,
                ..Default::default()
            }
            .load()?;
            println!(
                "{}",
                serde_json::to_string_pretty(&rig.compare(&from, &to)?)?
            );
        }
        Command::QcPatch {
            qc,
            profile,
            demo,
            scene,
            out,
        } => {
            let rig = Inputs {
                qc,
                profile,
                demo,
                ..Default::default()
            }
            .load()?;
            let data = serde_json::to_string_pretty(&rig.qc_patch(scene)?)?;
            if let Some(path) = out {
                write_new(&path, data.as_bytes())?;
            } else {
                println!("{data}");
            }
        }
        Command::H90Patch {
            profile,
            h90,
            slot,
            sysex,
            out,
        } => {
            let rig = Inputs {
                profile,
                h90,
                slot,
                sysex,
                ..Default::default()
            }
            .load()?;
            let data = serde_json::to_string_pretty(&rig.h90_patch()?)?;
            if let Some(path) = out {
                write_new(&path, data.as_bytes())?;
            } else {
                println!("{data}");
            }
        }
        Command::Extract { sysex, out } => {
            let bytes = rigzen_core::h90::sysex::extract_saved(&read(&sysex)?)?;
            write_new(&out, &bytes)?;
            ensure!(read(&out)? == bytes, "extract readback mismatch");
            println!("{}", serde_json::json!({"extracted_bytes":bytes.len()}));
        }
        Command::RigSurvey(args) => println!("{}", serde_json::to_string_pretty(&args.run()?)?),
        Command::RigPrepare(args) => println!("{}", serde_json::to_string_pretty(&args.run()?)?),
        Command::RigInstall(args) => println!("{}", serde_json::to_string_pretty(&args.run()?)?),
        Command::RigObserve(args) => println!("{}", serde_json::to_string_pretty(&args.run()?)?),
        Command::RigScene(args) => args.dispatch()?,
        Command::RigAudit(args) => println!("{}", serde_json::to_string_pretty(&args.run()?)?),
        Command::H90Install(args) => println!("{}", serde_json::to_string_pretty(&args.run()?)?),
        Command::H90Select(args) => println!("{}", serde_json::to_string_pretty(&args.run()?)?),
        Command::H90Library(args) => println!("{}", serde_json::to_string_pretty(&args.run()?)?),
        Command::H90LibraryAudit(args) => {
            println!("{}", serde_json::to_string_pretty(&args.run()?)?)
        }
        Command::H90LibraryCreate(args) => {
            println!("{}", serde_json::to_string_pretty(&args.run()?)?)
        }
        Command::H90LibraryEdit(args) => {
            println!("{}", serde_json::to_string_pretty(&args.run()?)?)
        }
        Command::H90Live(args) => args.dispatch()?,
        Command::H90LiveSave(args) => println!("{}", serde_json::to_string_pretty(&args.run()?)?),
        Command::H90Edit(args) => println!("{}", serde_json::to_string_pretty(&args.run()?)?),
        Command::H90WorkingCheck {
            before,
            after,
            require_edit,
        } => {
            ensure!(
                before.canonicalize()? != after.canonicalize()?,
                "use two different H90 capture folders"
            );
            let prior = archive::checked(&before)?.working_observation()?;
            let later = archive::checked(&after)?.working_observation()?;
            println!(
                "{}",
                serde_json::to_string_pretty(&prior.compare(&later, require_edit)?)?
            );
        }
        Command::H90RecallCheck {
            events,
            after,
            slot,
        } => {
            let target = source::install::playlist_capture(&after)?;
            let report = target.check_recall_events(
                slot,
                &archive::member(&after, "snapshot.syx")?,
                &read(&events)?,
            )?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Command::H90Init(args) => println!("{}", serde_json::to_string_pretty(&args.run()?)?),
        Command::H90Create(args) => println!("{}", serde_json::to_string_pretty(&args.run()?)?),
        Command::Devices => println!("{}", serde_json::to_string_pretty(&live::devices()?)?),
        Command::Monitor {
            list,
            input,
            seconds,
            out,
        } => {
            if list {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&live::monitor(None, 0)?)?
                );
            } else {
                let name = input.context("missing input")?;
                let path = out.context("missing log file")?;
                ensure!(
                    !name.trim().is_empty()
                        && !path.try_exists()?
                        && path
                            .parent()
                            .is_some_and(|p| p.as_os_str().is_empty() || p.is_dir()),
                    "use an exact MIDI input name and a new file in an existing directory"
                );
                let log = live::monitor(Some(&name), seconds.unwrap_or(10))?;
                let bytes = serde_json::to_vec_pretty(&log)?;
                let checked = rigzen_core::monitor::Log::parse(&bytes)?;
                write_new(&path, &bytes)?;
                ensure!(read(&path)? == bytes, "MIDI log readback mismatch");
                println!(
                    "{}",
                    serde_json::json!({"pc_and_cc_events":checked.len(),"source_verified":false})
                );
            }
        }
        Command::Read {
            device,
            out,
            playlist,
            target,
            vacant_position,
            post_create_position,
        } => {
            let report = if let Some(position) = post_create_position {
                ensure!(
                    matches!(device, Device::Qc),
                    "post-create diagnostics require read qc"
                );
                live::read_created(position, out.as_deref().context("missing output folder")?)?
            } else {
                live::read(device, out.as_deref(), playlist, target, vacant_position)?
            };
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Command::Profile(options) => {
            println!("{}", serde_json::to_string_pretty(&options.save()?)?)
        }
        Command::Verify { folder } => println!(
            "{}",
            serde_json::to_string_pretty(&archive::verify(&folder)?)?
        ),
        Command::Recipe {
            inputs,
            block,
            scene,
            out,
        } => {
            let yaml = Recipe::focused(&inputs.load()?, block.as_deref(), scene)?.yaml()?;
            if let Some(path) = out {
                write_new(&path, yaml.as_bytes())?;
            } else {
                print!("{yaml}");
            }
        }
        Command::QcSelect(args) => args.run()?,
        Command::QcDiscard(args) => args.run()?,
        Command::QcBuild(args) => args.run()?,
        Command::QcTrial(args) => args.run()?,
        Command::QcStudy(args) => args.run()?,
        Command::QcPorts(args) => args.run()?,
        Command::QcOnLoad(args) => args.run()?,
        Command::QcFinish(args) => args.run()?,
        Command::QcInstall(args) => args.run()?,
        Command::QcEdit(args) => args.run()?,
        Command::QcEditCheck {
            folder,
            edit_id,
            after,
        } => {
            let result = rigzen_core::capture::check_edit(
                &archive::member(&folder, "edit.json")?,
                &edit_id,
                &archive::checked(&folder.join("before"))?.qc()?,
                &archive::checked(&after.unwrap_or_else(|| folder.join("after")))?.qc()?,
            )?;
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Command::QcCopy {
            qc,
            profile,
            check,
            destination,
            name,
            execute,
            copy_id,
            out,
        } => {
            let source = Inputs {
                qc,
                profile,
                ..Inputs::default()
            }
            .load()?;
            let plan = source.plan_qc_copy(&archive::checked(&check)?.qc()?, destination, &name)?;
            if execute {
                let permit = plan.authorize(copy_id.as_deref().context("missing copy ID")?)?;
                let folder = out.as_deref().context("missing backup folder")?;
                let result=live::copy(permit,folder).context("QC copy incomplete. Do not resend. Inspect the run folder and use qc-copy-check with a fresh observation if delivery is uncertain")?;
                show_copy(&result)?;
            } else {
                println!("{}", serde_json::to_string_pretty(&plan)?);
                ensure!(!plan.blocked(), "QC copy blocked");
            }
        }
        Command::QcCopyCheck {
            folder,
            copy_id,
            after,
        } => {
            let record = archive::member(&folder, "copy.json")?;
            let before = archive::checked(&folder.join("before"))?.qc()?;
            let later = archive::checked(&after.unwrap_or_else(|| folder.join("after")))?.qc()?;
            show_copy(&rigzen_core::capture::check_copy(
                &record, &copy_id, &before, &later,
            )?)?;
        }
        Command::QcReloadCheck {
            before,
            away,
            after,
        } => {
            let result = archive::checked(&before)?.qc()?.reload_check(
                &archive::checked(&away)?.qc()?,
                &archive::checked(&after)?.qc()?,
            )?;
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Command::QcPreflight {
            recipe,
            inputs,
            plan_id,
            check,
            destination,
            name,
        } => {
            let recipe = Recipe::parse(&read(&recipe)?)?;
            let result = inputs.load()?.qc_preflight(
                &recipe,
                &plan_id,
                &archive::checked(&check)?.qc()?,
                destination,
                &name,
            )?;
            println!("{}", serde_json::to_string_pretty(&result)?);
            ensure!(result.blockers.is_empty(), "QC preflight blocked");
        }
        Command::Plan { recipe, inputs } => {
            let plan = Recipe::parse(&read(&recipe)?)?.plan(&inputs.load()?)?;
            println!("{}", serde_json::to_string_pretty(&plan)?);
            ensure!(
                plan.conflicts == 0,
                "recipe conflicts with observed settings"
            );
        }
        Command::Stage {
            recipe,
            inputs,
            plan_id,
            out,
        } => {
            let bundle = Recipe::parse(&read(&recipe)?)?.stage(&inputs.load()?, &plan_id)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&stage::save(bundle, &plan_id, &out)?)?
            );
        }
        Command::VerifyStage { folder, plan_id } => {
            println!(
                "{}",
                serde_json::to_string_pretty(&stage::verify(&folder, &plan_id)?)?
            );
        }
        Command::Recover {
            folder,
            plan_id,
            out,
        } => {
            println!(
                "{}",
                serde_json::to_string_pretty(&stage::recover(&folder, &plan_id, &out)?)?
            );
        }
        Command::Render {
            recipe,
            h90,
            plan_id,
            out,
        } => {
            let data = Recipe::parse(&read(&recipe)?)?.render_h90(&read(&h90)?, &plan_id)?;
            write_new(&out, &data)?;
            ensure!(read(&out)? == data, "render readback mismatch");
            println!(
                "{}",
                serde_json::json!({"file_bytes":data.len(),"sha256":rigzen_core::digest(&data)})
            );
        }
        Command::Links {
            profile,
            qc,
            sysex,
            channel,
            first_pc,
        } => {
            if let Some(path) = profile {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&profile::load(&path)?.links(None, None)?)?
                );
                return Ok(());
            }
            let sysex = sysex.context("missing --sysex")?;
            let channel = channel.context("missing --channel")?;
            let first_pc = first_pc.context("missing --first-pc")?;
            ensure!(qc.len() <= 256, "at most 256 QC snapshots");
            let playlist = rigzen_core::h90::sysex::inspect(&read(&sysex)?)?
                .playlist
                .context("expected an H90 playlist reply")?;
            let presets = qc
                .iter()
                .map(|file| rigzen_core::qc::parse(&read(file)?))
                .collect::<Result<Vec<_>>>()?;
            println!(
                "{}",
                serde_json::to_string_pretty(&rigzen_core::links::analyze(
                    &presets, &playlist, channel, first_pc
                )?)?
            );
        }
        Command::McpConfig { inputs, format } => println!("{}", inputs.config(format, profiles)?),
        Command::Mcp(inputs) => serve_mcp(inputs)?,
    }
    Ok(())
}
