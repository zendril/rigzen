//! Reopen independent, complete save and recall archives. This path cannot
//! create a review, claim a delivery, select a program or contact a device.
use super::*;
use rigzen_core::inventory::Builder;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RecordedSave {
    source: PathBuf,
    selection: PathBuf,
    history: Vec<PathBuf>,
    stage: PathBuf,
    saved: PathBuf,
    recalled: PathBuf,
}

impl RecordedSave {
    pub(crate) fn replay(self, root: &Path, library: &Path, builder: &mut Builder) -> Result<()> {
        let source = read(&root.join(self.source))?;
        let history: Vec<_> = self.history.into_iter().map(|p| root.join(p)).collect();
        let (session, lib) = open(&source, library, &root.join(self.selection), &history)?;
        let tone = LiveTone::parse(&source)?;
        let stage = root.join(self.stage);
        ensure!(
            stage.symlink_metadata()?.is_dir(),
            "expected a staged H90 review"
        );
        let intent: Value = serde_json::from_slice(&archive::member(&stage, "create.json")?)?;
        let name = intent["name"].as_str().context("missing saved name")?;
        let slot = serde_json::from_value(intent["slot"].clone())?;
        let review = session.prepare_save(
            &tone,
            &lib,
            name,
            slot,
            Some(archive::member(&stage, "candidate.pgm90")?),
        )?;
        create::check_files(&stage, &review)?;
        let id = review.preview()["save_id"]
            .as_str()
            .context("missing H90 save approval")?;
        let marker = create::attempt(&stage, id)?;
        let (saved, audit) = replay_save(&review, &root.join(self.saved), &marker)?;
        let parent = marker.parent().context("missing H90 review parent")?;
        let recall = root.join(self.recalled);
        let (log, selection) =
            selection_log(&recall, &selection_marker(parent, &saved.recall()?)?, slot)?;
        let reconstructed = audit["reconstructed_from_observations"] == true
            || selection["reconstructed_from_observations"] == true;
        builder.add_h90_save(&saved, &lib, &recorded(&recall, log)?, reconstructed)
    }
}
