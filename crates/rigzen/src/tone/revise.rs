//! Revise a document or simulate a player adjusting a working control.
use super::*;

#[derive(Args)]
pub struct Turn {
    /// An applied QC or H90 simulation only.
    #[arg(long)]
    session: PathBuf,
    /// Existing QC block or lane (R1C2, R1.output) or H90 effect A or B.
    #[arg(long)]
    at: String,
    /// Exact control name, including units.
    #[arg(long)]
    control: String,
    /// Display number, boolean or H90 choice label.
    #[arg(long, allow_negative_numbers = true)]
    value: String,
    /// For a control already assigned to scenes.
    #[arg(long)]
    scene: Option<char>,
}

impl Turn {
    pub(super) fn run(self) -> Result<Value> {
        let dir = &self.session;
        let value = Change::literal(self.value)?;
        if h90::simulation::exists(dir)? {
            ensure!(self.scene.is_none(), "an H90 control has no scene");
            let side = self.at.parse::<char>().context("use A or B for H90")?;
            return h90::simulation::turn(dir, side, &self.control, value);
        }
        let (mut qc, count) = simulation(dir, None)?;
        let before = qc.snapshot()?;
        let status = qc.simulate_turn(&self.at, &self.control, self.scene, value)?;
        record_simulation(dir, None, count, before, qc.snapshot()?)?;
        Ok(status)
    }
}

#[derive(Args)]
pub struct Adjustment {
    /// An existing rigzen.tone or rigzen.h90 YAML or JSON document.
    file: PathBuf,
    /// QC block, lane or scenes. H90 side (A or B), program, a.settings, b.settings, a.assignments or b.assignments.
    #[arg(long, required_unless_present = "changes")]
    at: Option<String>,
    /// Exact name from tone models. At scenes, use label or copy with a source letter as the value. H90 also accepts the parameter key.
    #[arg(long, required_unless_present = "changes")]
    control: Option<String>,
    /// Display number, boolean, choice label, microphone choice, QC asset list or H90 assignment object.
    #[arg(long,allow_negative_numbers=true,required_unless_present_any=["inherit","changes"])]
    value: Option<String>,
    /// Restore the original insertion value for an explicit QC override.
    #[arg(long, conflicts_with = "value")]
    inherit: bool,
    /// QC scene A through H. For label and copy this is the destination.
    #[arg(long)]
    scene: Option<char>,
    /// Inline YAML or JSON list of changes with at, control, value and optional scene.
    #[arg(long,conflicts_with_all=["at","control","value","scene","inherit"])]
    changes: Option<String>,
    /// Optional reviewed QC microphone map.
    #[arg(long)]
    mic_map: Option<PathBuf>,
    /// Optional QC declaration checks against an archived target.
    #[arg(long)]
    capture: Option<PathBuf>,
    /// Check a QC catalog definition offline, including scene labels and copies.
    #[arg(long, conflicts_with_all = ["capture", "mic_map"])]
    catalog: Option<PathBuf>,
    /// Resolve capture and IR names against the private QC library for this catalog.
    #[arg(long, requires = "catalog")]
    library: Option<PathBuf>,
    /// Verify private model or microphone trials against this catalog.
    #[arg(long, requires = "catalog")]
    evidence: Vec<PathBuf>,
    /// Return only the revised YAML.
    #[arg(long)]
    yaml: bool,
}

impl Adjustment {
    pub(super) fn run(self) -> Result<()> {
        let bytes = read(&self.file)?;
        let changes = if let Some(list) = self.changes {
            Change::parse_list(list.as_bytes())?
        } else {
            vec![Change {
                at: self.at.context("missing --at")?,
                control: self.control.context("missing --control")?,
                value: if self.inherit {
                    serde_json::json!({"inherit":true})
                } else {
                    Change::literal(self.value.context("missing --value")?)?
                },
                scene: self.scene,
            }]
        };
        let (mut report, yaml) = if h90::Patch::recognizes(&bytes) {
            ensure!(
                !self.inherit
                    && self.capture.is_none()
                    && self.mic_map.is_none()
                    && self.catalog.is_none(),
                "QC options and --inherit do not apply to H90 adjustments"
            );
            let revised = h90::Patch::parse(&bytes)?.revise_many(&changes)?;
            (revised.check()?, revised.yaml()?)
        } else {
            let mics = microphones(self.mic_map.as_deref())?;
            let book = verified_snapshot(
                self.catalog.as_deref(),
                self.library.as_deref(),
                self.evidence,
            )?;
            let revised = Recipe::parse(&bytes, &mics, book.as_ref())?.revise(
                &changes,
                &mics,
                book.as_ref(),
            )?;
            (
                revised.check(catalog(self.capture)?.as_deref())?,
                revised.yaml()?,
            )
        };
        if self.yaml {
            print!("{yaml}");
        } else {
            report["yaml"] = yaml.into();
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Ok(())
    }
}
