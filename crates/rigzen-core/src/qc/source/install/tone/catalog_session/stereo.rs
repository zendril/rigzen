//! An opt-in, working-only revision. The two native selector tables
//! represent one shared value. Neither is exposed as a numeric address.
use super::super::Document;
use super::*;
use crate::qc::wire::catalog_structure::stereo as native;

pub(in crate::qc::source::install::tone) const AT: &str = "R3.combined_splitter";
pub(super) const ID: u32 = 10004;
pub(super) const KEY: &str = "STEREO";

pub(in crate::qc) fn scope(verified: bool) -> Value {
    json!({
        "at":AT,"id":ID,"control":KEY,"choices":["Normal","Split"],"shared":true,
        "scenes":false,"requires_complete_parallel_stereo_trial":true,
        "same_unit_trial_loaded":verified,"requires_routing_approval":true,
        "requires_explicit_normal_start":true,"working_only":true,"device_write_allowed":false,
        "parallel":{"split":native::SPAN.0,"merge":native::SPAN.1},
        "active_cells":native::CELLS,"required_model":native::MODEL,
        "required_mirror":{"at":"R3.splitter","model":10002,"index":1,"scenes":8}
    })
}

pub(in crate::qc::source::install::tone) fn validate(doc: &Document) -> Result<()> {
    let controls = &doc.lanes[AT];
    ensure!(
        controls.len() == 1
            && matches!(
                controls.get(KEY).and_then(Value::as_str),
                Some("Normal" | "Split")
            ),
        "use one shared {AT} {KEY} label, Normal or Split"
    );
    ensure!(
        doc.parallel.map(|p| (p.split, p.merge)) == Some(native::SPAN)
            && doc.parallel_r1.is_none()
            && doc
                .blocks
                .keys()
                .all(|at| at.starts_with("R1C") || native::CELLS.contains(&at.as_str()))
            && doc.blocks.values().all(|b| b.sidechain.is_none())
            && native::CELLS.iter().all(|&at| doc
                .blocks
                .get(at)
                .is_some_and(|b| b.id == native::MODEL
                    && b.bypass.as_ref().is_none_or(|v| v == false)
                    && b.controls.values().all(|v| !v.is_object())))
            && doc
                .lanes
                .values()
                .all(|lane| lane.values().all(|v| !v.is_object())),
        "QC stereo requires the measured parallel split, active unassigned test blocks and no sidechains"
    );
    Ok(())
}

pub(super) fn require_fixed_route(old: &Draft, next: &Draft) -> Result<()> {
    ensure!(
        !old.doc.lanes.contains_key(AT) && !next.doc.lanes.contains_key(AT),
        "keep the same QC models and route throughout a stereo session"
    );
    Ok(())
}

pub(super) fn bind(draft: &Draft, catalog: &Catalog, settings: &mut Settings) -> Result<()> {
    if let Some(lane) = draft.doc.lanes.get(AT) {
        validate(&draft.doc)?;
        ensure!(
            catalog.stereo_verified(),
            "QC stereo needs a complete --parallel --structure stereo reversal on this QC"
        );
        settings.insert(
            (Slot::STEREO, Key::Stereo),
            Raw::Stereo(lane[KEY] == "Split"),
        );
    }
    Ok(())
}

impl Binding {
    pub(super) fn stereo(&self) -> bool {
        self.draft.doc.lanes.contains_key(AT)
    }

    fn stereo_layout(&self, bytes: &[u8]) -> Result<routing::Layout> {
        ensure!(
            self.stereo() && self.routes(bytes, Some(self))?.is_empty(),
            "unapproved QC stereo route"
        );
        self.check_branches(bytes, false)?;
        routing::Layout::of(self).context("missing QC stereo layout")
    }

    pub(super) fn inspect_stereo(
        &self,
        bytes: &[u8],
        insertion: bool,
        values: &mut Settings,
    ) -> Result<()> {
        if self.stereo() {
            let layout = self.stereo_layout(bytes)?;
            let split = native::working_state(routing::Layout::scope(Some(&layout), &[]), bytes)?;
            ensure!(
                !insertion || !split,
                "QC stereo session must start in Normal"
            );
            values.insert((Slot::STEREO, Key::Stereo), Raw::Stereo(split));
        }
        Ok(())
    }

    pub(super) fn project_stereo(&self, bytes: &[u8], split: bool) -> Result<Vec<u8>> {
        let layout = self.stereo_layout(bytes)?;
        native::working_projection(routing::Layout::scope(Some(&layout), &[]), bytes, split)
    }

    pub(super) fn stereo_packet(&self, id: u64, split: bool) -> Result<(u16, Vec<u8>)> {
        ensure!(
            self.stereo() && self.draft.doc.lanes[AT][KEY] == label(split),
            "QC stereo target differs from the approved definition"
        );
        native::encode(id, split)
    }
}

pub(super) fn label(split: bool) -> &'static str {
    if split { "Split" } else { "Normal" }
}
