//! Destination-bound evidence. Staging exports a local operation receipt
//! and a check image, never a device permit or an automatic recovery action.
use super::{Installer, Rehearsal};
use crate::{
    capture::Qc,
    digest,
    qc::source::{Definition, install},
    source::compare,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeMap;

mod history;
mod observed;
pub use observed::{ManualAnchor, ManualPhase};

/// Final saved inventory and independent working readbacks. These can
/// only add preconditions to an offline QC plan.
pub struct InstalledPrograms<'a> {
    pub saved: &'a super::Playlist,
    pub on_load: &'a super::Playlist,
    pub manual: Option<&'a super::Playlist>,
}

pub struct QcPlan {
    review: Value,
    target: Definition,
    later: Qc,
    start: Option<(u64, String)>,
    saved: Option<Box<super::Playlist>>,
    position: u8,
    files: BTreeMap<String, Vec<u8>>,
}

impl Installer {
    fn one_qc(&self) -> Result<&Definition> {
        ensure!(self.presets.len() == 1, "select exactly one QC preset");
        self.presets.values().next().context("missing QC preset")
    }

    /// Diagnose what a native working layout would still need. A file alone
    /// can never establish that the preset is safe to change.
    pub fn qc_checkpoint(&self, observed: &[u8]) -> Result<Value> {
        let expected = self.one_qc()?;
        let check = install::checkpoint(expected, observed)?;
        let mut review = check.report;
        review["format"] = "rigzen.qc-checkpoint".into();
        review["version"] = 1.into();
        review["offline_only"] = true.into();
        review["source_sha256"] = self.fingerprint.clone().into();
        review["observed"] = compare::qc_migration(expected, &check.before)?;
        if let Some(projected) = check.projected {
            let remaining = compare::qc_migration(expected, &projected)?;
            review["projected_exact_match"] = remaining["exact_match"].clone();
            review["remaining"] = remaining;
        } else {
            review["projected_exact_match"] = false.into();
        }
        self.annotate(&mut review);
        Ok(review)
    }

    pub fn qc_migration(&self, observed: &[u8]) -> Result<Value> {
        let mut report = compare::qc_migration(self.one_qc()?, observed)?;
        report["source_sha256"] = self.fingerprint.clone().into();
        self.annotate(&mut report);
        Ok(report)
    }

    pub fn qc_migration_capture(&self, observed: &Qc) -> Result<Value> {
        let mut report = self.qc_migration(observed.working_grid()?)?;
        report["evidence"] = "verified_working_grid_capture".into();
        Ok(report)
    }

    /// Inspect a previous creation or copy with a single complete pre-save
    /// record. No stage, plan ID or future write can be derived from this audit.
    pub fn qc_audit(
        &self,
        before: &Qc,
        after: &Qc,
        away: &Qc,
        recalled: &Qc,
        position: u8,
        name: Option<&str>,
    ) -> Result<Value> {
        let mut target = self.one_qc()?.clone();
        if let Some(alias) = name {
            target.name = alias.to_owned();
        }
        let mut report = observations(&target, position, before, after, away, recalled)?;
        report["format"] = "rigzen.qc-historical-audit".into();
        report["source_sha256"] = self.fingerprint.clone().into();
        self.annotate(&mut report);
        report["preflight_verified"] = false.into();
        report["rigzen_delivery_verified"] = false.into();
        Ok(report)
    }

    fn check_programs(
        &self,
        reconstructed: &Definition,
        observed: InstalledPrograms<'_>,
        reference_only: bool,
    ) -> Result<Value> {
        let key = self
            .presets
            .keys()
            .next()
            .context("missing paired QC preset")?;
        let pairing: crate::source::Pairings = serde_json::from_value(self.pairings[key].clone())
            .context("expected an H90 preset-load role")?;
        let mut roles = vec![(pairing.on_preset_load.slot, observed.on_load)];
        match (pairing.manual, observed.manual) {
            (Some(role), Some(working)) => roles.push((role.slot, working)),
            (None, None) => {}
            _ => anyhow::bail!("provide exactly one working archive per declared H90 role"),
        }
        let plan = self.h90_plan(observed.saved, &Default::default())?;
        let mut installed = if reference_only {
            plan.references(&roles)?
        } else {
            plan.installed(&roles)?
        };
        installed.report["pairings"] =
            self.exercise_pairing(key, reconstructed, &installed.programs)?;
        Ok(installed.report)
    }

    pub fn qc_plan(
        &self,
        before: Qc,
        later: Qc,
        position: u8,
        name: Option<&str>,
    ) -> Result<QcPlan> {
        self.qc_plan_with_programs(before, later, position, name, None)
    }

    pub fn qc_plan_with_programs(
        &self,
        before: Qc,
        later: Qc,
        position: u8,
        name: Option<&str>,
        programs: Option<InstalledPrograms<'_>>,
    ) -> Result<QcPlan> {
        self.qc_review(before, later, position, name, programs, false)
    }

    /// Bind preexisting H90 programs to a QC installation without making
    /// a new-import claim. The mode is included in every derived review ID.
    pub fn qc_plan_with_references(
        &self,
        before: Qc,
        later: Qc,
        position: u8,
        name: Option<&str>,
        references: InstalledPrograms<'_>,
    ) -> Result<QcPlan> {
        self.qc_review(before, later, position, name, Some(references), true)
    }

    fn qc_review(
        &self,
        before: Qc,
        later: Qc,
        position: u8,
        name: Option<&str>,
        programs: Option<InstalledPrograms<'_>>,
        reference_only: bool,
    ) -> Result<QcPlan> {
        let mut target = self.one_qc()?.clone();
        if let Some(alias) = name {
            target.name = alias.to_owned();
        }
        let product = install::assemble(&target)?;
        let mut review = json!({
            "format":"rigzen.qc-install-plan","version":1,"offline_only":true,
            "firmware":self.firmware,"hardware_ready":false,"device_write_allowed":false,
            "source_sha256":self.fingerprint,"original_name":self.one_qc()?.name,"installation_name":target.name,
            "destination":position,"source_pairings":self.pairings,
            "dependencies":target.dependencies()?,"operations_sha256":digest(&product.operations),
            "grid_sha256":digest(&product.bytes),"reconstruction":product.review,
            "hardware_blockers":install::hardware_gaps()
        });
        let saved = programs.as_ref().map(|p| Box::new(p.saved.clone()));
        if let Some(observed) = programs {
            // Read MIDI back from the output of the reconstruction.
            let compiled = Definition::read(&product.bytes)?;
            review["installed_h90"] = self.check_programs(&compiled, observed, reference_only)?;
        }
        self.annotate(&mut review);
        let binding = digest(&serde_json::to_vec(&review)?);
        let guard = before.installation_baseline(&later, position, &target, &binding)?;
        review["can_stage"] = json!(guard["blockers"] == json!([]));
        review["preflight"] = guard;
        review["plan_id"] = digest(&serde_json::to_vec(&review)?).into();
        Ok(QcPlan {
            review,
            target,
            later,
            position,
            start: None,
            saved,
            files: BTreeMap::from([
                ("qc-operations.json".into(), product.operations),
                ("qc-working-projection.pb".into(), product.bytes),
            ]),
        })
    }
}

impl QcPlan {
    /// Add checks to a valid two-archive review, never relax the original
    /// guards. A vacant directory row can contain a dirty working buffer.
    pub fn with_vacant(mut self, observed: &crate::qc::wire::VacantGrid) -> Result<Self> {
        ensure!(
            self.review.get("vacant_position").is_none()
                && self.review["can_stage"] == true
                && self.review["preflight"]["target_evidence"]["raw_directories_checked"] == true,
            "a vacant observation requires a valid two-target preflight"
        );
        let report = self.later.check_vacant(observed, self.position)?;
        let checked = install::blank_review(observed, report);
        if checked["structural_checks_passed"] != true {
            self.review["can_stage"] = false.into();
            self.review["preflight"]["blockers"]
                .as_array_mut()
                .context("invalid QC preflight")?
                .push("unverified_vacant_working_grid".into());
        }
        self.start = Some((observed.observed_us(), observed.working_title()?));
        self.review["vacant_position"] = checked;
        let map = self.review.as_object_mut().context("invalid QC review")?;
        map.remove("plan_id");
        self.review["plan_id"] = digest(&serde_json::to_vec(&self.review)?).into();
        Ok(self)
    }

    fn check_start(&self, selection: &crate::capture::SelectionPlan) -> Result<()> {
        ensure!(
            self.start.is_none()
                && self.review["can_stage"] == true
                && self.review["preflight"]["target_evidence"]["raw_directories_checked"] == true,
            "QC installation needs two clean matching target archives and a vacant destination"
        );
        selection.require_start(&self.later, self.position)?;
        Ok(())
    }

    // The saved playlist fingerprint and dependent installation ID can
    // only be known after both imports and recalls. Everything else must
    // agree with the earlier joint review byte for byte.
    fn sequence(&self, selection: &crate::capture::SelectionPlan, route: Value) -> Result<Value> {
        Ok(json!({"format":"rigzen.qc-install-sequence","version":1,
            "source_sha256":self.review["source_sha256"],
            "selection":selection,"destination":self.position,"name":self.target.name,
            "firmware":self.review["firmware"]["target"],"models":self.review["preflight"]["target_evidence"]["source_models"],
            "dependencies":self.review["dependencies"],"settings_sha256":self.review["grid_sha256"],
            "operations_sha256":self.review["operations_sha256"],"scenes":self.target.scenes,"default_scene":self.target.default_scene,
            "route":route,
            "actions":["check_playlist","select_blank","routing","models","settings","on_load","create","recall_via","return"],
            "max_creates":1,"max_preset_switches":3,"overwrite":false,"writes_h90":false,"direct_program_change":false,
            "requires_muted_monitoring":true,"can_stop_with_unsaved_changes":true,"automatic_retry":false,
            "automatic_rollback":false,"factory_defaults_checked_live":true}))
    }

    pub(super) fn proposed_sequence(
        &self,
        selection: &crate::capture::SelectionPlan,
        playlist: &super::Playlist,
        links: &Value,
        program: u8,
        via: u8,
    ) -> Result<Value> {
        self.check_start(selection)?;
        let route = install::WorkingPlan::proposed_route(
            &self.target,
            &self.later,
            &self.review,
            playlist,
            links,
            program,
            via,
        )?;
        self.sequence(selection, route)
    }

    /// Review every persistent effect up front. Device defaults still have
    /// to be read before deriving each exact volatile change.
    pub fn installation_sequence(
        &self,
        selection: &crate::capture::SelectionPlan,
        program: u8,
        via: u8,
    ) -> Result<Value> {
        self.check_start(selection)?;
        let route = install::WorkingPlan::installation_route(
            &self.target,
            &self.later,
            &self.review,
            self.saved
                .as_deref()
                .context("missing installed H90 evidence")?,
            program,
            via,
        )?;
        let mut review = self.sequence(selection, route)?;
        review["installation_plan_id"] = self.review["plan_id"].clone();
        review["h90_reference"] = self.review["installed_h90"]["final_target_sha256"].clone();
        review["install_id"] = digest(&serde_json::to_vec(&review)?).into();
        Ok(review)
    }

    pub fn check_install_playlist(
        &self,
        reference: &super::Playlist,
        observation: &super::Playlist,
    ) -> Result<Value> {
        let fingerprint = self.review["installed_h90"]["final_target_sha256"]
            .as_str()
            .context("missing H90 playlist evidence")?;
        reference.check_selection(fingerprint, observation, None)
    }

    /// One explicit switch to a vacant position, then working changes
    /// only. There is no save permit or return selection in this review.
    pub fn trial_sequence(
        &self,
        selection: &crate::capture::SelectionPlan,
        program: Option<u8>,
        stored_ports: bool,
    ) -> Result<Value> {
        self.check_start(selection)?;
        ensure!(
            program.is_some() == self.saved.is_some(),
            "provide a matching program for the installed H90 evidence"
        );
        let placement = install::WorkingPlan::trial_requirements(
            &self.target,
            &self.review,
            program,
            stored_ports,
        )?;
        let mut report = json!({"format":"rigzen.qc-trial-plan","version":1,
            "installation_plan_id":self.review["plan_id"],"source_sha256":self.review["source_sha256"],
            "firmware":self.review["firmware"]["target"],"settings_sha256":self.review["grid_sha256"],
            "models":self.review["preflight"]["target_evidence"]["source_models"],
            "dependencies":self.review["dependencies"],"selection":selection,"destination":self.position,
            "reference_name":self.target.name,"scenes":self.target.scenes,"default_scene":self.target.default_scene,
            "placement":placement,"h90_reference":self.review["installed_h90"]["final_target_sha256"],
            "reads_h90":program.is_some(),"writes_h90":false,"direct_program_change":false,
            "includes_midi_settings":program.is_some(),"max_preset_switches":1,
            "uses_live_defaults":true,"includes_save":false,"overwrite":false,
            "requires_muted_monitoring":true,"automatic_retry":false,"automatic_rollback":false,
            "can_stop_with_unsaved_changes":true,"last_grid_left_unsaved":true});
        report["trial_id"] = digest(&serde_json::to_vec(&report)?).into();
        Ok(report)
    }

    /// An explicit model study consumes a checked plan but cannot advance
    /// to ordinary construction, settings, MIDI, save or recall.
    pub fn model_study(
        self,
        initial: crate::qc::wire::VacantGrid,
        layout: install::StudyLayout,
    ) -> Result<install::StudyPlan> {
        let reviewed = self.with_vacant(&initial)?;
        ensure!(
            reviewed.saved.is_none() && reviewed.review.get("installed_h90").is_none(),
            "a model study does not use an installed H90"
        );
        install::StudyPlan::new(
            reviewed.target,
            reviewed.later,
            reviewed.position,
            reviewed.review,
            initial,
            layout,
        )
    }

    /// Build the serial stage and observed port profile from one QC source.
    /// Both initial reads protect the device and directory. Their preset is
    /// never used as a template for the new sound.
    pub fn stored_ports(
        self,
        initial: crate::qc::wire::VacantGrid,
    ) -> Result<install::WorkingPlan> {
        let reviewed = self.with_vacant(&initial)?;
        ensure!(
            reviewed.report()["can_stage"] == true
                && initial.working_title()?.is_empty()
                && reviewed.saved.is_none()
                && reviewed.review.get("installed_h90").is_none()
                && reviewed.review["source_pairings"]
                    .as_object()
                    .is_some_and(|roles| roles.len() == 1 && roles.values().all(Value::is_null)),
            "stored port trial requires a QC-only source and verified unnamed blank"
        );
        install::WorkingPlan::stored_ports(
            reviewed.target,
            reviewed.later,
            reviewed.position,
            reviewed.review,
            initial,
        )
    }

    /// A separate restricted plan for an unnamed working buffer. The
    /// install review alone never authorizes a live request.
    pub fn working(self, initial: crate::qc::wire::VacantGrid) -> Result<install::WorkingPlan> {
        let reviewed = self.with_vacant(&initial)?;
        ensure!(
            reviewed.report()["can_stage"] == true && initial.working_title()?.is_empty(),
            "QC working construction requires a checked unnamed blank"
        );
        install::WorkingPlan::new(
            reviewed.target,
            reviewed.later,
            reviewed.position,
            reviewed.review,
            reviewed.saved,
            initial,
        )
    }

    pub fn report(&self) -> &Value {
        &self.review
    }
    fn require_plan(&self, id: &str) -> Result<()> {
        ensure!(self.review["plan_id"] == id, "stale QC installation plan");
        ensure!(
            self.review["can_stage"] == true,
            "QC installation blocked: {}",
            self.review["preflight"]["blockers"]
        );
        Ok(())
    }
    pub fn stage(self, expected_id: &str) -> Result<Rehearsal> {
        self.require_plan(expected_id)?;
        Ok(Rehearsal {
            report: self.review,
            files: self.files,
        })
    }

    pub(super) fn simulate(&self) -> Result<(Definition, Value)> {
        self.require_plan(
            self.review["plan_id"]
                .as_str()
                .context("missing QC plan ID")?,
        )?;
        let mut mirror = install::Setlist::from_directory(&self.later, self.position)?;
        let result = mirror.install(self.position, &self.target)?;
        let readback = mirror.recall(self.position)?;
        ensure!(
            readback == self.files["qc-working-projection.pb"]
                && result.operations == self.files["qc-operations.json"],
            "recalled QC does not match the reviewed reconstruction"
        );
        let mut recalled = Definition::read(&readback)?;
        self.target.check_readback(&mut recalled)?;
        Ok((recalled, result.review))
    }

    /// Compare the observed dirty working state itself. Never apply simulated
    /// changes before this check. CREATE can supply the final display name.
    pub fn inspect_working(
        &self,
        expected_id: &str,
        buffer: &crate::qc::wire::VacantGrid,
    ) -> Result<Value> {
        self.require_plan(expected_id)?;
        let (start, blank_title) = self.start.as_ref().context("missing vacant QC baseline")?;
        ensure!(
            buffer.observed_us() > *start,
            "expected a later unsaved QC observation"
        );
        let evidence = self.later.check_vacant(buffer, self.position)?;
        let title = buffer.working_title()?;
        let observed = install::decode_working(buffer.working_grid())?;
        let mut requested = self.target.clone();
        requested.name = observed.name.clone();
        let check = compare::qc_migration(&requested, &observed.encode()?)?;
        let mut blockers = vec![];
        if title != *blank_title && title != self.target.name {
            blockers.push("unexpected_working_title");
        }
        if evidence["active_scene"] != "A" {
            blockers.push("return_to_scene_a_required");
        }
        if evidence["dirty"] != true {
            blockers.push("expected_unsaved_changes");
        }
        if check["exact_match"] != true {
            blockers.push("working_settings_differ");
        }
        Ok(
            json!({"format":"rigzen.qc-unsaved-inspection","version":1,"offline_only":true,
            "plan_id":expected_id,"source_sha256":self.review["source_sha256"],
            "destination":self.position,"observation":evidence,"installation_name":self.target.name,
            "name_pending_create":title!=self.target.name,"working_settings":check,
            "unsaved_inspection_passed":blockers.is_empty(),"blockers":blockers,
            "physical_freshness_proven":false,"delivery_verified":false,"simulated_corrections":0,
            "device_write_allowed":false,"hardware_ready":false,"save_verified":false,
            "paired_recall_verified":false}),
        )
    }

    pub fn compare_recall(
        &self,
        expected_id: &str,
        after: &Qc,
        away: &Qc,
        recalled: &Qc,
    ) -> Result<Value> {
        self.require_plan(expected_id)?;
        if let Some((start, _)) = &self.start {
            ensure!(
                after.observed_us()? > *start,
                "post-save observation predates the blank working grid"
            );
        }
        let mut report = observations(
            &self.target,
            self.position,
            &self.later,
            after,
            away,
            recalled,
        )?;
        report["plan_id"] = expected_id.into();
        Ok(report)
    }
}

fn observations(
    target: &Definition,
    position: u8,
    before: &Qc,
    after: &Qc,
    away: &Qc,
    recalled: &Qc,
) -> Result<Value> {
    let preservation = before.check_install_observations(
        after,
        away,
        recalled,
        position,
        &target.name,
        target.default_scene,
    )?;
    let settings = compare::qc_migration(target, recalled.working_grid()?)?;
    Ok(json!({
        "format":"rigzen.qc-install-observations","version":1,
        "offline_only":true,"hardware_ready":false,"save_verified":false,
        "installation_name":target.name,"destination":position,"device_write_allowed":false,
        "preservation":preservation,"settings":settings,"working_grid_match":settings["exact_match"],
        "independent_saved_file_required":true
    }))
}
