//! Reconstruct each approved probe from its private reference files.
use super::*;
use crate::{archive, rig_scene};
use rigzen_core::{
    capture::{NativeProbe, SceneMap},
    qc::sweep::Isolation,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Trial {
    qc: PathBuf,
    playlist: PathBuf,
    #[serde(default)]
    references: Vec<PathBuf>,
    map: PathBuf,
    scene: char,
    probe_input: String,
    #[serde(default)]
    footswitch: bool,
    #[serde(default)]
    xlr_disconnected: bool,
    #[serde(default)]
    headphones_off: bool,
    run: PathBuf,
}

impl Trial {
    pub(super) fn replay(self, root: &Path, builder: &mut Builder) -> Result<()> {
        ensure!(self.references.len() <= 99, "too many H90 scene references");
        let probe = NativeProbe::new(&self.probe_input, self.footswitch)?;
        let target = archive::checked(&root.join(self.qc))?.qc()?;
        let pedal = archive::checked(&root.join(self.playlist))?.installation_playlist()?;
        let references = self
            .references
            .into_iter()
            .map(|p| archive::checked(&root.join(p))?.installation_playlist())
            .collect::<Result<Vec<_>>>()?;
        let map = SceneMap::parse(&read(&root.join(self.map))?)?;
        let isolation = Isolation {
            xlr_disconnected: self.xlr_disconnected,
            headphones_off: self.headphones_off,
            h90_slot: None,
        };
        let plan = map.plan_for(
            &target,
            &pedal,
            &references,
            Some(self.scene),
            isolation,
            Some(probe),
        )?;
        let dir = root.join(self.run);
        let replay = rig_scene::native_replay(&plan, &dir)?;
        builder.add_native_scene(&replay, &archive::member(&dir, "pair.json")?)
    }
}
