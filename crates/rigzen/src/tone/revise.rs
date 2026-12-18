//! One declarative edit without a capture, live connection or file write.
use super::*;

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
    /// Number, boolean, H90 choice name, or a QC factory microphone JSON object.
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
    /// Return only the revised YAML.
    #[arg(long)]
    yaml: bool,
}

impl Adjustment {
    pub(super) fn run(self) -> Result<()> {
        let bytes = read(&self.file)?;
        let value = serde_json::from_str(&self.value).unwrap_or(Value::String(self.value));
        let (mut report, yaml) = if h90::Patch::recognizes(&bytes) {
            ensure!(
                self.scene.is_none() && self.capture.is_none() && self.mic_map.is_none(),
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
            let revised = Tone::parse_with_mics(&bytes, &mics)?.revise_with_mics(
                &self.at,
                &self.control,
                self.scene,
                value,
                &mics,
            )?;
            (
                revised.check_against(catalog(self.capture)?.as_deref())?,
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
