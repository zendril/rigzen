//! A single unsaved scalar edit, bound to a verified native copy. Archived
//! JSON supports reconciliation only. A permit always requires replanning.
use super::{Qc, check_copy, guard::endpoint};
use crate::{
    Rig, digest,
    qc::edit::scalars,
    recipe::{Recipe, Status},
    stage::Device,
};
use std::collections::VecDeque;

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "snake_case")]
enum Scope {
    ActiveScene,
    AllScenes,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Control {
    model: u32,
    index: u32,
    name: String,
    unit: String,
    scope: Scope,
    from: f64,
    to: f64,
    step: usize,
    total: usize,
    prior_id: Option<String>,
}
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
    // Preserve the exact serialized form and IDs of earlier Gain runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    from_db: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    to_db: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    control: Option<Control>,
    from_native: f32,
    to_native: f32,
    before_sha256: String,
    after_sha256: String,
}

#[derive(Serialize, Clone)]
pub struct EditPlan {
    pub edit_id: String,
    review: Review,
    #[serde(skip)]
    remaining: VecDeque<Review>,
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
    let device = baseline
        .state
        .binding
        .as_ref()
        .context("missing QC binding")?
        .device
        .clone();
    let section = recipe.qc.as_ref().context("expected a QC recipe")?;
    ensure!(recipe.h90.is_none(), "provide QC controls only");
    let rig = Rig::from_captures(vec![baseline], None, None)?;
    let plan = recipe.plan(&rig)?;
    let total = section.controls.len();
    ensure!(
        plan.differences.len() == total
            && plan
                .differences
                .iter()
                .all(|d| matches!(d.status, Status::Change)),
        "each QC row must be a distinct pending change without manual drift"
    );
    let mut staged = recipe.stage(&rig, &plan.plan_id)?;
    let pair = staged.files.remove(&Device::Qc).context("no QC change")?;
    let mut before_sha256 = digest(&pair.original);
    let mut steps = VecDeque::new();
    let values = scalars(&pair, &plan.differences, state.active_scene, &device)?;
    for (i, (d, v)) in plan.differences.iter().zip(values).enumerate() {
        let setting = &d.setting;
        let legacy = total == 1 && v.model == 16005;
        let control = (!legacy).then(|| Control {
            model: v.model,
            index: v.index,
            name: setting.control.clone(),
            unit: setting.unit.clone(),
            scope: if setting.scene.is_some() {
                Scope::ActiveScene
            } else {
                Scope::AllScenes
            },
            from: d.observed,
            to: setting.value,
            step: i + 1,
            total,
            prior_id: None,
        });
        steps.push_back(Review {
            copy_id: copy_id.into(),
            plan_id: plan.plan_id.clone(),
            undo_of: None,
            checked_us,
            identity_sha256: identity_sha256.clone(),
            position: state.position,
            name: section.name.clone(),
            scene: state.active_scene,
            address: setting.address.clone(),
            row: v.row,
            column: v.column,
            from_db: legacy.then_some(d.observed),
            to_db: legacy.then_some(setting.value),
            control,
            from_native: v.from,
            to_native: v.to,
            before_sha256,
            after_sha256: v.after_sha256.clone(),
        });
        before_sha256 = v.after_sha256;
    }
    let first = steps.pop_front().context("empty QC edit plan")?;
    EditPlan::new(first, steps)
}

impl EditPlan {
    fn new(review: Review, remaining: VecDeque<Review>) -> Result<Self> {
        Ok(Self {
            edit_id: digest(&serde_json::to_vec(&review)?),
            review,
            remaining,
        })
    }

    // There is no general dirty-grid bypass. Only an exact, ordered chain
    // of verified forward operations can unlock the next single scalar.
    pub fn advance(mut self, record: &[u8], before: &Qc, after: &Qc) -> Result<Self> {
        self.verify_forward(record, before, after)?;
        let mut next = self
            .remaining
            .pop_front()
            .context("no further QC control in recipe")?;
        next.checked_us = identity(after)?.0;
        next.control.as_mut().context("missing step")?.prior_id = Some(digest(record));
        Self::new(next, self.remaining)
    }

    fn verify_forward(&self, record: &[u8], before: &Qc, after: &Qc) -> Result<()> {
        ensure!(
            self.review.undo_of.is_none() && serde_json::to_vec(&self.review)? == record,
            "expected the matching forward QC edit record in recipe order"
        );
        self.review.assess(before, after)?;
        Ok(())
    }

    /// Recompute the forward plan first, then require a matching, verified
    /// journal. The inverse has its own ID and requires the exact dirty grid.
    pub fn undo(self, record: &[u8], before: &Qc, after: &Qc) -> Result<Self> {
        self.verify_forward(record, before, after)?;
        let mut r = self.review;
        r.checked_us = identity(after)?.0;
        r.undo_of = Some(digest(record));
        std::mem::swap(&mut r.before_sha256, &mut r.after_sha256);
        std::mem::swap(&mut r.from_native, &mut r.to_native);
        std::mem::swap(&mut r.from_db, &mut r.to_db);
        if let Some(control) = &mut r.control {
            std::mem::swap(&mut control.from, &mut control.to);
        }
        Self::new(r, VecDeque::new())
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
    fn has_prior(&self) -> bool {
        self.control.as_ref().is_some_and(|c| c.prior_id.is_some())
    }

    fn require_before(&self, q: &Qc) -> Result<u64> {
        let (observed, identity) = identity(q)?;
        let state = endpoint(&q.state)?;
        ensure!(
            observed > self.checked_us,
            "QC observation is older than the reviewed state"
        );
        ensure!(
            state.position == self.position,
            "QC preset mismatch (zero-based): expected {}, observed {}",
            self.position,
            state.position
        );
        ensure!(
            state.active_scene == self.scene,
            "QC scene mismatch: expected {}, observed {}",
            self.scene,
            state.active_scene
        );
        ensure!(
            identity == self.identity_sha256 && q.state.name == self.name,
            "QC device, setlist, preset identity or directory differs from review"
        );
        ensure!(
            state.dirty == (self.undo_of.is_some() || self.has_prior()),
            "QC dirty flag differs from the reviewed step"
        );
        ensure!(
            q.grid_sha256 == self.before_sha256,
            "QC working grid differs from review"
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
            state.dirty || (self.undo_of.is_some() && !self.has_prior()),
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
    pub(crate) fn scalar(&self, before: &Qc) -> Result<(u32, u32, u32, f32)> {
        self.0.require_before(before)?;
        Ok((
            self.0.row,
            self.0.column,
            self.0.control.as_ref().map_or(0, |c| c.index),
            self.0.to_native,
        ))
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
