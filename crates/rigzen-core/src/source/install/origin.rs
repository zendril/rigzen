//! Trace a previously saved trial back to one member of an original collection.
//! The comparison never opens native source files, another checkout or devices.
use super::Installer;
use crate::{
    digest,
    source::{Session, resolve_collection},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

impl Installer {
    /// Regenerate a trial from the original shared sources. The only values
    /// taken from the installed definition are the new names and destinations.
    pub fn trial_origin(&self, origin: &Session) -> Result<Value> {
        let (key, _, _) = self.paired_roles()?;
        let [load, manual] = self.h90_pair_order()?;
        let name = &self.presets[key].name;
        let load_name = &self.programs[&load].name;
        let manual_name = &self.programs[&manual].name;
        let render =
            |source: &Session| source.trial(name, (load, load_name), Some((manual, manual_name)));
        // Apply the reservation rules of the full collection first, including
        // unused declarations, then remove all inputs outside this one rig.
        let original = render(origin)?;
        let isolated = origin.isolate()?;
        let index = isolated.report["index"]
            .as_str()
            .context("missing isolated index")?;
        let preset = isolated.report["preset"]
            .as_str()
            .context("missing origin preset")?;
        let only = Session::from_collection(index, &isolated.files[index], preset, false, |k| {
            isolated
                .files
                .get(k)
                .cloned()
                .context("external origin dependency")
        })?;
        let generated = render(&only)?;
        ensure!(
            original.files == generated.files,
            "other collection members affected the trial"
        );
        let resolved =
            resolve_collection(&generated.files["collection.json"], Some("trial"), |k| {
                generated
                    .files
                    .get(k)
                    .cloned()
                    .context("external trial dependency")
            })?
            .selected
            .context("missing generated trial")?;
        let built = resolved.build()?;
        ensure!(
            built.report["definition_sha256"] == self.fingerprint,
            "trial differs from the original outside permitted names and role destinations"
        );
        let mut report = json!({
            "format":"rigzen.trial-origin","version":1,"offline_only":true,
            "original_selection":original.report["collection_selection"],
            "original_definition_sha256":original.report["original_sha256"],
            "original_pairings":original.report["original_pairings"],
            "isolated_member_files":isolated.report["files"],
            "origin_program_slots":isolated.report["program_slots"],
            "trial_definition_sha256":self.fingerprint,
            "generated_trial_files":generated.report["files"],
            "trial_pairings":generated.report["trial_pairings"],
            "only_names_and_destinations_changed":true,"compiled_without_unrelated_members":true,
            "native_source_files_required":false,"git_checkout_verified":false,
            "hardware_delivery_proven":false,"device_write_allowed":false
        });
        report["comparison_id"] = digest(&serde_json::to_vec(&report)?).into();
        Ok(report)
    }

    pub fn verify_program_sources(
        &self,
        before: &super::Playlist,
        after: &super::Playlist,
    ) -> Result<Value> {
        before.verify_source_pair(after, self.h90_pair_order()?, &self.programs)
    }
}
