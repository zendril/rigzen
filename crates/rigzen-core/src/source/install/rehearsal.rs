//! Rehearse the whole selection in isolated stores. Pairings are evaluated
//! from recalled QC MIDI and saved H90 programs after all creates finish.
use super::{Installer, Rehearsal};
use crate::{
    h90,
    qc::source::{Definition, install},
    source::Pairings,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeMap;

impl Installer {
    pub(super) fn exercise_pairing(
        &self,
        key: &str,
        q: &Definition,
        programs: &BTreeMap<u8, Vec<u8>>,
    ) -> Result<Value> {
        let pairs: Option<Pairings> = serde_json::from_value(self.pairings[key].clone())?;
        let Some(binding) = pairs else {
            let unbound = !q.midi.on_load.is_empty()
                || !q.midi.general.is_empty()
                || !q.midi.general_v2.is_empty();
            return Ok(
                json!({"status":if unbound{"external_midi_target_unresolved"}else{"no_pairing"},"verified_on_device":false}),
            );
        };
        let read = |slot: u8| -> Result<()> {
            let bytes = programs
                .get(&slot)
                .context("H90 destination was never saved")?;
            let d = h90::source::Definition::read(bytes)?;
            ensure!(
                self.programs.get(&slot) == Some(&d),
                "H90 recalled a different source"
            );
            Ok(())
        };
        let load = binding.on_preset_load;
        let actual = Pairings::from_preset(q, load, binding.manual)?;
        ensure!(
            json!(actual) == json!(binding),
            "QC pairing changed during installation"
        );
        let pc = q
            .midi
            .on_load
            .get(&binding.midi_index)
            .context("QC lost the preset-load message")?;
        let slot = u8::try_from(pc.param3)?
            .checked_sub(load.first_pc)
            .and_then(|s| s.checked_add(1))
            .context("PC outside H90 mapping")?;
        ensure!(
            slot == load.slot && pc.channel == u32::from(load.channel),
            "unexpected H90 program mapping"
        );
        read(slot)?;
        let mut state = json!({
            "status":"simulated","verified_on_device":false,
            "on_preset_load":{"scene":q.default_scene,"channel":pc.channel,"program_change":pc.param3,
                 "first_pc":load.first_pc,"slot":slot,"recalled_program_matches":true}
        });
        if let Some(manual) = binding.manual {
            ensure!(
                q.scenes.contains_key(&manual.scene) && manual.slot != slot,
                "manual scene target unavailable"
            );
            // The on-load table fires only on load. A scene alone is not
            // evidence of any CC/PC delivery to the real pedal.
            read(manual.slot)?;
            state["manual"] = json!({"scene":manual.scene,"slot_before_manual_selection":slot,
                "slot":manual.slot,"selection":"manual","recalled_program_matches":true,
                "scene_midi_observed":false});
        }
        Ok(state)
    }

    pub fn rehearse(&self, position: Option<u8>) -> Result<Rehearsal> {
        ensure!(
            position.is_none() || self.presets.len() == 1,
            "a simulation position requires exactly one QC preset"
        );
        let mut reports = BTreeMap::new();
        let mut files = BTreeMap::new();
        let (h90, programs) = if self.programs.is_empty() {
            (Value::Null, BTreeMap::new())
        } else {
            let saved = h90::install::rehearse(&self.fingerprint, &self.programs)?;
            (saved.report, saved.programs)
        };
        let mut setlist = install::Setlist::default();
        let mut slots = BTreeMap::new();
        for (n, (key, q)) in self.presets.iter().enumerate() {
            let slot = position.unwrap_or(u8::try_from(n)?);
            let result = setlist
                .install(slot, q)
                .with_context(|| format!("QC simulation position {slot}"))?;
            let stem = format!("qc-{slot:03}");
            let actions = format!("{stem}-operations.json");
            let native = format!("{stem}-simulated.pb");
            let mut report = result.review;
            report["operations_file"] = json!(actions);
            report["grid_file"] = json!(native);
            report["dependencies"] = q.dependencies()?;
            reports.insert(key, report);
            files.insert(actions, result.operations);
            files.insert(native, result.bytes);
            slots.insert(key, slot);
        }
        // Replay every reference after the last save. A later preset must
        // not replace an earlier slot or change a shared program.
        for (key, slot) in slots {
            let recalled = setlist.recall(slot)?;
            let mut fresh = Definition::read(&recalled)?;
            let expected = &self.presets[key];
            expected.check_readback(&mut fresh)?;
            ensure!(
                expected.encode()? == recalled,
                "simulated saved QC preset changed"
            );
            let report = reports.get_mut(key).context("missing QC receipt")?;
            report["pairings"] = self.exercise_pairing(key, &fresh, &programs)?;
            report["verified_after_all_creates"] = true.into();
        }
        for (slot, program) in programs {
            files.insert(format!("h90-{slot:02}-simulated.pgm90"), program);
        }
        let mut blockers = BTreeMap::new();
        if !self.presets.is_empty() {
            blockers.insert("qc", install::hardware_gaps());
        }
        if !self.programs.is_empty() {
            blockers.insert(
                "h90",
                json!([
                    "physical_identity_and_firmware",
                    "unrelated_reference_dependencies",
                    "fresh_reviewed_playlist_and_clean_working_state",
                    "authorized_import_and_saved_readback",
                    "separate_physical_recall"
                ]),
            );
        }
        if self
            .pairings
            .as_object()
            .is_some_and(|items| items.values().any(|v| !v.is_null()))
        {
            blockers.insert(
                "pairings",
                json!([
                    "physical_midi_channel_and_map",
                    "on_load_and_manual_selection"
                ]),
            );
        }
        let mut out = Rehearsal {
            files,
            report: json!({
                "format":"rigzen.install-rehearsal","version":1,"offline_only":true,"hardware_ready":false,
                "source_sha256":self.fingerprint,"firmware":self.firmware,
                "qc":reports,"h90":h90,"hardware_blockers":blockers,"device_access":false,
                "simulation":{"initial_qc_presets":0,"initial_h90_programs":0,
                    "qc_creates":self.presets.len(),"h90_imports":self.programs.len(),
                    "complete":true,"hardware_acceptance_passed":false},
            }),
        };
        self.annotate(&mut out.report);
        out.seal()?;
        Ok(out)
    }
}
