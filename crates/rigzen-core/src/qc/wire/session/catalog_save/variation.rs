//! One separately authorized CREATE at a different vacant position.
//! The excursion returns to the exact original saved preset before
//! recalling the variation. Both selections are guarded, never retried.
use super::*;
use super::{plan::preserved_settings, reopened::guard_named};
use crate::h90::install::Playlist;
use crate::{
    digest,
    qc::Catalog,
    tone::{
        Draft,
        catalog_session::{Reopened, SavedTone},
    },
};
use serde_json::json;
use std::sync::OnceLock;

mod paired;
pub use paired::VariationRig;

pub struct VariationPlan {
    session: Reopened,
    draft: Draft,
    destination: u8,
    name: String,
    isolation: Isolation,
    review: Value,
    pair: Option<paired::Pair>,
    issued: OnceLock<()>,
}

pub struct VariationEvidence {
    pub before: CreatedGrid,
    pub created: CreatedGrid,
    pub original: CreatedGrid,
    pub recalled: CreatedGrid,
    pub checks: CatalogSaveChecks,
    /// Full H90 targets before CREATE and after each QC operation, in order.
    pub paired_h90: Option<[(u64, Playlist); 4]>,
}

pub enum VariationStep<'a> {
    Before(&'a CreatedGrid),
    CreateIntent,
    Created(&'a CreatedGrid),
    LeaveIntent,
    Original(&'a CreatedGrid),
    ReturnIntent,
    Recalled(&'a CreatedGrid),
    H90Times([u64; 4]),
    Checks(&'a CatalogSaveChecks),
}

impl VariationPlan {
    pub fn new(
        session: Reopened,
        final_draft: &Draft,
        catalog: &Catalog,
        destination: u8,
        name: &str,
        isolation: Isolation,
    ) -> Result<Self> {
        Self::with_target(
            session,
            final_draft,
            catalog,
            destination,
            name,
            isolation,
            None,
        )
    }

    pub fn with_target(
        session: Reopened,
        final_draft: &Draft,
        catalog: &Catalog,
        destination: u8,
        name: &str,
        isolation: Isolation,
        target: Option<Playlist>,
    ) -> Result<Self> {
        ensure!(
            destination != session.position()
                && name.len() <= 32
                && name.trim() == name
                && !crate::capture::unsafe_native_name(name)
                && isolation.h90_slot.is_none(),
            "choose a distinct vacant QC position and a safe new title"
        );
        let draft = session.variation(final_draft, catalog, name)?;
        let state = session.status()?;
        let before = session.current();
        let original_name = session.name();
        before.reopen_binding(original_name)?;
        directory::available(before.target_data().0, destination, name)?;
        let load = before.preserved_load(original_name)?;
        ensure!(
            load == session.original().preserved_load(original_name)?,
            "QC preset-load message changed since opening the original"
        );
        let pair = paired::Pair::bind(load, target)?;
        let mut review = json!({"format":"rigzen.qc.variation-save","version":1,
            "start_id":session.start_id(),"revision":state["revision"],"source_position":session.position(),
            "source_name":original_name,"source_definition_id":final_draft.id()?,
            "definition_id":draft.id()?,"working_sha256":state["working_sha256"],
            "name":name,"destination":destination,"destination_vacant":true,"active_scene":"A",
            "round_trip_via":{"position":session.position(),"verify_original":true},
            "create_count":1,"selection_count":2,"isolation":isolation,
            "catalog_sha256":state["catalog_sha256"],"library_sha256":state["library_sha256"],
            "grid_edits":false,"overwrite":false,"automatic_retry":false,"h90_access":false,
            "saved":false,"requires_live_preflight":true});
        if let Some(route) = state.get("checked_route") {
            review["checked_route"] = route.clone();
        }
        if state["adopted_working_grid"] == true {
            review["adopted_working_grid"] = true.into();
            review["source_recall_verified"] = false.into();
        }
        if let Some(latches) = state.get("preserved_primary_latches") {
            review["preserved_primary_latches"] = latches.clone();
        }
        if let Some(pair) = &pair {
            review["version"] = 2.into();
            review["h90_access"] = true.into();
            review["paired_h90"] = pair.review();
        }
        review["save_id"] = digest(&serde_json::to_vec(&(
            &review,
            session.original().report(true)?,
            before.report(true)?,
        ))?)
        .into();
        Ok(Self {
            session,
            draft,
            destination,
            name: name.into(),
            isolation,
            review,
            pair,
            issued: OnceLock::new(),
        })
    }

    pub fn review(&self) -> &Value {
        &self.review
    }

    fn before(&self, read: &CreatedGrid) -> Result<()> {
        self.session
            .current()
            .confirm_reopened(read, self.session.name())?;
        directory::available(read.target_data().0, self.destination, &self.name)
    }

    fn created(&self, before: &CreatedGrid, after: &CreatedGrid) -> Result<()> {
        after.checked_directory(self.destination, &self.name)?;
        ensure!(
            after.observed_us() > before.observed_us()
                && before.device() == after.device()
                && before.target_data().1 == after.target_data().1,
            "QC changed while creating the variation"
        );
        directory::check_creation(
            before.target_data().0,
            after.target_data().0,
            self.destination,
            &self.name,
        )?;
        let title = crate::qc::decode_binary(after.working_grid())?.name;
        ensure!(
            (title.is_empty() || title == self.name)
                && preserved_settings(before.working_grid(), self.session.name())?
                    == preserved_settings(after.working_grid(), &title)?,
            "QC variation differs from the edited working sound"
        );
        Ok(())
    }

    // An exclusive QC session never changes catalogs. When alternating
    // devices, check the same repository compatibility and exact catalog
    // identity as adoption, plus the complete byte-exact setlist.
    fn same_target(&self, a: &CreatedGrid, b: &CreatedGrid) -> Result<bool> {
        let (list, repo) = a.target_data();
        let (other, next) = b.target_data();
        use crate::qc::source::repository::Repository;
        Ok(list == other
            && (repo == next
                || (self.pair.is_some()
                    && Repository::read(repo)
                        .compare(&Repository::read(next))
                        .compatible
                    && Catalog::from_target(repo)?.target_sha()?
                        == Catalog::from_target(next)?.target_sha()?)))
    }

    fn original(&self, created: &CreatedGrid, returned: &CreatedGrid) -> Result<()> {
        returned.checked_directory(self.session.position(), self.session.name())?;
        ensure!(
            returned.observed_us() > created.observed_us()
                && returned.device() == created.device()
                && self.same_target(created, returned)?
                && returned.working_grid() == self.session.original().working_grid(),
            "QC did not restore the exact original preset after saving the variation"
        );
        Ok(())
    }

    pub fn verify(&self, evidence: &VariationEvidence) -> Result<Value> {
        let VariationEvidence {
            before,
            created,
            original,
            recalled,
            checks,
            paired_h90,
        } = evidence;
        ensure!(
            self.pair.is_some() == paired_h90.is_some(),
            "incorrect H90 evidence scope for this QC variation"
        );
        checks.outputs[0].guard(self.isolation)?;
        ensure!(
            checks.outputs.iter().all(|v| *v == checks.outputs[0])
                && checks
                    .libraries
                    .iter()
                    .all(|v| v.as_ref() == self.session.library().map(|l| &l.sha256)),
            "QC outputs or asset library changed during the variation save"
        );
        self.before(before)?;
        self.created(before, created)?;
        self.original(created, original)?;
        recalled.checked_directory(self.destination, &self.name)?;
        ensure!(
            recalled.observed_us() > original.observed_us()
                && recalled.device() == original.device()
                && self.same_target(original, recalled)?
                && preserved_settings(recalled.working_grid(), &self.name)?
                    == preserved_settings(before.working_grid(), self.session.name())?,
            "QC variation title, settings or directory changed across recall"
        );
        let mut evidence_id = digest(&serde_json::to_vec(&(
            before.report(true)?,
            created.report(true)?,
            original.report(true)?,
            recalled.report(true)?,
            checks,
        ))?);
        let mut paired_receipt = None;
        if let (Some(pair), Some(reads)) = (&self.pair, paired_h90) {
            let observations = pair.verify(self.session.current(), evidence, reads)?;
            evidence_id = digest(&serde_json::to_vec(&(&evidence_id, &observations))?);
            paired_receipt = Some(observations);
        }
        let mut receipt = json!({"format":"rigzen.qc.variation-saved","version":1,"saved":true,
            "save_id":self.review["save_id"],"source_position":self.session.position(),
            "source_definition_id":self.review["source_definition_id"],"definition_id":self.draft.id()?,
            "destination":self.destination,"name":self.name,"active_scene":"A","dirty":false,
            "create_count":1,"selection_count":2,"original_working_bytes_restored":true,
            "persisted_across_recall":true,"working_settings_match":true,"recalled_title_matches":true,
            "unrelated_records_unchanged":255,"all_records_unchanged_during_recall":256,
            "independent_saved_bytes_verified":false,"evidence_sha256":evidence_id,
            "saved_yaml":self.draft.yaml()?,"automatic_retry":false,"audio_verified":false});
        if let Some(route) = self.review.get("checked_route") {
            receipt["checked_route"] = route.clone();
        }
        if let Some(latches) = self.review.get("preserved_primary_latches") {
            receipt["preserved_primary_latches"] = latches.clone();
        }
        if let Some(observations) = paired_receipt {
            receipt["version"] = 2.into();
            receipt["paired_h90"] = observations;
        }
        Ok(receipt)
    }

    pub fn saved_tone(self, evidence: VariationEvidence) -> Result<SavedTone> {
        let receipt = self.verify(&evidence)?;
        self.session
            .saved_variation(self.draft, evidence.recalled, receipt)
    }
}

struct Creation {
    outputs: Outputs,
    first: Outputs,
    library: Option<String>,
    before: CreatedGrid,
    created: CreatedGrid,
}

fn create(
    s: &mut Session<'_, impl Transport>,
    serial: &str,
    start: u64,
    plan: &VariationPlan,
    journal: &mut impl FnMut(VariationStep<'_>) -> Result<()>,
) -> Result<Creation> {
    let catalog = s.catalog(serial)?;
    let outputs = output_state(s, plan.isolation)?;
    let library = inventory(s, serial, &catalog, plan.session.library())?;
    let source = plan.session.position();
    let dest = plan.destination;
    let before = s.created(serial, start, source, catalog.clone())?;
    plan.before(&before)?;
    journal(VariationStep::Before(&before))?;
    journal(VariationStep::CreateIntent)?;
    let pointer = guard_named(s, serial, &before)?;
    let first = unchanged(s, &outputs)?;
    s.id += 1;
    let request = save_request(s.id, &pointer.folder, dest, &plan.name)?;
    s.send(FILE, &request)?;
    // Only poll for the expected pointer transition after sending.
    let until = Instant::now() + Duration::from_secs(4);
    loop {
        let (at, scene, dirty) = s.selection()?;
        ensure!(
            at.folder == pointer.folder
                && scene == 0
                && (at == pointer || at.index == Some(dest.into())),
            "unexpected QC position after variation CREATE"
        );
        if at.index == Some(dest.into())
            && !dirty
            && s.directory(&at.folder)? != before.target_data().0
        {
            break;
        }
        ensure!(Instant::now() < until, "unconfirmed QC variation CREATE");
        std::thread::sleep(Duration::from_millis(60));
    }
    let created = s.created(serial, now_us()?, dest, catalog)?;
    journal(VariationStep::Created(&created))?;
    plan.created(&before, &created)?;

    Ok(Creation {
        outputs,
        first,
        library,
        before,
        created,
    })
}

impl VariationPlan {
    fn select_original(
        &self,
        s: &mut Session<'_, impl Transport>,
        serial: &str,
        state: &Creation,
        catalog: Vec<u8>,
        journal: &mut impl FnMut(VariationStep<'_>) -> Result<()>,
    ) -> Result<(CreatedGrid, Outputs)> {
        let source = self.session.position();
        let dest = self.destination;
        journal(VariationStep::LeaveIntent)?;
        let here = guard_named(s, serial, &state.created)?;
        let second = unchanged(s, &state.outputs)?;
        s.change_position(&here.folder, dest.into(), 0, false, source.into())?;
        let original = s.created(serial, now_us()?, source, catalog)?;
        journal(VariationStep::Original(&original))?;
        self.original(&state.created, &original)?;
        Ok((original, second))
    }

    fn select_variation(
        &self,
        s: &mut Session<'_, impl Transport>,
        serial: &str,
        state: Creation,
        via: (CreatedGrid, Outputs),
        catalog: Vec<u8>,
        journal: &mut impl FnMut(VariationStep<'_>) -> Result<()>,
    ) -> Result<VariationEvidence> {
        let source = self.session.position();
        let dest = self.destination;
        let Creation {
            outputs,
            first,
            library,
            before,
            created,
        } = state;
        let (original, second) = via;
        journal(VariationStep::ReturnIntent)?;
        let there = guard_named(s, serial, &original)?;
        let third = unchanged(s, &outputs)?;
        s.change_position(&there.folder, source.into(), 0, false, dest.into())?;
        let recalled = s.created(serial, now_us()?, dest, catalog)?;
        journal(VariationStep::Recalled(&recalled))?;
        let end = inventory(s, serial, recalled.target_data().1, self.session.library())?;
        if end.is_some() {
            guard_named(s, serial, &recalled)?;
        }
        let last = unchanged(s, &outputs)?;
        let checks = CatalogSaveChecks {
            outputs: [outputs, first, second, third, last],
            libraries: [library, end],
        };

        journal(VariationStep::Checks(&checks))?;
        Ok(VariationEvidence {
            before,
            created,
            original,
            recalled,
            checks,
            paired_h90: None,
        })
    }
}

pub fn save_variation(
    transport: &mut impl Transport,
    plan: &VariationPlan,
    id: &str,
    mut journal: impl FnMut(VariationStep<'_>) -> Result<()>,
) -> Result<Value> {
    ensure!(
        plan.pair.is_none(),
        "a QC Program Change requires a guarded H90 variation"
    );
    ensure!(
        plan.review["save_id"] == id && plan.issued.set(()).is_ok(),
        "stale or consumed QC variation approval"
    );
    connected(transport, |s, serial, start| {
        let state = create(s, serial, start, plan, &mut journal)?;
        let catalog = state.created.target_data().1.to_vec();
        let via = plan.select_original(s, serial, &state, catalog.clone(), &mut journal)?;
        let evidence = plan.select_variation(s, serial, state, via, catalog, &mut journal)?;
        plan.verify(&evidence)
    })
}
