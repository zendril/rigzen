//! One native CREATE from a proven completed build. Replaying the
//! volatile build never constitutes approval for this separate operation.
use super::*;
use crate::capture::SelectionPermit;
use crate::h90::install::Playlist;
use crate::qc::wire::CreatedGrid;

pub struct SavePlan {
    evidence: Evidence,
    review: Value,
    via: Option<u8>,
}

pub struct SavePermit<'a>(&'a SavePlan);

/// Selection only. This permit never grants access to file creation.
pub struct LeavePermit<'a> {
    plan: &'a SavePlan,
    created: &'a CreatedGrid,
    via: u8,
}

fn matches_source(e: &Evidence, raw: &[u8], unnamed: bool) -> Result<()> {
    let mut actual = start::decode_working(raw)?;
    if unnamed {
        actual.name.clone_from(&e.source.name);
    }
    ensure!(
        actual.encode()? == e.source.encode()?,
        "QC settings, assignments, MIDI, name or firmware differ from the source"
    );
    Ok(())
}

pub(in crate::qc::source::install) fn qc_alternate(baseline: &Qc) -> Result<Value> {
    let (position, title, scene) = baseline.clean_local_position()?;
    let grid = baseline.working_grid()?;
    let other = Definition::read(grid)?;
    ensure!(
        scene == other.default_scene && other.name == title && other.midi.is_empty(),
        "QC-only recall requires a clean starting preset on its default scene with all MIDI tables empty"
    );
    Ok(
        json!({"position":position,"name":title,"scene":scene,"working_sha256":digest(grid),"midi_empty":true}),
    )
}

fn via_program(baseline: &Qc, expected: u8, load: &Value, saved: &Playlist) -> Result<Value> {
    let channel = load["channel"]
        .as_u64()
        .context("missing mapped H90 channel")?;
    let first = load["first_pc"]
        .as_u64()
        .context("missing verified H90 mapping")?;
    let returning = load["h90_program"]
        .as_u64()
        .context("missing H90 return program")?;
    checked_detour(baseline, expected, saved, channel, first, Some(returning))
}

fn checked_detour(
    baseline: &Qc,
    expected: u8,
    saved: &Playlist,
    channel: u64,
    first: u64,
    returning: Option<u64>,
) -> Result<Value> {
    let (position, title, scene) = baseline.clean_local_position()?;
    let other = Definition::read(baseline.working_grid()?)?;
    ensure!(
        position == expected && scene == other.default_scene && other.name == title,
        "round trip requires the original clean local source on its default scene"
    );
    let table = other.midi;
    ensure!(
        table.on_load.len() == 1 && table.general.is_empty() && table.general_v2.is_empty(),
        "round trip requires a single alternate on-load message and no other MIDI"
    );
    let pc = *table
        .on_load
        .get(&0)
        .context("missing alternate on-load program")?;
    on_load::check(pc)?;
    let slot = (u64::from(pc.param3) + 1)
        .checked_sub(first)
        .context("alternate program outside playlist")?;
    ensure!(
        (1..=99).contains(&slot) && channel == u64::from(pc.channel) && returning != Some(slot),
        "alternate preset must select a different H90 program on the same channel"
    );
    saved.require_alternate(u8::try_from(slot)?)?;
    Ok(
        json!({"position":position,"name":title,"scene":scene,"working_sha256":digest(baseline.working_grid()?),
        "channel":pc.channel,"program_change":pc.param3,"h90_program":slot}),
    )
}

impl WorkingPlan {
    pub(crate) fn survey_detour(baseline: &Qc, saved: &Playlist) -> Result<Value> {
        let (position, _, _) = baseline.clean_local_position()?;
        checked_detour(baseline, position, saved, 1, 0, None)
    }

    pub(crate) fn installation_route(
        source: &Definition,
        baseline: &Qc,
        install: &Value,
        saved: &Playlist,
        program: u8,
        via: u8,
    ) -> Result<Value> {
        let installed = &install["installed_h90"];
        on_load::resolve(source, installed, program)?;
        Self::proposed_route(
            source,
            baseline,
            install,
            saved,
            &installed["pairings"],
            program,
            via,
        )
    }

    pub(crate) fn proposed_route(
        source: &Definition,
        baseline: &Qc,
        install: &Value,
        saved: &Playlist,
        links: &Value,
        program: u8,
        via: u8,
    ) -> Result<Value> {
        Self::check_models(source, install)?;
        let pc = on_load::mapping(source, links, program)?;
        let load = json!({"channel":pc.channel,"program_change":pc.param3,"h90_program":program,
            "first_pc":links["on_preset_load"]["first_pc"]});
        let alternate = via_program(baseline, via, &load, saved)?;
        Ok(json!({"on_load":load,"via":alternate,"manual":links["manual"]}))
    }

    /// Only the exact clean starting preset can serve as the return
    /// checkpoint. Empty MIDI on both sides is essential, including PC 0.
    pub(in crate::qc::source::install) fn save_qc_only(self) -> Result<SavePlan> {
        let e = &self.evidence;
        ensure!(
            e.saved.is_none() && e.source.midi.is_empty() && e.install["installed_h90"].is_null(),
            "the tone session must be QC-only"
        );
        let alt = qc_alternate(&e.baseline)?;
        let via = e.baseline.clean_local_position()?.0;
        let mut plan = self.save(None)?;
        plan.via = Some(via);
        let review = &mut plan.review;
        review["format"] = json!("rigzen.qc-tone-save");
        review["round_trip_via"] = alt;
        review["selection_count"] = json!(2);
        review["qc_only_recall"] = json!(true);
        review.as_object_mut().unwrap().remove("save_id");
        review["save_id"] = digest(&serde_json::to_vec(&review)?).into();
        Ok(plan)
    }

    /// The optional round trip is bound to a specific previously observed
    /// preset. It cannot select a convenient substitute if that preset changes.
    pub fn save(self, via: Option<u8>) -> Result<SavePlan> {
        let e = &self.evidence;
        ensure!(e.stored.is_none(), "stored port trials cannot be saved");
        ensure!(
            self.steps.is_empty()
                && self.review["phase"] == "inspect"
                && e.current.dirty()
                && e.current.scene() == 'A'
                && e.current.working_title()?.is_empty()
                && e.source.default_scene == 'A',
            "finish the unnamed QC working build on Scene A before saving"
        );
        e.baseline.check_vacant(&e.current, e.position)?;
        matches_source(e, e.current.working_grid(), true)?;
        let midi = &e.source.midi;
        let load = if midi.is_empty() {
            Value::Null
        } else {
            self.observed_load()?
        };
        let alternate = via
            .map(|pos| {
                via_program(
                    &e.baseline,
                    pos,
                    &load,
                    e.saved
                        .as_deref()
                        .context("missing installed H90 evidence")?,
                )
            })
            .transpose()?;
        let mut review = json!({
            "format":"rigzen.qc-finish-plan","version":1,"firmware":e.install["firmware"],
            "source_sha256":e.install["source_sha256"],"installation_plan_id":e.install["plan_id"],
            "inspection_id":self.review["build_id"],"working_sha256":digest(e.current.working_grid()),
            "observation_sha256":fingerprint(&e.current)?,"destination":e.position,"name":e.source.name,
            "active_scene":"A","dirty":true,"create_count":1,"overwrite":false,
            "on_load":load,"round_trip_via":alternate,"selection_count":if via.is_some(){2}else{0},
            "reads_h90":via.is_some(),"writes_h90":false,"direct_program_change":false,
            "grid_edits":false,"automatic_retry":false,"rollback":false,
            "can_trigger_preset_midi":via.is_some(),"requires_live_preflight":true
        });
        review["save_id"] = digest(&serde_json::to_vec(&review)?).into();
        Ok(SavePlan {
            evidence: self.evidence,
            review,
            via,
        })
    }
}

impl SavePlan {
    pub fn review(&self) -> &Value {
        &self.review
    }
    pub fn record(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec_pretty(&self.review)?)
    }
    pub fn authorize(&self, id: &str) -> Result<SavePermit<'_>> {
        ensure!(self.review["save_id"] == id, "QC save review mismatch");
        Ok(SavePermit(self))
    }

    pub fn verify_tone_before_save(&self, id: &str, now: &VacantGrid) -> Result<()> {
        ensure!(
            self.review["qc_only_recall"] == true,
            "expected a QC-only save"
        );
        self.authorize(id)?.require_source(now)
    }

    fn created(&self, after: &CreatedGrid) -> Result<()> {
        let e = &self.evidence;
        e.baseline
            .check_created_grid(after, e.position, &e.source.name)?;
        // Validate the real title first. Only the initial post-CREATE
        // working name may be empty. A later recall must be named.
        matches_source(e, after.working_grid(), true)
    }

    fn alternate(&self, away: &Qc) -> Result<()> {
        let baseline = &self.evidence.baseline;
        ensure!(
            self.via.is_some()
                && baseline.clean_local_position()? == away.clean_local_position()?
                && baseline.working_grid()? == away.working_grid()?,
            "alternate QC position, scene or settings changed"
        );
        Ok(())
    }

    pub fn check_playlist(
        &self,
        saved: &Playlist,
        observed: &Playlist,
        expected: Option<u8>,
    ) -> Result<Value> {
        ensure!(
            self.via.is_some() && self.evidence.saved.is_some(),
            "no paired round trip in this review"
        );
        let fingerprint = self.evidence.install["installed_h90"]["final_target_sha256"]
            .as_str()
            .context("missing reviewed H90 target")?;
        saved.check_selection(fingerprint, observed, expected)
    }

    pub fn expected_program(&self, returning: bool) -> Result<u8> {
        ensure!(
            self.via.is_some() && self.evidence.saved.is_some(),
            "no paired round trip in this review"
        );
        let key = if returning {
            "on_load"
        } else {
            "round_trip_via"
        };
        Ok(u8::try_from(
            self.review[key]["h90_program"]
                .as_u64()
                .context("missing H90 program")?,
        )?)
    }

    pub fn verify_recall(&self, after: &CreatedGrid, away: &Qc, recalled: &Qc) -> Result<Value> {
        let e = &self.evidence;
        self.created(after)?;
        self.alternate(away)?;
        away.follows_creation(after)?;
        recalled.follows_creation(after)?;
        away.require_named_transition(recalled, e.position)?;
        e.baseline
            .check_created(recalled, e.position, &e.source.name, 'A')?;
        let checks = json!({"unrelated_records_unchanged":255,"all_records_unchanged_during_recall":256,
            "alternate_working_bytes_match":true,"settings_match_before_and_after_recall":true,
            "working_bytes_identical":after.working_grid()==recalled.working_grid()?,
            "post_create_titles_match":after.report(false)?["titles_match"],
            "recalled_title_matches":true,"independent_saved_bytes_verified":false});
        matches_source(e, recalled.working_grid()?, false)?;
        Ok(
            json!({"save_id":self.review["save_id"],"destination":e.position,"name":e.source.name,
            "active_scene":"A","dirty":false,"working_settings_match":true,"midi_matches":true,
            "working_sha256":digest(recalled.working_grid()?),"preservation":checks,
            "persisted_across_recall":true,"independent_saved_bytes_verified":false}),
        )
    }
}

impl SavePermit<'_> {
    pub(crate) fn position(&self) -> u8 {
        self.0.evidence.position
    }
    pub(crate) fn name(&self) -> &str {
        &self.0.evidence.source.name
    }

    pub(crate) fn require_source(&self, now: &VacantGrid) -> Result<()> {
        let e = &self.0.evidence;
        e.baseline.check_vacant(now, e.position)?;
        ensure!(
            now.observed_us() > e.current.observed_us()
                && now.scene() == 'A'
                && now.dirty()
                && now.working_grid() == e.current.working_grid()
                && now.target_data().0 == e.current.target_data().0,
            "QC selected buffer, scene or directory changed since save review"
        );
        Ok(())
    }

    pub fn verify(&self, before: &VacantGrid, after: &CreatedGrid) -> Result<Value> {
        self.require_source(before)?;
        ensure!(
            after.observed_us() > before.observed_us(),
            "stale post-create observation"
        );
        self.0.created(after)?;
        Ok(
            json!({"format":"rigzen.qc-create-observations","version":1,"save_id":self.0.review["save_id"],
            "position":self.position(),"name":self.name(),"working_settings_match":true,
            "active_scene":"A","dirty":false,"unrelated_records_unchanged":255,
            "working_title":after.report(false)?["working_name"],"working_sha256":digest(after.working_grid()),"independent_saved_bytes_verified":false,
            "recall_checked":false,"automatic_retry":false}),
        )
    }

    pub fn leave<'a>(&'a self, after: &'a CreatedGrid) -> Result<LeavePermit<'a>> {
        let via = self.0.via.context("no QC switch authorized")?;
        self.0.created(after)?;
        Ok(LeavePermit {
            plan: self.0,
            created: after,
            via,
        })
    }

    pub fn return_selection(
        &self,
        after: &CreatedGrid,
        away: &Qc,
        check: Qc,
    ) -> Result<SelectionPermit> {
        self.0.created(after)?;
        self.0.alternate(away)?;
        away.follows_creation(after)?;
        Ok(away
            .plan_selection(check, self.position(), Some(self.name()))?
            .into_reviewed())
    }
}

impl LeavePermit<'_> {
    pub(crate) fn from(&self) -> u8 {
        self.plan.evidence.position
    }
    pub(crate) fn via(&self) -> u8 {
        self.via
    }
    pub fn record(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec_pretty(
            &json!({"save_id":self.plan.review["save_id"],
            "from":self.from(),"via":self.plan.review["round_trip_via"],
            "after_create":self.created.report(true)?,"create_count":0}),
        )?)
    }
    pub(crate) fn require_source(&self, fresh: &CreatedGrid) -> Result<()> {
        self.plan.created(fresh)?;
        ensure!(
            fresh.observed_us() > self.created.observed_us()
                && fresh.working_grid() == self.created.working_grid()
                && fresh.target_data().0 == self.created.target_data().0,
            "post-create selection, directory or buffer changed before leaving"
        );
        Ok(())
    }
    pub fn verify(&self, fresh: &CreatedGrid, away: &Qc) -> Result<Value> {
        self.require_source(fresh)?;
        away.follows_creation(fresh)?;
        self.plan.alternate(away)?;
        Ok(
            json!({"position":self.via,"working_bytes_match":true,"directory_unchanged":true,
           "active_scene":away.clean_local_position()?.2,"dirty":false,"save_sent":false}),
        )
    }
}
