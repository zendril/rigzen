//! A successful working session is the only entry point. The serialized
//! plan and saved observations can never stand in for that authorization.
use super::*;
use crate::qc::preset::MidiMessage;
use crate::{
    digest,
    qc::Catalog,
    tone::{Draft, catalog_session},
};
use serde_json::json;

pub struct CatalogSavePlan {
    pub(super) original: VacantGrid,
    pub(super) current: VacantGrid,
    pub(super) library: Option<AssetLibrary>,
    pub(super) isolation: Isolation,
    pub(super) name: String,
    review: Value,
    issued: std::sync::OnceLock<()>,
}

pub struct CatalogSavePermit<'a>(pub(super) &'a CatalogSavePlan);

/// Only one canonical title may be inserted at the start of the preset.
fn untitled<'a>(raw: &'a [u8], title: &str) -> Result<&'a [u8]> {
    let expected = [18, u8::try_from(title.len())?];
    let rest = if title.is_empty() {
        raw.strip_prefix(&expected).unwrap_or(raw)
    } else {
        raw.strip_prefix(&expected)
            .and_then(|data| data.strip_prefix(title.as_bytes()))
            .context("missing or incorrect QC working title")?
    };
    Ok(rest)
}

/// The QC can populate its existing private creation and author fields.
/// Preserve even their tags and positions. No new fields, tags, cloud
/// attributes, selectors, unknowns or changed float bits are accepted.
pub(super) fn settings<'a>(raw: &'a [u8], title: &str) -> Result<Vec<&'a [u8]>> {
    let (fields, load) = preserved_settings(raw, title)?;
    ensure!(load.is_none(), "QC tone requires silent MIDI tables");
    Ok(fields)
}

/// Adoption may retain the first on-load PC read-only. Compare original
/// wire slices, even for omitted vs explicit default fields such as PC 0.
pub(super) fn preserved_settings<'a>(
    raw: &'a [u8],
    title: &str,
) -> Result<(Vec<&'a [u8]>, Option<MidiMessage>)> {
    use prost::{Message, encoding::WireType};
    let data = untitled(raw, title)?;
    let mut load = None;
    let mut tables = [0; 3];
    let mut start = 0;
    let mut fields = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for field in crate::qc::edit::fields(data, 0..data.len())? {
        ensure!(field.tag != 2, "ambiguous QC working title");
        let body = &data[field.body.clone()];
        if matches!(field.tag, 16 | 17 | 33) {
            ensure!(
                field.wire == WireType::LengthDelimited,
                "invalid QC MIDI record"
            );
            let table = match field.tag {
                16 => 0,
                17 => 1,
                _ => 2,
            };
            tables[table] += 1;
            if !crate::qc::source::midi_record(body)?.is_empty() {
                ensure!(
                    table == 0 && tables[table] == 1,
                    "only the first QC preset-load entry can contain MIDI. Clear additional load, expression, scene and switch messages first"
                );
                let message = MidiMessage::decode(body)?;
                crate::qc::source::install::on_load::check(message)?;
                load = Some(message);
            }
        }
        if crate::qc::source::personal_metadata(field.tag) && !matches!(field.tag, 12 | 25 | 26) {
            let recognized = match (field.tag, field.wire) {
                (3, WireType::Varint) => body.len() <= 10,
                (4 | 8 | 9, WireType::LengthDelimited) => {
                    body.len() <= 256 && !std::str::from_utf8(body)?.chars().any(char::is_control)
                }
                _ => false,
            };
            ensure!(
                recognized && seen.insert(field.tag),
                "invalid or duplicate QC preset metadata"
            );
            fields.push(&data[start..start + 1]);
        } else {
            fields.push(&data[start..field.body.end]);
        }
        start = field.body.end;
    }
    ensure!(tables == [12, 10, 120], "missing or extra QC MIDI records");
    Ok((fields, load))
}

impl CatalogSavePlan {
    pub(in crate::qc) fn reopened_settings<'a>(raw: &'a [u8], title: &str) -> Result<&'a [u8]> {
        ensure!(!title.is_empty(), "missing saved QC title");
        untitled(raw, title)
    }

    pub fn new(
        session: catalog_session::Session,
        draft: &Draft,
        isolation: Isolation,
    ) -> Result<Self> {
        let (original, current, state, library) = session.into_save(draft)?;
        let checked = draft.check()?;
        ensure!(
            state["definition_id"] == checked["definition_id"] && state["name"] == checked["name"],
            "final QC draft differs from the verified session"
        );
        ensure!(
            library.is_some()
                || !checked["signal_chain"]
                    .as_array()
                    .context("invalid QC chain")?
                    .iter()
                    .any(|row| row.get("required_assets").is_some()),
            "saving this QC tone needs the verified asset library"
        );
        Self::checked(original, current, state, library, isolation)
    }

    pub(super) fn checked(
        original: VacantGrid,
        current: VacantGrid,
        state: Value,
        library: Option<AssetLibrary>,
        isolation: Isolation,
    ) -> Result<Self> {
        let pos = current.position();
        let via = original.position();
        let name = state["name"]
            .as_str()
            .context("missing QC tone name")?
            .to_owned();
        ensure!(
            name.len() <= 32 && name.trim() == name && !crate::capture::unsafe_native_name(&name),
            "unsafe QC preset name"
        );
        ensure!(
            isolation.h90_slot.is_none()
                && state["saved"] == false
                && state["pending_manual_changes"] == json!([])
                && state["position"] == pos
                && state["working_sha256"] == digest(current.working_grid()),
            "resolve manual changes on this unsaved QC grid first"
        );
        ensure!(
            via != pos,
            "save requires a different clean vacant QC starting position"
        );
        catalog_session::blank(&original)?;
        catalog_session::successor(&original, &current, pos, true)?;
        directory::available(current.target_data().0, pos, &name)?;
        let grid = crate::qc::decode_binary(current.working_grid())?;
        let report = current.report(false)?;
        ensure!(
            grid.default_scene == Some(0)
                && report["nonempty_midi_records"] == 0
                && [
                    grid.midi_messages.len(),
                    grid.midi_messages_general.len(),
                    grid.midi_messages_general_v2.len()
                ] == [12, 10, 120]
                && report["occupied_working_cells"]
                    .as_u64()
                    .is_some_and(|n| n > 0),
            "finish the unnamed QC tone on Scene A with all MIDI tables empty"
        );
        settings(current.working_grid(), "")?;
        let catalog = Catalog::from_target(current.target_data().1)?;
        if let Some(files) = library.as_ref() {
            ensure!(
                files.catalog_sha256 == catalog.draft_sha()
                    && files.device_sha256 == current.device(),
                "QC library does not match this unit or firmware catalog"
            );
        }
        let mut review = json!({
            "format":"rigzen.qc.catalog-save","version":1,"firmware":crate::firmware::COROS,
            "definition_id":state["definition_id"],"start_id":state["start_id"],"revision":state["revision"],
            "working_sha256":state["working_sha256"],"catalog_sha256":catalog.draft_sha(),
            "library_sha256":library.as_ref().map(|v| &v.sha256),"name":name,
            "destination":pos,"destination_vacant":true,"active_scene":"A","dirty":true,
            "round_trip_via":{"position":via,"clean_blank":true},"isolation":isolation,
            "create_count":1,"selection_count":2,"grid_edits":false,"overwrite":false,
            "midi_empty":true,"h90_access":false,"automatic_retry":false,"rollback":false,
            "requires_live_preflight":true,"saved":false
        });
        if let Some(route) = state.get("checked_route") {
            review["checked_route"] = route.clone();
        }
        review["save_id"] = digest(&serde_json::to_vec(&(
            &review,
            original.report(true)?,
            current.report(true)?,
        ))?)
        .into();
        Ok(Self {
            original,
            current,
            library,
            isolation,
            name,
            review,
            issued: std::sync::OnceLock::new(),
        })
    }

    pub fn review(&self) -> &Value {
        &self.review
    }

    /// Issue one permit per reviewed session. An uncertain delivery must
    /// leave the plan available only for offline verification.
    pub fn authorize(&self, id: &str) -> Result<CatalogSavePermit<'_>> {
        ensure!(
            self.review["save_id"] == id,
            "expected the separate approved QC catalog save_id"
        );
        ensure!(
            self.issued.set(()).is_ok(),
            "a QC save permit was already issued. Never repeat CREATE"
        );
        Ok(CatalogSavePermit(self))
    }

    pub(super) fn before(&self, sample: &VacantGrid) -> Result<()> {
        catalog_session::confirm(&self.current, sample)
            .context("QC selection, grid or directory changed before save")
    }

    pub(super) fn created(&self, before: &VacantGrid, sample: &CreatedGrid) -> Result<()> {
        let pos = self.current.position();
        sample.checked_directory(pos, &self.name)?;
        ensure!(
            sample.observed_us() > before.observed_us()
                && sample.device() == before.device()
                && sample.target_data().1 == before.target_data().1,
            "QC identity, time or catalog changed during CREATE"
        );
        directory::check_creation(
            before.target_data().0,
            sample.target_data().0,
            pos,
            &self.name,
        )?;
        // Some QC versions retain an empty working title only immediately
        // after CREATE. A correct directory title is always required.
        let title = crate::qc::decode_binary(sample.working_grid())?.name;
        ensure!(
            title.is_empty() || title == self.name,
            "unexpected QC title immediately after CREATE"
        );
        ensure!(
            settings(sample.working_grid(), &title)? == settings(before.working_grid(), "")?,
            "QC working bytes changed during CREATE"
        );
        Ok(())
    }

    pub(super) fn away(&self, created: &CreatedGrid, sample: &VacantGrid) -> Result<()> {
        ensure!(
            sample.observed_us() > created.observed_us()
                && sample.device() == created.device()
                && sample.position() == self.original.position()
                && sample.scene() == 'A'
                && !sample.dirty()
                && sample.working_grid() == self.original.working_grid()
                && sample.target_data() == created.target_data(),
            "QC did not reach the exact original empty position after saving"
        );
        Ok(())
    }

    /// Recheck a complete, strictly ordered observation sequence. Neither an
    /// isolated CREATE receipt nor a later matching snapshot is sufficient.
    pub fn verify(&self, reads: &CatalogSaveEvidence) -> Result<Value> {
        let CatalogSaveEvidence {
            before,
            created,
            away,
            recalled,
            checks,
        } = reads;
        checks.outputs[0].guard(self.isolation)?;
        ensure!(
            checks.outputs.iter().all(|o| *o == checks.outputs[0])
                && checks
                    .libraries
                    .iter()
                    .all(|l| l.as_ref() == self.library.as_ref().map(|v| &v.sha256)),
            "QC output or library evidence changed"
        );
        self.before(before)?;
        self.created(before, created)?;
        self.away(created, away)?;
        let pos = self.current.position();
        recalled.checked_directory(pos, &self.name)?;
        ensure!(
            recalled.observed_us() > away.observed_us()
                && recalled.device() == away.device()
                && recalled.target_data() == away.target_data()
                && settings(recalled.working_grid(), &self.name)?
                    == settings(before.working_grid(), "")?,
            "QC recall did not restore the saved title, settings, files and directory"
        );
        let evidence = digest(&serde_json::to_vec(&(
            before.report(true)?,
            created.report(true)?,
            away.report(true)?,
            recalled.report(true)?,
            checks,
        ))?);
        let metadata_changed =
            untitled(before.working_grid(), "")? != untitled(recalled.working_grid(), &self.name)?;
        let mut receipt = json!({
            "format":"rigzen.qc.catalog-saved","version":1,"save_id":self.review["save_id"],
            "definition_id":self.review["definition_id"],"revision":self.review["revision"],
            "name":self.name,"destination":pos,"active_scene":"A","dirty":false,
            "create_count":1,"selection_count":2,"round_trip_via":away.position(),
            "saved":true,"persisted_across_recall":true,"recalled_title_matches":true,
            "post_create_titles_match":created.report(false)?["titles_match"],
            "working_settings_match":true,"midi_empty":true,"alternate_working_bytes_match":true,
            "private_metadata_changed_on_recall":metadata_changed,
            "asset_inventory_checked":self.library.is_some(),"unrelated_records_unchanged":255,
            "all_records_unchanged_during_recall":256,"independent_saved_bytes_verified":false,
            "evidence_sha256":evidence,"automatic_retry":false
        });
        if let Some(route) = self.review.get("checked_route") {
            receipt["checked_route"] = route.clone();
        }
        Ok(receipt)
    }
}
