//! A single unsaved scalar edit, bound to a verified native copy. Archived
//! JSON supports reconciliation only. A permit always requires replanning.
use super::{Qc, check_copy, guard::endpoint};
use crate::{Rig, digest, qc::edit::gain, recipe::Recipe, stage::Device};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Review {
    copy_id: String,
    plan_id: String,
    undo_of: Option<String>,
    checked_us: u64,
    identity_sha256: String,
    position: u32,
    name: String,
    scene: char,
    address: String,
    row: u32,
    column: u32,
    from_db: f64,
    to_db: f64,
    from_native: f32,
    to_native: f32,
    before_sha256: String,
    after_sha256: String,
}

#[derive(Serialize, Clone)]
pub struct EditPlan {
    pub edit_id: String,
    review: Review,
}

pub struct EditPermit(Review);

#[derive(Serialize)]
pub struct EditCheck {
    pub position: u32,
    pub scene: char,
    pub address: String,
    pub dirty: bool,
    pub working_bytes_match: bool,
    pub unchanged_records: usize,
    pub saved_bytes_verified: bool,
    pub retry_allowed: bool,
}

fn identity(q: &Qc) -> Result<(u64, String)> {
    let b = q.state.binding.as_ref().context("missing QC identity")?;
    ensure!(
        b.records.len() == 256 && !q.state.protected,
        "missing directory evidence or protected QC preset"
    );
    Ok((
        b.observed_us,
        digest(&serde_json::to_vec(&(
            &b.device,
            &b.setlist,
            &b.preset,
            &b.directory,
            &b.records,
            &q.state.directory,
        ))?),
    ))
}

pub fn plan_qc_edit(
    record: &[u8],
    copy_id: &str,
    source: &Qc,
    baseline: Qc,
    recipe: &Recipe,
) -> Result<EditPlan> {
    let copy = check_copy(record, copy_id, source, &baseline)?;
    ensure!(copy.working_copy_observed, "select the verified QC copy");
    let state = endpoint(&baseline.state)?;
    let (checked_us, identity_sha256) = identity(&baseline)?;
    let section = recipe.qc.as_ref().context("expected a QC recipe")?;
    ensure!(
        recipe.h90.is_none() && section.controls.len() == 1,
        "provide exactly one QC control"
    );
    let setting = &section.controls[0];
    ensure!(
        setting.scene == Some(state.active_scene)
            && setting.model == Some(16005)
            && setting.control == "LEVEL"
            && setting.unit == "dB",
        "only the active scene's Gain LEVEL is supported"
    );
    let rig = Rig::from_captures(vec![baseline], None, None)?;
    let plan = recipe.plan(&rig)?;
    let mut staged = recipe.stage(&rig, &plan.plan_id)?;
    let pair = staged.files.remove(&Device::Qc).context("no QC change")?;
    let (row, column, from) = gain(&pair.original, &setting.address)?;
    let (_, _, to) = gain(&pair.candidate, &setting.address)?;
    let i = state.active_scene as usize - 'A' as usize;
    ensure!(
        from[i] != to[i] && (0..8).all(|s| s == i || from[s] == to[s]),
        "expected a single scene change"
    );
    EditPlan::new(Review {
        copy_id: copy_id.into(),
        plan_id: plan.plan_id,
        undo_of: None,
        checked_us,
        identity_sha256,
        position: state.position,
        name: section.name.clone(),
        scene: state.active_scene,
        address: setting.address.clone(),
        row,
        column,
        from_db: plan.differences[0].observed,
        to_db: setting.value,
        from_native: from[i],
        to_native: to[i],
        before_sha256: digest(&pair.original),
        after_sha256: digest(&pair.candidate),
    })
}

impl EditPlan {
    fn new(review: Review) -> Result<Self> {
        Ok(Self {
            edit_id: digest(&serde_json::to_vec(&review)?),
            review,
        })
    }
    /// Recompute the forward plan first, then require a matching, verified
    /// journal. The inverse has its own ID and requires the exact dirty grid.
    pub fn undo(self, record: &[u8], before: &Qc, after: &Qc) -> Result<Self> {
        let mut r = self.review;
        ensure!(
            r.undo_of.is_none() && serde_json::to_vec(&r)? == record,
            "expected the original QC edit record"
        );
        r.assess(before, after)?;
        r.checked_us = identity(after)?.0;
        r.undo_of = Some(digest(record));
        std::mem::swap(&mut r.before_sha256, &mut r.after_sha256);
        std::mem::swap(&mut r.from_native, &mut r.to_native);
        std::mem::swap(&mut r.from_db, &mut r.to_db);
        Self::new(r)
    }
    pub fn authorize(self, id: &str) -> Result<EditPermit> {
        ensure!(
            digest(&serde_json::to_vec(&self.review)?) == id,
            "edit ID mismatch, review the QC edit again"
        );
        Ok(EditPermit(self.review))
    }
}

impl Review {
    fn require_before(&self, q: &Qc) -> Result<u64> {
        let (observed, identity) = identity(q)?;
        let state = endpoint(&q.state)?;
        ensure!(
            observed > self.checked_us
                && identity == self.identity_sha256
                && state.position == self.position
                && state.active_scene == self.scene
                && q.state.name == self.name
                && state.dirty == self.undo_of.is_some()
                && q.grid_sha256 == self.before_sha256,
            "QC selection, directory, dirty flag or working grid differs from review, or capture is stale"
        );
        Ok(observed)
    }
    fn assess(&self, before: &Qc, after: &Qc) -> Result<EditCheck> {
        let start = self.require_before(before)?;
        let (observed, identity) = identity(after)?;
        let state = endpoint(&after.state)?;
        ensure!(
            observed > start
                && identity == self.identity_sha256
                && state.position == self.position
                && state.active_scene == self.scene
                && after.state.name == self.name,
            "QC identity, selection, directory or observation order changed"
        );
        // The candidate has already passed the independent decoder. Exact
        // bytes cover all eight values, MIDI, routing and unrecognized fields.
        ensure!(
            after.grid_sha256 == self.after_sha256,
            "QC readback differs from the reviewed working grid"
        );
        ensure!(
            state.dirty || self.undo_of.is_some(),
            "QC did not report an unsaved change"
        );
        Ok(EditCheck {
            position: self.position,
            scene: self.scene,
            address: self.address.clone(),
            dirty: state.dirty,
            working_bytes_match: true,
            unchanged_records: 256,
            saved_bytes_verified: false,
            retry_allowed: false,
        })
    }
}

impl EditPermit {
    pub fn record(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&self.0)?)
    }
    pub(crate) fn scalar(&self, before: &Qc) -> Result<(u32, u32, f32)> {
        self.0.require_before(before)?;
        Ok((self.0.row, self.0.column, self.0.to_native))
    }
    pub(crate) fn assess(&self, before: &Qc, after: &Qc) -> Result<EditCheck> {
        self.0.assess(before, after)
    }
}

pub fn check_edit(record: &[u8], id: &str, before: &Qc, after: &Qc) -> Result<EditCheck> {
    crate::check_size(record)?;
    ensure!(
        digest(record) == id,
        "edit record does not match the reviewed ID"
    );
    serde_json::from_slice::<Review>(record)?.assess(before, after)
}
