//! Bind an immutable source or a fully checked collection to one installation.
//! Single-program members are compiled once even when multiple presets use them.
use super::{Source, resolve_collection};
use crate::{
    digest,
    firmware::Target,
    h90::{
        self,
        install::{Plan, Playlist, Policy},
    },
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeMap;

mod origin;
mod paired;
mod qc;
mod readiness;
mod references;
mod rehearsal;
mod rig;
pub use qc::{InstalledPrograms, ManualAnchor, ManualPhase, QcPlan};
pub use rig::{CheckedPrograms, RigConfirmation, RigPlan, RigTargets};

pub struct Installer {
    presets: BTreeMap<String, crate::qc::source::Definition>,
    fingerprint: String,
    firmware: Value,
    programs: BTreeMap<u8, h90::source::Definition>,
    pairings: Value,
    selection: Option<Value>,
    collection_map: Option<(u8, u8)>,
}

impl Installer {
    pub fn source(source: &Source, target: &Target, slot: Option<u8>) -> Result<Self> {
        let built = source.build()?;
        let review = target.source_review(&built.report, source.qc.as_ref());
        review.require_supported()?;
        let standalone = source.qc.is_none() && source.h90.is_some();
        ensure!(
            standalone == slot.is_some(),
            "provide --h90-slot only and always for a standalone H90 program"
        );
        let (primary, manual) = source.program_slots();
        let mut programs = BTreeMap::new();
        for (destination, name) in [
            (primary.or(slot.map(u32::from)), "h90-offline.pgm90"),
            (manual, "manual-h90-offline.pgm90"),
        ] {
            if let Some(i) = destination {
                ensure!((1..=99).contains(&i), "invalid H90 destination");
                let d = h90::source::Definition::read(
                    built.files.get(name).context("missing H90 program")?,
                )?;
                ensure!(
                    programs.insert(i as u8, d).is_none(),
                    "duplicate H90 destination"
                );
            }
        }
        let presets = source
            .qc
            .iter()
            .map(|q| ("preset".to_string(), q.clone()))
            .collect();
        let pairings = if source.qc.is_some() {
            json!({"preset":source.pairings})
        } else {
            json!({})
        };
        Ok(Self {
            presets,
            fingerprint: built.report["definition_sha256"]
                .as_str()
                .context("missing definition digest")?
                .into(),
            firmware: json!(review),
            programs,
            pairings,
            selection: None,
            collection_map: None,
        })
    }

    pub fn collection(
        index: &[u8],
        target: &Target,
        read: impl FnMut(&str) -> Result<Vec<u8>>,
    ) -> Result<Self> {
        let collection = resolve_collection(index, None, read)?;
        let review = collection.compatibility(target)?;
        review.require_supported()?;
        let mut programs = BTreeMap::new();
        for (key, item) in collection.report["programs"]
            .as_object()
            .context("missing programs")?
        {
            let file = item["candidate"]["file"]
                .as_str()
                .context("missing H90 filename")?;
            programs.insert(
                key.parse()?,
                h90::source::Definition::read(&collection.files[file])?,
            );
        }
        let mut presets = BTreeMap::new();
        for (key, item) in collection.report["presets"]
            .as_object()
            .context("missing presets")?
        {
            let file = item["candidate"]["file"]
                .as_str()
                .context("missing QC filename")?;
            presets.insert(
                key.clone(),
                crate::qc::source::Definition::read(&collection.files[file])?,
            );
        }
        let pairings = collection.report["presets"]
            .as_object()
            .context("missing presets")?
            .iter()
            .map(|(k, v)| (k.clone(), v["pairings"].clone()))
            .collect::<serde_json::Map<_, _>>();
        Ok(Self {
            presets,
            fingerprint: collection.report["collection_sha256"]
                .as_str()
                .context("missing collection digest")?
                .into(),
            firmware: json!(review),
            programs,
            pairings: Value::Object(pairings),
            selection: None,
            collection_map: Some((
                serde_json::from_value(collection.report["channel"].clone())?,
                serde_json::from_value(collection.report["first_pc"].clone())?,
            )),
        })
    }

    // Include the original index and all members, even when only one
    // pairing is requested. A later shared edit invalidates the review.
    pub(super) fn with_selection(mut self, context: Value) -> Self {
        self.selection = Some(context);
        self
    }

    fn annotate(&self, report: &mut Value) {
        if let Some(selection) = &self.selection {
            report["collection_selection"] = selection.clone();
        }
    }

    /// File-only projection of two catalogs onto the original supported
    /// source profile. No later firmware or new layout is implicitly trusted.
    pub fn qc_catalog_diff(&self, before: &[u8], after: &[u8]) -> Result<Value> {
        use crate::qc::source::repository::Repository;
        let mut report =
            Repository::read(before).impact(&Repository::read(after), &self.presets)?;
        report["source_sha256"] = self.fingerprint.clone().into();
        report["source_profile"] = self.firmware.clone();
        self.annotate(&mut report);
        report["comparison_id"] = digest(&serde_json::to_vec(&report)?).into();
        Ok(report)
    }

    /// Only a standalone H90 definition can authorize a separate recall.
    pub fn h90_selection<'a>(
        &self,
        playlist: &'a Playlist,
        slot: u8,
    ) -> Result<h90::install::Selection<'a>> {
        ensure!(
            self.presets.is_empty() && self.programs.len() == 1,
            "use one standalone H90 source for selection"
        );
        let program = self
            .programs
            .get(&slot)
            .context("H90 slot differs from source binding")?;
        h90::install::Selection::new(playlist, slot, program, &self.fingerprint)
    }

    pub fn h90_plan(&self, playlist: &Playlist, policy: &Policy) -> Result<Plan> {
        playlist
            .plan(&self.fingerprint, &self.programs, policy)?
            .with_selection(self.selection.as_ref())
    }

    pub fn rehearse_h90(&self) -> Result<Rehearsal> {
        let saved = h90::install::rehearse(&self.fingerprint, &self.programs)?;
        let files = saved
            .programs
            .into_iter()
            .map(|(slot, bytes)| (format!("h90-{slot:02}-simulated.pgm90"), bytes))
            .collect();
        let mut result = Rehearsal {
            report: json!({
                "format":"rigzen.h90-rehearsal","version":1,"source_sha256":self.fingerprint,
                "firmware":self.firmware,"offline_only":true,"hardware_ready":false,"h90":saved.report,
                "declared_pairings":self.pairings,"physical_pairings_verified":false,
            }),
            files,
        };
        self.annotate(&mut result.report);
        result.seal()?;
        Ok(result)
    }
}

pub struct Rehearsal {
    pub report: Value,
    pub files: BTreeMap<String, Vec<u8>>,
}

impl Rehearsal {
    fn seal(&mut self) -> Result<()> {
        let hashes = self
            .files
            .iter()
            .map(|(k, v)| (k, digest(v)))
            .collect::<BTreeMap<_, _>>();
        self.report["files"] = json!(hashes);
        self.report["rehearsal_id"] = digest(&serde_json::to_vec(&self.report)?).into();
        Ok(())
    }
}
