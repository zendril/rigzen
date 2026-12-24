//! Only complete, reconstructable definitions may cross the library boundary.
//! A compact QC input gets one synthetic placement. Subsequent revisions edit
//! that complete grid, including after a restart, without reinserting models.
use super::*;
use crate::{h90, qc, source::Source, tone};
use h90::tone::PortableProgram;

pub(super) type Doc = Arc<Document>;

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum Origin {
    Independent,
    QcSimulation {
        synthetic_defaults: bool,
        placement: Value,
        insertions: Value,
    },
    ResolvedDraft,
    ResolvedProgram {
        inherited: BTreeMap<String, Value>,
    },
}

pub(super) struct Document {
    pub sound: SoundDefinition,
    pub fields: Value,
}

impl Document {
    pub fn prepare(key: &Key, bytes: &[u8]) -> Result<(Doc, Origin)> {
        let sound = SoundDefinition::parse(key.as_str(), bytes)?;
        match &sound.configuration {
            Configuration::QcOverrides(_) => {
                let tone = tone::Tone::parse(bytes)?;
                let mut receiver = tone::Simulation::default();
                let mut plan = receiver.apply(&tone, None)?;
                let resolution = receiver.resolve_sound(&tone.id()?)?;
                let yaml = resolution.yaml.context("cannot reconstruct this draft independently. Resolve the QC working session first")?;
                let resolved = Self::canonical(key, yaml.as_bytes())?;
                Ok((
                    resolved,
                    Origin::QcSimulation {
                        synthetic_defaults: true,
                        placement: plan["placement"].take(),
                        insertions: plan["insertions"].take(),
                    },
                ))
            }
            Configuration::H90Overrides { .. } => {
                let result = h90::tone::resolve_program(bytes, None, false)?;
                Ok((
                    Self::canonical(key, &serde_json::to_vec(&result["definition"])?)?,
                    Origin::ResolvedDraft,
                ))
            }
            Configuration::Resolved(config) if sound.target == Target::H90 => {
                let program =
                    PortableProgram::from_source(config.h90.as_ref().context("missing program")?)?;
                Ok((
                    Self::program(key, &program)?,
                    Origin::ResolvedProgram {
                        inherited: sound.inherited,
                    },
                ))
            }
            _ => Ok((Self::checked(sound)?, Origin::Independent)),
        }
    }

    pub fn canonical(key: &Key, bytes: &[u8]) -> Result<Doc> {
        Self::checked(SoundDefinition::parse(key.as_str(), bytes)?)
    }

    fn checked(sound: SoundDefinition) -> Result<Doc> {
        ensure!(
            sound.target != Target::Paired,
            "use a single QC or H90 sound. Keep paired mappings in the collection"
        );
        let built = sound.rebuild()?;
        let fields = match &sound.configuration {
            Configuration::Resolved(_) if sound.target == Target::Qc => {
                // Compare decoded native positions in display units. Two
                // inputs that round to the same position are one setting.
                let qc = qc::source::Definition::read(&built.files["qc-offline.pb"])?;
                serde_json::to_value(qc::source::author::Preset::take(qc)?)?
            }
            Configuration::H90Program(program) => {
                let mut data = serde_json::to_value(program)?;
                data.as_object_mut()
                    .context("missing H90 fields")?
                    .remove("settings_sha256");
                data
            }
            _ => anyhow::bail!("expected an independent QC grid or H90 program"),
        };
        Ok(Arc::new(Self { sound, fields }))
    }

    fn program(key: &Key, program: &PortableProgram) -> Result<Doc> {
        // The independent reader compares JSON numbers exactly. Expand native
        // f32 fields into the same JSON value representation used at export.
        Self::canonical(key, &serde_json::to_vec(&serde_json::to_value(program)?)?)
    }

    pub fn adjust(self: &Arc<Self>, key: &Key, edits: &[Adjustment]) -> Result<Doc> {
        ensure!((1..=128).contains(&edits.len()), "supply 1 to 128 changes");
        let candidate = match &self.sound.configuration {
            Configuration::Resolved(config) => {
                let qc = config.qc.as_ref().context("expected QC")?.adjusted(edits)?;
                let source = Source::from_qc(qc)?;
                Self::canonical(key, &source.json()?)?
            }
            Configuration::H90Program(program) => Self::program(key, &program.revised(edits)?)?,
            _ => anyhow::bail!("unresolved sound"),
        };
        if self.same(&candidate) {
            return Ok(self.clone());
        }
        ensure!(self.fields != candidate.fields, "unexplained native change");
        Ok(candidate)
    }

    pub fn same(&self, other: &Self) -> bool {
        self.sound.reconstruction.native_sha256 == other.sound.reconstruction.native_sha256
    }

    pub fn encode(&self, format: Format) -> Result<Vec<u8>> {
        let bytes = match &self.sound.configuration {
            Configuration::Resolved(config) => {
                let source = Source::from_sound(config, None)?;
                match format {
                    Format::Yaml => source.yaml()?.into_bytes(),
                    Format::Json => source.json()?,
                }
            }
            Configuration::H90Program(p) => match format {
                Format::Yaml => serde_saphyr::to_string(&serde_json::to_value(p)?)?.into_bytes(),
                Format::Json => serde_json::to_vec_pretty(&serde_json::to_value(p)?)?,
            },
            _ => anyhow::bail!("incomplete definition"),
        };
        let check = Self::canonical(&Key(self.sound.logical_id.0.clone()), &bytes)?;
        ensure!(
            self.same(&check) && self.sound.revision == check.sound.revision,
            "definition changed during serialization"
        );
        Ok(bytes)
    }
}

// Paths refer to the human control projection. Missing fields and changes
// of scope (for example a scalar becoming a scene table) are single edits.
#[derive(Serialize)]
pub(super) struct Change {
    pub from: Value,
    pub to: Value,
}
pub(super) type Changes = BTreeMap<String, Change>;

pub(super) fn diff(old: &Value, new: &Value) -> Changes {
    fn visit(path: &str, old: &Value, new: &Value, rows: &mut Changes) {
        if old == new {
            return;
        }
        if let (Some(a), Some(b)) = (old.as_object(), new.as_object()) {
            for key in a
                .keys()
                .chain(b.keys())
                .collect::<std::collections::BTreeSet<_>>()
            {
                visit(
                    &format!("{path}/{}", super::super::path_key(key)),
                    &old[key],
                    &new[key],
                    rows,
                );
            }
        } else if let (Some(a), Some(b)) = (old.as_array(), new.as_array())
            && a.len() == b.len()
        {
            for (i, (left, right)) in a.iter().zip(b).enumerate() {
                visit(&format!("{path}/{i}"), left, right, rows);
            }
        } else {
            rows.insert(
                path.to_owned(),
                Change {
                    from: old.clone(),
                    to: new.clone(),
                },
            );
        }
    }
    let mut rows = BTreeMap::new();
    visit("", old, new, &mut rows);
    rows
}
