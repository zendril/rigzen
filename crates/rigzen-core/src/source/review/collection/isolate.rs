//! Produce a small, independently resolvable collection without changing the
//! original preset, MIDI destinations or either H90 definition.
use super::{Files, Session, digest, resolve_collection, set_digest};
use crate::source::Rehearsal;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeSet;

impl Session {
    /// Keep precisely one preset and the unique programs it references.
    /// Parse and rebuild again using only the new in-memory file set.
    pub fn isolate(&self) -> Result<Rehearsal> {
        let binding = self
            .collection
            .as_ref()
            .context("select a collection preset to isolate")?;
        let index = &binding.index_name;
        let mut subset: Value = serde_json::from_slice(&binding.originals[index])?;
        let selected = &binding.key;
        let rows = subset["presets"]
            .as_object_mut()
            .context("missing original presets")?;
        rows.retain(|key, _| key == selected);
        ensure!(rows.len() == 1, "missing selected preset");
        let mut files = Files::new();
        let mut keep = |member: &Value| -> Result<()> {
            let name = member["file"].as_str().context("missing member filename")?;
            let bytes = binding
                .originals
                .get(name)
                .context("missing standalone definition")?;
            ensure!(
                files.insert(name.into(), bytes.clone()).is_none(),
                "reused member"
            );
            Ok(())
        };
        keep(&rows[selected])?;
        let mut slots = BTreeSet::new();
        if let Some(roles) = &self.source.pairings {
            slots.insert(roles.on_preset_load.slot);
            if let Some(other) = roles.manual {
                slots.insert(other.slot);
            }
        }
        let programs = subset["programs"]
            .as_array_mut()
            .context("missing program list")?;
        programs.retain(|p| {
            p["slot"]
                .as_u64()
                .and_then(|slot| u8::try_from(slot).ok())
                .is_some_and(|s| slots.contains(&s))
        });
        ensure!(programs.len() == slots.len(), "missing referenced program");
        for p in programs {
            keep(p)?;
        }
        let bytes = serde_json::to_vec_pretty(&subset)?;
        crate::check_size(&bytes)?;
        let replay = resolve_collection(&bytes, Some(selected), |name| {
            files
                .get(name)
                .cloned()
                .context("undeclared input in isolated preset")
        })?;
        let assembled = replay.selected.context("failed to isolate preset")?;
        ensure!(
            self.source.json()? == assembled.json()?,
            "isolated preset differs from original"
        );
        let rebuilt = assembled.build()?;
        ensure!(
            self.report == rebuilt.report,
            "isolated native settings changed"
        );
        files.insert(index.clone(), bytes);
        let hashes = files
            .iter()
            .map(|(n, b)| (n, digest(b)))
            .collect::<std::collections::BTreeMap<_, _>>();
        let mut report = json!({
            "format":"rigzen.isolated-source","version":1,"index":index,"preset":selected,
            "original_collection_sha256":binding.input_sha256,
            "definition_sha256":self.report["definition_sha256"],"pairings":self.report["pairings"],
            "dependencies":self.report["dependencies"],"blockers":self.report["blockers"],
            "program_slots":slots,"files":hashes,"output_sha256":set_digest(&files)?,
            "excluded_members":binding.originals.len()-files.len(),"standalone_rebuild_checked":true,
            "native_inputs_required":false,"offline_only":true,"hardware_ready":false,
            "device_write_allowed":false,"file_readback_verified":false,"git_history_verified":false
        });
        report["isolation_id"] = digest(&serde_json::to_vec(&report)?).into();
        Ok(Rehearsal { report, files })
    }
}
