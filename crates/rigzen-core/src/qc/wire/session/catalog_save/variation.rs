//! One separately authorized CREATE at a different vacant position.
//! The excursion returns to the exact original saved preset before
//! recalling the variation. Both selections are guarded, never retried.
use super::*;
use super::{plan::settings, reopened::guard_named};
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

pub struct VariationPlan {
    session: Reopened,
    draft: Draft,
    destination: u8,
    name: String,
    isolation: Isolation,
    review: Value,
    issued: OnceLock<()>,
}

pub struct VariationEvidence {
    pub before: CreatedGrid,
    pub created: CreatedGrid,
    pub original: CreatedGrid,
    pub recalled: CreatedGrid,
    pub checks: CatalogSaveChecks,
}

pub enum VariationStep<'a> {
    Before(&'a CreatedGrid),
    CreateIntent,
    Created(&'a CreatedGrid),
    LeaveIntent,
    Original(&'a CreatedGrid),
    ReturnIntent,
    Recalled(&'a CreatedGrid),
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
        settings(before.working_grid(), original_name)?;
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
                && settings(before.working_grid(), self.session.name())?
                    == settings(after.working_grid(), &title)?,
            "QC variation differs from the edited working sound"
        );
        Ok(())
    }

    fn original(&self, created: &CreatedGrid, returned: &CreatedGrid) -> Result<()> {
        returned.checked_directory(self.session.position(), self.session.name())?;
        ensure!(
            returned.observed_us() > created.observed_us()
                && returned.device() == created.device()
                && returned.target_data() == created.target_data()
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
        } = evidence;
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
                && recalled.target_data() == original.target_data()
                && settings(recalled.working_grid(), &self.name)?
                    == settings(before.working_grid(), self.session.name())?,
            "QC variation title, settings or directory changed across recall"
        );
        let evidence_id = digest(&serde_json::to_vec(&(
            before.report(true)?,
            created.report(true)?,
            original.report(true)?,
            recalled.report(true)?,
            checks,
        ))?);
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
        Ok(receipt)
    }

    pub fn saved_tone(self, evidence: VariationEvidence) -> Result<SavedTone> {
        let receipt = self.verify(&evidence)?;
        self.session
            .saved_variation(self.draft, evidence.recalled, receipt)
    }
}

pub fn save_variation(
    transport: &mut impl Transport,
    plan: &VariationPlan,
    id: &str,
    mut journal: impl FnMut(VariationStep<'_>) -> Result<()>,
) -> Result<Value> {
    ensure!(
        plan.review["save_id"] == id && plan.issued.set(()).is_ok(),
        "stale or consumed QC variation approval"
    );
    connected(transport, |s, serial, start| {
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
        let created = s.created(serial, now_us()?, dest, catalog.clone())?;
        journal(VariationStep::Created(&created))?;
        plan.created(&before, &created)?;

        journal(VariationStep::LeaveIntent)?;
        let here = guard_named(s, serial, &created)?;
        let second = unchanged(s, &outputs)?;
        s.change_position(&here.folder, dest.into(), 0, false, source.into())?;
        let original = s.created(serial, now_us()?, source, catalog.clone())?;
        journal(VariationStep::Original(&original))?;
        plan.original(&created, &original)?;

        journal(VariationStep::ReturnIntent)?;
        let there = guard_named(s, serial, &original)?;
        let third = unchanged(s, &outputs)?;
        s.change_position(&there.folder, source.into(), 0, false, dest.into())?;
        let recalled = s.created(serial, now_us()?, dest, catalog)?;
        journal(VariationStep::Recalled(&recalled))?;
        let end = inventory(s, serial, recalled.target_data().1, plan.session.library())?;
        if end.is_some() {
            guard_named(s, serial, &recalled)?;
        }
        let last = unchanged(s, &outputs)?;
        let checks = CatalogSaveChecks {
            outputs: [outputs, first, second, third, last],
            libraries: [library, end],
        };
        journal(VariationStep::Checks(&checks))?;
        plan.verify(&VariationEvidence {
            before,
            created,
            original,
            recalled,
            checks,
        })
    })
}
