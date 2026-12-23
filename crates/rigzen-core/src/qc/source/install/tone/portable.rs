//! Accept the latest verified working values, independently of device SAVE.
//! No public constructor from a capture, draft, status JSON or operation log.
use super::*;
use crate::{
    sound::{Inputs, Reconstruction, Status},
    source::Source,
};

#[derive(Serialize)]
pub struct Resolution {
    format: &'static str,
    version: u8,
    origin: &'static str,
    definition_id: String,
    pub reconstruction: Reconstruction,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub yaml: Option<String>,
    device_access: bool,
    device_writes: u32,
    saved_on_device: bool,
    audio_verified: bool,
}

impl Resolution {
    fn new(origin: &'static str, id: String, expected: &str) -> Result<Self> {
        ensure!(id == expected, "accept the exact applied QC definition");
        Ok(Self {
            format: "rigzen.tone.resolution",
            version: 1,
            origin,
            definition_id: id,
            reconstruction: Reconstruction::empty(),
            yaml: None,
            device_access: false,
            device_writes: 0,
            saved_on_device: false,
            audio_verified: false,
        })
    }

    fn dependencies(&mut self, doc: &Document) {
        for (at, block) in &doc.blocks {
            for (i, name) in block.assets.iter().enumerate() {
                self.reconstruction.require(
                    Status::RequiresAssets,
                    format!("/blocks/{at}/assets/{i}"),
                    format!("Match {name:?} in a fresh target inventory. Local file selectors cannot travel with a sound."),
                );
            }
        }
    }

    // Diagnose the failed conversion without printing opaque strings or
    // native data. The source compiler remains the authority on support.
    fn inspect(&mut self, grid: &preset::Preset) {
        for (r, row) in grid.chains.iter().enumerate() {
            for (c, model) in row.models.iter().enumerate().filter(|(_, b)| b.hash != 0) {
                self.inspect_model(&format!("/qc/blocks/R{}C{}", r + 1, c + 1), model);
            }
            for (role, models) in [
                ("input", &row.input_control),
                ("output", &row.output_control),
                ("splitter", &row.splitter),
                ("combined_splitter", &row.combined_splitter),
                ("mixer", &row.mixer),
            ] {
                for model in models {
                    self.inspect_model(&format!("/qc/rows/{r}/{role}"), model);
                }
            }
        }
        for model in &grid.tempo_program_data {
            self.inspect_model("/qc/tempo_program", model);
        }
    }

    fn inspect_model(&mut self, at: &str, model: &preset::Block) {
        for (i, p) in model.params.iter().enumerate() {
            let path = format!(
                "{at}/controls/{}",
                crate::sound::path_key(&setting_key(model.hash, i))
            );
            for (present, field) in [
                (p.is_led.is_some(), "is_led"),
                (!p.dynamic_steps.is_empty(), "dynamic_steps"),
                (!p.dynamic_icons.is_empty(), "dynamic_icons"),
                (!p.dynamic_metadata.is_empty(), "dynamic_metadata"),
            ] {
                if present {
                    self.reconstruction.require(
                        Status::RequiresSession,
                        &path,
                        format!(
                            "Model {} parameter {i} depends on {field} for this grid.",
                            model.hash
                        ),
                    );
                }
            }
            let values = p
                .param_values
                .iter()
                .map(|v| crate::qc::source::parameter_out(model.hash, i, v.clone()))
                .collect::<Result<Vec<_>>>();
            if values
                .and_then(|v| States::from_values(p.scene_mode, v))
                .is_err()
            {
                self.reconstruction.require(
                    Status::RequiresSession,
                    path,
                    format!(
                        "Model {} parameter {i} has no lossless independent encoding.",
                        model.hash
                    ),
                );
            }
        }
    }

    pub(in crate::qc::source::install) fn reviewed(
        origin: &'static str,
        tone: &Tone,
        expected: &str,
        bytes: &[u8],
    ) -> Result<Self> {
        Self::new(origin, tone.id()?, expected)?.working(tone.name(), bytes)
    }

    pub(super) fn catalog(
        origin: &'static str,
        draft: &Draft,
        expected: &str,
        bytes: &[u8],
    ) -> Result<Self> {
        let mut result = Self::new(origin, draft.id()?, expected)?;
        result.dependencies(&draft.doc);
        if !result.reconstruction.requirements.is_empty() {
            // In particular, never serialize the current library's file keys.
            return Ok(result);
        }
        result.working(&draft.doc.name, bytes)
    }

    fn working(mut self, name: &str, bytes: &[u8]) -> Result<Self> {
        let grid = preset::Preset::decode(bytes)?;
        ensure!(
            grid.name.is_empty() || grid.name == name,
            "QC working name changed"
        );
        // Reject lost or unrecognized fields before naming an unsaved grid.
        let compile = || -> Result<(String, String)> {
            let mut definition = decode_working(bytes)?;
            definition.name = name.to_owned();
            let hash = digest(&definition.encode()?);
            let yaml = Source::from_qc(definition)?.yaml()?;
            Ok((yaml, hash))
        };
        match compile() {
            Ok((yaml, hash)) => {
                self.reconstruction = Reconstruction::assess(yaml.as_bytes(), Inputs::default());
                if self.reconstruction.status == Status::Portable {
                    ensure!(
                        self.reconstruction.native_sha256.get("qc") == Some(&hash),
                        "QC reconstruction changed the accepted grid"
                    );
                    self.yaml = Some(yaml);
                }
            }
            Err(e) => {
                self.inspect(&grid);
                if self.reconstruction.requirements.is_empty() {
                    self.reconstruction.require(
                        Status::RequiresSession,
                        "/qc",
                        format!("Keep the protected QC session. {e:#}"),
                    );
                }
            }
        }
        Ok(self)
    }
}

impl DraftGrid {
    /// This journal contains intent only. Even a measured catalog does
    /// not attest to all untouched fields on this particular grid.
    pub fn resolve_sound(&self, expected: &str) -> Result<Resolution> {
        let draft = self.current()?;
        let mut result = Resolution::new("catalog_draft", draft.id()?, expected)?;
        result.dependencies(&draft.doc);
        for at in draft.doc.blocks.keys() {
            result.reconstruction.require(
                Status::RequiresReference, format!("/blocks/{at}"),
                "Resolve from a verified placement. The sparse catalog draft has no working readback.",
            );
        }
        Ok(result)
    }
}
