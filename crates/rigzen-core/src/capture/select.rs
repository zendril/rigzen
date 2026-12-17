//! One reviewed change of position within a local user setlist. No file
//! operation, automatic return or implicit promotion of an unsaved buffer.
use super::{
    Qc,
    guard::{endpoint, ordered},
};
use crate::{
    digest,
    qc::{source::install::blank_review, wire::VacantGrid},
};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Serialize)]
struct Review {
    operation: &'static str,
    before_manifest: String,
    check_manifest: String,
    source: u32,
    source_name: String,
    source_scene: char,
    source_working_sha256: String,
    setlist_name: String,
    position: u8,
    expected_name: Option<String>,
    vacant: bool,
    can_trigger_preset_midi: bool,
    sends_save: bool,
    sends_grid_edit: bool,
}

#[derive(Serialize)]
pub struct SelectionPlan {
    selection_id: String,
    review: Review,
    #[serde(skip)]
    check: Qc,
}

pub struct SelectionPermit(SelectionPlan);

fn common_targets(a: &Qc, b: &Qc, same: bool) -> Result<()> {
    ordered(&a.state, &b.state, same)?;
    let previous = a
        .target
        .as_ref()
        .context("selection requires two QC --target captures")?;
    let next = b
        .target
        .as_ref()
        .context("selection requires two QC --target captures")?;
    ensure!(
        previous.listing == next.listing && a.state.directory == b.state.directory,
        "QC directory changed"
    );
    ensure!(
        previous.catalog.compare(&next.catalog).compatible,
        "QC catalog comparison failed"
    );
    Ok(())
}

fn pair(a: &Qc, b: &Qc, same: bool) -> Result<()> {
    common_targets(a, b, same)?;
    if same {
        let from = endpoint(&a.state)?;
        let now = endpoint(&b.state)?;
        ensure!(
            !from.dirty && !now.dirty,
            "selection could discard unsaved changes"
        );
        ensure!(
            from.position == now.position
                && from.active_scene == now.active_scene
                && a.state.name == b.state.name
                && a.working_grid()? == b.working_grid()?,
            "selected QC position, scene or working grid changed"
        );
    }
    Ok(())
}

fn destination(q: &Qc, position: u8, expected_name: Option<&str>) -> Result<()> {
    let slot = &q
        .state
        .directory
        .as_ref()
        .context("missing QC directory")?
        .slots[usize::from(position)];
    ensure!(
        endpoint(&q.state)?.position != u32::from(position),
        "already on requested position"
    );
    let binding = q.state.binding.as_ref().context("missing QC binding")?;
    ensure!(
        binding.records.len() == 256,
        "incomplete directory evidence"
    );
    match expected_name {
        Some(name) => ensure!(
            !name.trim().is_empty()
                && name == slot.name
                && slot.has_key
                && !slot.is_readonly
                && !slot.has_cloud_id,
            "expected an occupied local position with that exact name"
        ),
        None => ensure!(
            slot.unmarked() && binding.blank_records.contains(&u32::from(position)),
            "destination is not a verified blank directory record"
        ),
    }
    Ok(())
}

impl Qc {
    pub(crate) fn tone_dependencies(
        &self,
        models: &std::collections::BTreeSet<u32>,
    ) -> Result<Vec<u32>> {
        let target = self.target.as_ref().context("missing tone target")?;
        let mut dependencies = vec![];
        for key in models {
            let view = target.catalog.discover(Some(*key))?;
            let model = &view["models"][0];
            ensure!(
                model["id"] == *key && model["status"] == "checked_declarations",
                "QC catalog lacks the reviewed model or control declarations for {key}"
            );
            if model["has_plugin_dependency"] == true {
                dependencies.push(*key);
            }
        }
        Ok(dependencies)
    }

    /// Same clean selection, full directory, catalog and native filename
    /// checks as installation, before any insertion defaults exist.
    pub(crate) fn tone_destination(
        self,
        check: Self,
        destination: u8,
        name: &str,
        id: &str,
        models: &std::collections::BTreeSet<u32>,
    ) -> Result<(SelectionPlan, Value)> {
        let plan = self.plan_selection(check, destination, None)?;
        let anchor = &plan.check;
        anchor.clean_local_position()?;
        let target = anchor.target.as_ref().context("missing tone target")?;
        crate::qc::wire::check_keys(&target.listing, name)?;
        ensure!(!super::unsafe_native_name(name), "unsafe QC filename");
        let dependencies = anchor.tone_dependencies(models)?;
        let qc = crate::Rig::from_captures(vec![self], None, None)?;
        let guard = qc.destination_check(anchor, destination.into(), name, id)?;
        ensure!(
            guard.blockers.is_empty(),
            "QC tone start blocked: {:?}",
            guard.blockers
        );
        Ok((plan, json!(dependencies)))
    }

    // Apply exactly the same blank-slot and baseline rules as selection,
    // without minting a selection ID or assuming factory grid contents.
    pub(crate) fn survey_positions(&self, check: &Qc) -> Result<Value> {
        pair(self, check, true)?;
        let (via, name, scene) = check.clean_local_position()?;
        let directory = check
            .state
            .directory
            .as_ref()
            .context("missing QC directory")?;
        let mut vacant = vec![];
        let mut ambiguous = vec![];
        let mut protected = vec![];
        for position in 0..=u8::MAX {
            let slot = &directory.slots[position as usize];
            if destination(self, position, None).is_ok()
                && destination(check, position, None).is_ok()
            {
                vacant.push(position);
            } else if slot.unmarked() {
                ambiguous.push(position);
            } else {
                protected.push(position);
            }
        }
        Ok(
            json!({"before_sha256":self.fingerprint,"check_sha256":check.fingerprint,
            "position":via,"name":name,"scene":scene,"setlist":directory.name,
            "blank_records":vacant,"protected":protected,"unresolved_unmarked":ambiguous,
            "matching_directory_records":256,"vacant_grid_contents_verified":false}),
        )
    }

    /// Bound an observation to a recorded host read interval.
    pub fn check_read_window(&self, start_us: u64, end_us: u64) -> Result<()> {
        let instant = self
            .state
            .binding
            .as_ref()
            .context("missing QC read timestamp")?
            .observed_us;
        ensure!(
            start_us > 0 && start_us < end_us && (start_us..=end_us).contains(&instant),
            "QC capture falls outside its recorded interval"
        );
        Ok(())
    }

    pub(crate) fn observation_id(&self) -> &str {
        &self.fingerprint
    }

    pub(crate) fn scene_successor(&self, later: &Qc, desired: char) -> Result<Value> {
        let (position, name, from) = self.clean_local_position()?;
        let (after, title, active) = later.clean_local_position()?;
        common_targets(self, later, true)?;
        ensure!(
            position == after
                && name == title
                && active == desired
                && self.working_grid()? == later.working_grid()?,
            "wrong QC position, scene, title or changed working grid"
        );
        Ok(
            json!({"position":position,"from_scene":from,"active_scene":active,
            "earlier_capture_sha256":self.fingerprint,"later_capture_sha256":later.fingerprint,
            "working_sha256":self.grid_sha256,"dirty":false,"unchanged_directory_records":256}),
        )
    }

    pub(crate) fn require_named_transition(&self, next: &Qc, position: u8) -> Result<()> {
        pair(self, next, false)?;
        ensure!(
            next.clean_local_position()?.0 == position,
            "unexpected intermediate QC position"
        );
        Ok(())
    }

    /// None requires a demonstrably blank record. A saved target needs
    /// the exact reviewed title. Neither mode can clear a dirty source.
    pub fn plan_selection(
        &self,
        check: Self,
        position: u8,
        name: Option<&str>,
    ) -> Result<SelectionPlan> {
        pair(self, &check, true)?;
        destination(self, position, name)?;
        destination(&check, position, name)?;
        let source = endpoint(&check.state)?;
        let review = Review {
            operation: "qc_setlist_position_v1",
            before_manifest: self.fingerprint.clone(),
            check_manifest: check.fingerprint.clone(),
            source: source.position,
            source_name: check.state.name.clone(),
            source_scene: source.active_scene,
            source_working_sha256: check.grid_sha256.clone(),
            setlist_name: check
                .state
                .directory
                .as_ref()
                .context("missing directory")?
                .name
                .clone(),
            position,
            expected_name: name.map(str::to_owned),
            vacant: name.is_none(),
            can_trigger_preset_midi: true,
            sends_save: false,
            sends_grid_edit: false,
        };
        Ok(SelectionPlan {
            selection_id: digest(&serde_json::to_vec(&review)?),
            review,
            check,
        })
    }
}

impl SelectionPlan {
    pub(crate) fn require_start(&self, from: &Qc, position: u8) -> Result<()> {
        ensure!(
            self.review.vacant
                && self.review.position == position
                && self.check.fingerprint == from.fingerprint,
            "selection differs from the reviewed starting position or destination"
        );
        Ok(())
    }
    /// For a destination already bound to an authorized composite operation.
    pub(crate) fn into_reviewed(self) -> SelectionPermit {
        SelectionPermit(self)
    }

    pub fn authorize(self, id: &str) -> Result<SelectionPermit> {
        ensure!(
            self.selection_id == id,
            "selection ID mismatch, preview the exact inputs again"
        );
        Ok(SelectionPermit(self))
    }
}

impl SelectionPermit {
    pub fn record(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec_pretty(&self.0)?)
    }
    pub fn vacant(&self) -> bool {
        self.0.review.vacant
    }
    pub(crate) fn position(&self) -> u8 {
        self.0.review.position
    }
    pub(crate) fn require_source(&self, source: &Qc) -> Result<()> {
        pair(&self.0.check, source, true)?;
        destination(
            source,
            self.position(),
            self.0.review.expected_name.as_deref(),
        )
    }
    fn result(&self, observed: Value) -> Value {
        json!({"selection_id":self.0.selection_id,"position":self.position(),
            "position_verified":true,"all_directory_records_unchanged":256,
            "observed":observed,"save_sent":false,"grid_edit_sent":false,
            "saved_bytes_verified":false,"automatic_retry":false,"edit_authorized":false})
    }
    /// Compare actual observations. These comparisons cannot establish who
    /// selected the new position or prove delivery of a particular message.
    pub fn verify_vacant(&self, source: &Qc, after: &VacantGrid) -> Result<Value> {
        ensure!(self.vacant(), "expected a saved target");
        self.require_source(source)?;
        let observed = source.check_vacant(after, self.position())?;
        Ok(self.result(blank_review(after, observed)))
    }
    pub fn verify_named(&self, source: &Qc, after: &Qc) -> Result<Value> {
        let name = self
            .0
            .review
            .expected_name
            .as_deref()
            .context("expected a vacant target")?;
        self.require_source(source)?;
        pair(source, after, false)?;
        let at = endpoint(&after.state)?;
        ensure!(
            at.position == u32::from(self.position()) && after.state.name == name,
            "QC did not load the reviewed target"
        );
        Ok(self.result(
            json!({"name":name,"active_scene":at.active_scene,"dirty":at.dirty,
            "working_sha256":after.grid_sha256}),
        ))
    }
}
