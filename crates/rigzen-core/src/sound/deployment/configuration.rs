//! Logical sound keys belong to the versioned layout. Device identities,
//! observations and write permissions have no representation here.
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Layout {
    format: String,
    version: u8,
    devices: Devices,
    #[serde(default)]
    pub programs: BTreeMap<String, Program>,
    #[serde(default)]
    pub presets: BTreeMap<String, Preset>,
    #[serde(default)]
    collections: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    protected: Vec<Place>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Devices {
    qc: Option<Quad>,
    h90: Option<Pedal>,
}
pub(super) type Requirements = BTreeMap<String, BTreeMap<String, String>>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Quad {
    family: String,
    #[serde(default)]
    requirements: Requirements,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pedal {
    family: String,
    #[serde(default = "first_channel")]
    channel: u8,
    #[serde(default)]
    first_pc: u8,
    #[serde(default)]
    requirements: Requirements,
}
fn first_channel() -> u8 {
    1
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Program {
    pub source: String,
    pub slot: u8,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Preset {
    pub source: String,
    pub setlist: String,
    pub position: u8,
    pub on_load: Option<Recall>,
    #[serde(default)]
    pub scenes: BTreeMap<char, Scene>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Recall {
    pub h90: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Scene {
    pub h90: String,
    selection: String,
}

impl Preset {
    pub fn references(&self) -> BTreeSet<&str> {
        self.on_load
            .iter()
            .map(|r| r.h90.as_str())
            .chain(self.scenes.values().map(|s| s.h90.as_str()))
            .collect()
    }
}

fn label(s: &str) -> Result<()> {
    ensure!(
        !s.is_empty() && s.len() <= 128 && s.trim() == s && !s.chars().any(char::is_control),
        "expected a nonempty, trimmed deployment label"
    );
    Ok(())
}

/// Relative components are validated before calling any file provider.
fn path(name: &str) -> Result<()> {
    let parts = name.split('/').collect::<Vec<_>>();
    ensure!(
        parts.len() <= 8 && name.len() <= 512,
        "deployment source path too long"
    );
    let (leaf, folders) = parts.split_last().context("missing source")?;
    source::member_filename(leaf)?;
    for part in folders {
        source::member_filename(&format!("{part}.yaml"))?;
    }
    Ok(())
}

impl Place {
    pub(super) fn validate(&self) -> Result<()> {
        match self {
            Self::Qc { setlist, .. } => label(setlist)?,
            Self::H90 { slot } => ensure!((1..=99).contains(slot), "expected H90 slot 1 to 99"),
        }
        Ok(())
    }
}

impl Layout {
    pub(super) fn requirements(&self, device: Device) -> Option<&Requirements> {
        match device {
            Device::Qc => self.devices.qc.as_ref().map(|q| &q.requirements),
            Device::H90 => self.devices.h90.as_ref().map(|h| &h.requirements),
        }
    }

    pub(super) fn pedal_mapping(&self) -> Option<(u8, u8)> {
        self.devices.h90.as_ref().map(|h| (h.channel, h.first_pc))
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let layout: Self = source::change_document(bytes)?;
        ensure!(
            layout.format == "rigzen.deployment" && layout.version == 1,
            "expected rigzen.deployment v1"
        );
        ensure!(
            !layout.programs.is_empty() || !layout.presets.is_empty(),
            "empty deployment"
        );
        if let Some(q) = &layout.devices.qc {
            ensure!(q.family == "quad-cortex", "expected quad-cortex family");
        } else {
            ensure!(layout.presets.is_empty(), "declare the QC device");
        }
        if let Some(h) = &layout.devices.h90 {
            ensure!(
                h.family == "h90" && (1..=16).contains(&h.channel) && h.first_pc < 128,
                "invalid H90 family or MIDI mapping"
            );
        } else {
            ensure!(layout.programs.is_empty(), "declare the H90 device");
        }
        for device in [Device::Qc, Device::H90] {
            if let Some(settings) = layout.requirements(device) {
                coverage::validate(device, settings)?;
            }
        }
        let mut sources = BTreeSet::new();
        let mut locations = BTreeSet::new();
        let mut lists = BTreeMap::new();
        for key in layout.programs.keys().chain(layout.presets.keys()) {
            label(key)?;
            ensure!(
                !layout.programs.contains_key(key) || !layout.presets.contains_key(key),
                "ambiguous deployment key {key}"
            );
            let (file, place) = layout.entry(key);
            path(file)?;
            ensure!(
                sources.insert(file.to_ascii_lowercase()),
                "duplicate source for {key}"
            );
            place.validate()?;
            ensure!(locations.insert(place), "duplicate destination for {key}");
        }
        for (key, preset) in &layout.presets {
            let name = &preset.setlist;
            ensure!(
                lists
                    .insert(name.to_lowercase(), name)
                    .is_none_or(|old| old == name),
                "ambiguous setlist spelling"
            );
            for (scene, choice) in &preset.scenes {
                ensure!(
                    ('A'..='H').contains(scene) && choice.selection == "manual",
                    "only manual H90 selection on scenes A through H is supported"
                );
                ensure!(
                    preset.on_load.as_ref().is_none_or(|r| r.h90 != choice.h90),
                    "manual selection duplicates the on-load program"
                );
            }
            for program in preset.references() {
                ensure!(
                    layout.programs.contains_key(program),
                    "unknown H90 reference {program} in {key}"
                );
            }
            if let Some(r) = &preset.on_load {
                layout.mapping(r)?.message()?;
            }
        }
        for (name, group) in &layout.collections {
            label(name)?;
            let mut seen = BTreeSet::new();
            ensure!(
                !group.is_empty()
                    && group.iter().all(|k| seen.insert(k)
                        && (layout.programs.contains_key(k) || layout.presets.contains_key(k))),
                "empty, duplicate or unknown selection in collection {name}"
            );
        }
        let mut protected = BTreeSet::new();
        for place in &layout.protected {
            place.validate()?;
            ensure!(protected.insert(place), "repeated protected destination");
            if let Place::Qc { setlist, .. } = place {
                ensure!(
                    lists
                        .get(&setlist.to_lowercase())
                        .is_none_or(|&n| n == setlist),
                    "ambiguous protected setlist"
                );
            }
        }
        Ok(layout)
    }

    pub fn mapping(&self, reference: &Recall) -> Result<source::Load> {
        let pedal = self.devices.h90.as_ref().context("missing H90 device")?;
        Ok(source::Load {
            slot: self.programs[&reference.h90].slot,
            channel: pedal.channel,
            first_pc: pedal.first_pc,
        })
    }

    pub fn protected(&self, place: &Place) -> bool {
        self.protected.contains(place)
    }

    pub fn entry(&self, key: &str) -> (&str, Place) {
        if let Some(p) = self.programs.get(key) {
            (&p.source, Place::H90 { slot: p.slot })
        } else {
            let p = &self.presets[key];
            (
                &p.source,
                Place::Qc {
                    setlist: p.setlist.clone(),
                    position: p.position,
                },
            )
        }
    }

    /// Include each dependency once, even when a collection names it
    /// explicitly as well as through several presets.
    pub fn select(&self, scope: &Scope) -> Result<BTreeSet<String>> {
        let mut chosen = BTreeSet::new();
        for key in self.programs.keys().chain(self.presets.keys()) {
            let include = match scope {
                Scope::Rig => true,
                Scope::Device(Device::H90) => self.programs.contains_key(key),
                Scope::Device(Device::Qc) => self.presets.contains_key(key),
                Scope::Sound(want) => want == key,
                Scope::Setlist(want) => self.presets.get(key).is_some_and(|p| p.setlist == *want),
                Scope::Collection(want) => self
                    .collections
                    .get(want)
                    .context("unknown collection")?
                    .contains(key),
            };
            if include {
                chosen.insert(key.clone());
                if let Some(p) = self.presets.get(key) {
                    chosen.extend(p.references().into_iter().map(str::to_owned));
                }
            }
        }
        ensure!(!chosen.is_empty(), "empty or unknown deployment scope");
        Ok(chosen)
    }
}
