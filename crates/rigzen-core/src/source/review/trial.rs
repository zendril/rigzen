//! Derive a detached test collection for one paired rig. No saved programs,
//! capture IDs, opaque exports or edits to shared files are carried across.
use super::Session;
use crate::{
    digest,
    firmware::Target,
    source::{Installer, Rehearsal, Source, resolve_collection},
};
use anyhow::{Context, Result, ensure};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

impl Session {
    /// Isolate a complete pairing without modifying a shared definition or
    /// redirecting other presets. Each declared role needs a fresh slot and
    /// display name. These slots remain logical and unapproved.
    pub fn trial(
        &self,
        qc_name: &str,
        load: (u8, &str),
        manual: Option<(u8, &str)>,
    ) -> Result<Rehearsal> {
        let target = Target::default();
        self.compatibility(&target).require_supported()?;
        let first = self
            .source
            .pairings
            .as_ref()
            .context("trial requires a paired QC and H90 source")?;
        ensure!(
            first.manual.is_some() == manual.is_some(),
            "supply the same H90 roles as the original pairing"
        );
        let mut qc = self.source.qc.clone().context("missing paired QC")?;
        ensure!(
            qc_name.trim() == qc_name
                && !crate::capture::unsafe_native_name(qc_name)
                && qc_name.to_lowercase() != qc.name.trim().to_lowercase(),
            "expected a different safe QC name"
        );
        let mut slots = BTreeSet::from([first.on_preset_load.slot]);
        if let Some(m) = first.manual {
            slots.insert(m.slot);
        }
        let mut names = BTreeSet::from(["init program".to_string()]);
        for program in self.source.h90.iter().chain(self.source.manual_h90.iter()) {
            names.insert(program.name.trim().to_lowercase());
        }
        if let Some(selection) = &self.collection {
            selection.reserve_trial_destinations(qc_name, &mut slots, &mut names)?;
        }
        let mut files = BTreeMap::<String, Vec<u8>>::new();
        let mut programs = vec![];
        let mut roles = vec![(
            "on-load.json",
            load,
            self.source
                .h90
                .as_ref()
                .context("missing primary program")?,
        )];
        if let Some(pair) = manual {
            roles.push((
                "manual.json",
                pair,
                self.source
                    .manual_h90
                    .as_ref()
                    .context("missing manual program")?,
            ));
        }
        for (file, (slot, name), original) in roles {
            ensure!(
                (1..=99).contains(&slot) && slots.insert(slot),
                "trial H90 slot must be different, unused by the collection and in 1..99"
            );
            ensure!(
                name.trim() == name && names.insert(name.to_lowercase()),
                "trial needs distinct new H90 names"
            );
            let mut program = original.clone();
            program.name = name.to_owned();
            let data = Source::assemble(None, Some(program), None, None, None)?.json()?;
            // Reverse only the requested label in the new independent source.
            let mut check = Source::parse(&data)?.h90.context("missing trial program")?;
            check.name = original.name.clone();
            ensure!(&check == original, "unrequested H90 trial changes");
            files.insert(file.into(), data);
            programs.push(json!({"file":file,"slot":slot}));
        }
        let code = first
            .on_preset_load
            .first_pc
            .checked_add(load.0 - 1)
            .filter(|v| *v < 128)
            .context("trial program change out of bounds")?;
        let change = |q: &mut crate::qc::source::Definition, name: &str, pc: u8| -> Result<()> {
            q.name = name.to_owned();
            q.midi
                .on_load
                .get_mut(&first.midi_index)
                .context("missing QC load message")?
                .param3 = pc.into();
            Ok(())
        };
        change(&mut qc, qc_name, code)?;
        let data = Source::assemble(Some(qc), None, None, None, None)?.json()?;
        let mut check = Source::parse(&data)?.qc.context("missing trial QC")?;
        let original = self.source.qc.as_ref().context("missing primary QC")?;
        change(&mut check, &original.name, first.program_change)?;
        ensure!(
            check.encode()? == original.encode()?,
            "unrequested QC trial changes"
        );
        files.insert("qc.json".into(), data);
        let secondary = first
            .manual
            .zip(manual)
            .map(|(role, (slot, _))| json!({"scene":role.scene,"slot":slot}));
        let index = serde_json::to_vec_pretty(&json!({
            "format":"rigzen.collection","version":1,"channel":first.on_preset_load.channel,
            "first_pc":first.on_preset_load.first_pc,"programs":programs,
            "presets":{"trial":{"file":"qc.json","on_load_slot":load.0,"manual":secondary}}
        }))?;
        let read = |name: &str| {
            files
                .get(name)
                .cloned()
                .context("trial has an external dependency")
        };
        let selected = resolve_collection(&index, Some("trial"), read)?
            .selected
            .context("missing trial rig")?;
        let replay = Installer::collection(&index, &target, read)?.rehearse(None)?;
        files.insert("collection.json".into(), index);
        let mut report = json!({"format":"rigzen.install-trial","version":1,"offline_only":true,
            "hardware_ready":false,"device_write_allowed":false,"destinations_verified_empty":false,
            "original_sha256":self.report["definition_sha256"],"original_pairings":first,
            "trial_pairings":selected.pairings,"qc_name":qc_name,"load_name":load.1,
            "manual_name":manual.map(|(_,name)|name),"rehearsal_id":replay.report["rehearsal_id"],
            "other_settings_match":true,"source_collection_unchanged":true,
            "files":files.iter().map(|(k,v)|(k,digest(v))).collect::<BTreeMap<_,_>>()});
        if let Some(scope) = &self.collection {
            report["collection_selection"] = scope.info();
        }
        report["trial_id"] = digest(&serde_json::to_vec(&report)?).into();
        Ok(Rehearsal { report, files })
    }
}
