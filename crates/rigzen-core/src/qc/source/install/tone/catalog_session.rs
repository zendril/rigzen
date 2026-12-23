//! One connected QC grid with a known empty return position.
//! Creation and revisions have separate approvals. A session can be
//! reconstructed only by checking every original native readback.
use super::{
    Address, Draft, Operation, action::Action, blank_review, catalog_mic, setting_key, sparse,
};
use crate::{
    digest,
    qc::{
        AssetLibrary, Catalog, SCENES,
        assets::Selection,
        source::repository::{Repository, SessionControls, Trial},
        wire::{self, VacantGrid, catalog_compare as compare},
    },
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeMap;

mod binding;
mod changes;
mod coupled;
mod extension;
mod lanes;
mod microphones;
mod modes;
mod permit;
mod rehearsal;
mod reopen;
mod routing;
pub(in crate::qc) use lanes::scope as mixer_scope;
pub(in crate::qc) use sidechain::qualification::trial_scope as sidechain_trial_scope;
use sidechain::require_no_sidechain;
pub(in crate::qc) use sidechain::scope as sidechain_scope;
pub(super) use sidechain::{Selector as SidechainSelector, candidate as sidechain_candidate};
mod scenes;
mod sidechain;
pub use sidechain::qualification::{QualifiedSidechain, SidechainTrial};
pub(super) mod stereo;
pub(in crate::qc) use stereo::discovery as stereo_scope;
mod start;
#[cfg(test)]
mod tests;
use binding::{Binding, Purpose, Slot};
use changes::{Addressed, Delta, Key, Raw, Settings, Step};
pub use extension::Extension;
pub use permit::Permit;
use permit::Phase;
pub use rehearsal::rehearse;
pub use reopen::{Reopened, ReopenedUpdate, SavedTone};
use start::fingerprint;
pub use start::{SelectionPermit, Start};
pub(in crate::qc) use start::{blank, confirm, successor};

pub struct Placement {
    baseline: VacantGrid,
    phase: Phase,
}

struct History {
    // Reconstructed only from a verified extension. The next structural
    // change supersedes this value even if the final shape looks similar.
    last_structure: Option<&'static str>,
    baseline: VacantGrid,
    defaults: Settings,
    start_id: String,
    revision: u32,
}

pub struct Session {
    history: History,
    bound: Binding,
    current: VacantGrid,
    actual: Settings,
    pending: Value,
    manual_revision: Option<Value>,
}

pub struct Update {
    history: History,
    phase: Phase,
    result: Settings,
}

impl Placement {
    pub fn review(&self) -> &Value {
        &self.phase.review
    }

    pub fn authorize(self, id: &str) -> Result<Permit> {
        self.phase.authorize(id)
    }

    pub fn verify(
        self,
        record: &[u8],
        receipt: &[u8],
        read: impl FnMut(usize) -> Result<VacantGrid>,
        independent: VacantGrid,
    ) -> Result<Session> {
        let phase = self
            .phase
            .verified(Some((record, receipt)), read, independent)?;
        let defaults = phase.bound.inspect(phase.current.working_grid(), true)?;
        let history = History {
            last_structure: None,
            baseline: self.baseline,
            defaults: defaults.clone(),
            revision: 0,
            start_id: phase.review["start_id"]
                .as_str()
                .context("missing catalog start ID")?
                .to_owned(),
        };
        Ok(Session {
            history,
            bound: phase.bound,
            current: phase.current,
            actual: defaults,
            pending: json!([]),
            manual_revision: None,
        })
    }
}

impl Session {
    pub fn position(&self) -> u8 {
        self.current.position()
    }
    pub fn baseline(&self) -> &VacantGrid {
        &self.history.baseline
    }
    pub fn current(&self) -> &VacantGrid {
        &self.current
    }
    pub fn library(&self) -> Option<&AssetLibrary> {
        self.bound.library.as_ref()
    }

    pub fn status(&self) -> Result<Value> {
        let draft = &self.bound.draft;
        let mut result = json!({"format":"rigzen.tone.catalog.session","version":1,"mode":"qc_catalog",
            "name":draft.doc.name,"position":self.position(),"start_id":self.history.start_id,
            "revision":self.history.revision,"definition":draft.doc,"definition_id":draft.id()?,
            "working_sha256":digest(self.current.working_grid()),"observation_sha256":fingerprint(&self.current)?,
            "active_scene":self.current.scene(),"saved":false,"h90_required":false,
            "insertion_defaults":self.bound.describe(&self.history.defaults),
            "working":self.bound.describe(&self.actual),"pending_manual_changes":self.pending,
            "library_sha256":draft.library,"catalog_sha256":draft.doc.catalog_sha256,
            "audio_verified":false,"initial_settings_verified":self.history.revision>0});
        if let Some(proposal) = &self.manual_revision {
            result["manual_revision"] = proposal.clone();
        }
        if draft.doc.routed() {
            draft.describe_route(&mut result)?;
        }
        sidechain::status(draft, self.current.working_grid(), &mut result)?;
        self.bound.pin_mic_scope(&mut result)?;
        if self.bound.stereo() {
            result["stereo"] = stereo::scope(true);
        }
        Ok(result)
    }

    /// A preview can be repeated on exactly the same grid in a new USB
    /// session. The build ID separately binds the fresh observation.
    fn delta(
        &self,
        next: &Binding,
        observed: &VacantGrid,
        catalog: Option<&Catalog>,
    ) -> Result<Delta> {
        let defaults = &self.history.defaults;
        let old = if self.history.revision == 0 {
            defaults.clone()
        } else {
            self.bound.requested(defaults)
        };
        let actual = Delta::observed(
            &self.bound,
            &self.actual,
            self.current.working_grid(),
            observed.working_grid(),
        )?;
        let delta = Delta::new(
            &old,
            &actual,
            defaults,
            next,
            observed.working_grid(),
            catalog,
        )?;
        self.review_delta(delta, observed)
    }

    fn review_delta(&self, mut delta: Delta, observed: &VacantGrid) -> Result<Delta> {
        let r = &mut delta.review;
        r["phase"] = if delta.steps.is_empty() {
            "inspect".into()
        } else {
            "settings".into()
        };
        r["revision"] = json!(
            self.history
                .revision
                .checked_add(1)
                .context("too many catalog revisions")?
        );
        r["previous_definition_id"] = json!(self.bound.draft.id()?);
        r["destination"] = json!(self.position());
        r["position"] = json!(self.position());
        r["start_id"] = json!(self.history.start_id);
        r["working_changed_since_last_revision"] =
            json!(self.current.working_grid() != observed.working_grid());
        r["preview_id"] = digest(&serde_json::to_vec(r)?).into();
        Ok(delta)
    }

    fn next(&self, draft: &Draft, catalog: &Catalog) -> Result<Binding> {
        ensure!(
            self.history.revision > 0,
            "verify initial catalog tone settings first"
        );
        catalog.check_trial_device(self.current.device())?;
        self.bound.continuation(draft, catalog, Purpose::Working)
    }

    pub fn initial(self) -> Result<Update> {
        ensure!(
            self.history.revision == 0,
            "initial catalog tone settings already verified"
        );
        let delta = self.delta(&self.bound, &self.current, None)?;
        Update::new(self.history, self.bound, self.current, delta)
    }

    pub fn preview_cached(&self, draft: &Draft, catalog: &Catalog) -> Result<Value> {
        let mut review = if self.needs_extension(draft) {
            self.plan_extension(draft, catalog, &self.current)?.0
        } else {
            let next = self.next(draft, catalog)?;
            self.delta(&next, &self.current, Some(catalog))?.review
        };
        review["mode"] = "last_verified_qc_catalog".into();
        review["device_access"] = false.into();
        Ok(review)
    }

    pub fn preview(self, draft: &Draft, catalog: &Catalog, observed: VacantGrid) -> Result<Update> {
        let next = self.next(draft, catalog)?;
        successor(&self.current, &observed, self.position(), true)?;
        let delta = self.delta(&next, &observed, Some(catalog))?;
        Update::new(self.history, next, observed, delta)
    }

    /// Saving and leaving a dirty trial are separate guarded operations.
    /// Both need an independently verified, reconciled definition.
    pub fn into_save(
        self,
        draft: &Draft,
    ) -> Result<(VacantGrid, VacantGrid, Value, Option<AssetLibrary>)> {
        let route = self.bound.saved_route(self.current.working_grid())?;
        let (original, current, mut state, library) = self.into_discard(draft)?;
        if let Some(route) = route {
            state["checked_route"] = route;
        }
        Ok((original, current, state, library))
    }

    fn require_applied(&self) -> Result<()> {
        ensure!(
            self.history.revision > 0
                && self.pending == json!([])
                && self.actual == self.bound.requested(&self.history.defaults)
                && self.actual == self.bound.inspect(self.current.working_grid(), false)?,
            "apply the exact catalog definition and resolve all manual settings first"
        );
        Ok(())
    }

    pub fn resolve_sound(&self, expected: &str) -> Result<super::Resolution> {
        self.require_applied()?;
        super::Resolution::catalog(
            "catalog_working",
            &self.bound.draft,
            expected,
            self.current.working_grid(),
        )
    }

    pub(in crate::qc) fn into_discard(
        self,
        draft: &Draft,
    ) -> Result<(VacantGrid, VacantGrid, Value, Option<AssetLibrary>)> {
        ensure!(
            self.bound.draft.id()? == draft.id()? && draft.library == self.bound.draft.library,
            "apply the exact catalog definition and resolve all manual settings first"
        );
        self.require_applied()?;
        let status = self.status()?;
        Ok((
            self.history.baseline,
            self.current,
            status,
            self.bound.library,
        ))
    }
}

impl Update {
    fn new(
        mut history: History,
        bound: Binding,
        current: VacantGrid,
        delta: Delta,
    ) -> Result<Self> {
        history.revision = history
            .revision
            .checked_add(1)
            .context("too many catalog revisions")?;
        let phase = Phase::new(delta.review, bound, current, delta.steps)?;
        Ok(Self {
            history,
            phase,
            result: delta.result,
        })
    }
    pub fn review(&self) -> &Value {
        &self.phase.review
    }
    pub fn observed(&self) -> &VacantGrid {
        &self.phase.current
    }
    pub fn require_preview(&self, id: &str) -> Result<()> {
        ensure!(
            self.review()["preview_id"] == id && self.review()["can_apply"] == true,
            "stale or conflicted QC catalog preview. Check the current grid again"
        );
        Ok(())
    }

    pub fn require_safe_adoption(&self, cached: &Value) -> Result<()> {
        require_safe_adoption(cached, self.review())
    }
}

fn require_safe_adoption(cached: &Value, review: &Value) -> Result<()> {
    ensure!(
        cached["definition_id"] == review["definition_id"],
        "different QC revisions"
    );
    if cached["can_apply"] == true
        && cached["request_count"] == 0
        && cached["pending_manual_changes"] == json!([])
        && cached["manual_changes"]
            .as_array()
            .is_some_and(|m| !m.is_empty())
    {
        ensure!(
            review["can_apply"] == true
                && review["request_count"] == 0
                && review["pending_manual_changes"] == json!([]),
            "manual QC settings changed after the adoption preview. Review again"
        );
    }
    Ok(())
}
impl Update {
    pub fn authorize(self, id: &str) -> Result<Permit> {
        self.phase.authorize(id)
    }

    pub fn verify(
        self,
        record: Option<(&[u8], &[u8])>,
        read: impl FnMut(usize) -> Result<VacantGrid>,
        independent: VacantGrid,
    ) -> Result<Session> {
        let phase = self.phase.verified(record, read, independent)?;
        ensure!(
            phase.review["expected_working_sha256"] == digest(phase.current.working_grid())
                && self.result == phase.bound.inspect(phase.current.working_grid(), false)?,
            "QC catalog tone does not match the approved working result"
        );
        Ok(Session {
            history: self.history,
            bound: phase.bound,
            current: phase.current,
            actual: self.result,
            pending: phase.review["pending_manual_changes"].clone(),
            manual_revision: phase.review.get("manual_revision").cloned(),
        })
    }
}
