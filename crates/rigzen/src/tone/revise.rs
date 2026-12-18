//! Revise a document or simulate a player adjusting a working control.
use super::*;

fn literal(value: String) -> Value {
    serde_json::from_str(&value).unwrap_or(Value::String(value))
}

#[derive(Args)]
pub struct Turn {
    /// An applied QC simulation only.
    #[arg(long)]
    session: PathBuf,
    /// Existing QC block or lane, such as R1C2.
    #[arg(long)]
    at: String,
    /// Exact control name, including units.
    #[arg(long)]
    control: String,
    /// Number or boolean in display units.
    #[arg(long, allow_negative_numbers = true)]
    value: String,
    /// For a control already assigned to scenes.
    #[arg(long)]
    scene: Option<char>,
}

impl Turn {
    pub(super) fn run(self) -> Result<Value> {
        let dir = &self.session;
        let (mut qc, count) = simulation(dir, None)?;
        let before = qc.snapshot()?;
        let status = qc.simulate_turn(&self.at, &self.control, self.scene, literal(self.value))?;
        record_simulation(dir, None, count, before, qc.snapshot()?)?;
        Ok(status)
    }
}

#[derive(Args)]
pub struct Adjustment {
    /// An existing rigzen.tone or rigzen.h90 YAML or JSON document.
    file: PathBuf,
    /// QC block or lane (R1C2, R1.output), or H90 effect side (A or B).
    #[arg(long)]
    at: String,
    /// Exact name from tone models. H90 also accepts the parameter key.
    #[arg(long)]
    control: String,
    /// Number, boolean, exact choice label, or a QC factory microphone JSON object.
    #[arg(long, allow_negative_numbers = true)]
    value: String,
    /// For a scene-specific QC control only.
    #[arg(long)]
    scene: Option<char>,
    /// Optional reviewed QC microphone map.
    #[arg(long)]
    mic_map: Option<PathBuf>,
    /// Optional QC declaration checks against an archived target.
    #[arg(long)]
    capture: Option<PathBuf>,
    /// Use the original QC catalog for an offline draft.
    #[arg(long, conflicts_with_all = ["capture", "mic_map"])]
    catalog: Option<PathBuf>,
    /// Return only the revised YAML.
    #[arg(long)]
    yaml: bool,
}

impl Adjustment {
    pub(super) fn run(self) -> Result<()> {
        let bytes = read(&self.file)?;
        let value = literal(self.value);
        let (mut report, yaml) = if h90::Patch::recognizes(&bytes) {
            ensure!(
                self.scene.is_none()
                    && self.capture.is_none()
                    && self.mic_map.is_none()
                    && self.catalog.is_none(),
                "H90 adjustments take only a side, control and value"
            );
            let side = self
                .at
                .parse::<char>()
                .context("use --at A or --at B for H90")?;
            let revised = h90::Patch::parse(&bytes)?.revise(side, &self.control, value)?;
            (revised.check()?, revised.yaml()?)
        } else {
            let mics = microphones(self.mic_map.as_deref())?;
            let book = snapshot(self.catalog.as_deref())?;
            let revised = Recipe::parse(&bytes, &mics, book.as_ref())?.revise(
                &self.at,
                &self.control,
                self.scene,
                value,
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
