//! Remap a logical H90 slot only in a new offline collection. A declared
//! manual pairing changes the index alone. It never creates a MIDI event.
use super::{Binding, Revision, Session, Source};
use crate::digest;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub(in crate::source::review) const FORMAT: &str = "rigzen.slot-remap";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Request {
    format: String,
    version: u8,
    input_sha256: String,
    preset: String,
    role: String,
    from: u8,
    to: u8,
}

impl Session {
    fn request(&self, to: u8) -> Result<Request> {
        let binding = self
            .collection
            .as_ref()
            .context("slot remapping requires a collection and preset")?;
        let pairs = self
            .source
            .pairings
            .as_ref()
            .context("selected preset has no program mapping")?;
        let (role, from) = if self.manual {
            (
                "manual",
                pairs.manual.context("missing manual program")?.slot,
            )
        } else {
            ("on_preset_load", pairs.on_preset_load.slot)
        };
        ensure!(
            (1..=99).contains(&to) && binding.report["programs"].get(to.to_string()).is_none(),
            "destination must be a different undeclared slot from 1 through 99"
        );
        let users = binding.report["programs"][from.to_string()]["users"]
            .as_array()
            .context("missing program uses")?;
        if users.iter().any(|u| u["role"] == "on_preset_load") {
            ensure!(
                u16::from(pairs.on_preset_load.first_pc) + u16::from(to) - 1 < 128,
                "destination is outside the declared program-change range"
            );
        }
        Ok(Request {
            format: FORMAT.into(),
            version: 1,
            input_sha256: binding.input_sha256.clone(),
            preset: binding.key.clone(),
            role: role.into(),
            from,
            to,
        })
    }

    pub fn remap_slot(&self, to: u8) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec_pretty(&self.request(to)?)?)
    }

    pub(in crate::source::review) fn review_remap(
        &self,
        input: Value,
    ) -> Result<(Value, Option<Revision>)> {
        let request: Request = serde_json::from_value(input.clone())?;
        ensure!(
            input == serde_json::to_value(self.request(request.to)?)?,
            "slot proposal has a different source, preset or role"
        );
        let binding = self.collection.as_ref().context("expected collection")?;
        let (output, differences) = binding.remap(request.from, request.to)?;
        let Revision::Collection { review, .. } = &output else {
            anyhow::bail!("expected collection output")
        };
        let mut plan = json!({"format":"rigzen.source-plan","version":1,"intent":FORMAT,
            "offline_only":true,"hardware_ready":false,"physical_slot_checked":false,
            "source":self.info(),"changes":differences.len(),"conflicts":0,
            "differences":differences,"collection_revision":review,"can_apply":true,
            "result_definition_sha256":review["result_definition_sha256"]});
        plan["plan_id"] = json!(digest(&serde_json::to_vec(&(
            "rigzen.slot-remap.v1",
            input,
            &plan
        ))?));
        Ok((plan, Some(output)))
    }
}

impl Binding {
    fn remap(&self, from: u8, to: u8) -> Result<(Revision, Vec<Value>)> {
        let mut files = self.originals.clone();
        let mut index: Value = serde_json::from_slice(&files[&self.index_name])?;
        let entry = index["programs"]
            .as_array_mut()
            .context("missing programs")?
            .iter_mut()
            .find(|p| p["slot"] == from)
            .context("missing source slot")?;
        entry["slot"] = json!(to);
        let first_pc = index["first_pc"].as_u64().context("missing first PC")?;
        let mut differences = vec![];
        for (preset, row) in index["presets"]
            .as_object_mut()
            .context("missing presets")?
        {
            if row["manual"]["slot"] == from {
                row["manual"]["slot"] = json!(to);
                differences.push(
                    json!({"preset":preset,"role":"manual","scene":row["manual"]["scene"],
                    "from_slot":from,"to_slot":to,"preset_midi_changed":false}),
                );
            } else if row["on_load_slot"] == from {
                row["on_load_slot"] = json!(to);
                let name = row["file"].as_str().context("missing QC file")?;
                let bytes = files.get_mut(name).context("missing QC member")?;
                let mut source = Source::parse(bytes)?;
                let q = source.qc.as_mut().context("missing QC preset")?;
                // Validated initially against the original binding and again
                // when the full revised set is resolved. Keep the sparse key.
                let (position, msg) = q
                    .midi
                    .on_load
                    .iter_mut()
                    .next()
                    .context("missing on-load PC")?;
                let old = msg.param3;
                let new = first_pc + u64::from(to) - 1;
                ensure!(
                    new < 128 && first_pc + u64::from(from) - 1 == u64::from(old),
                    "invalid program mapping"
                );
                msg.param3 = new as u32;
                differences.push(
                    json!({"preset":preset,"role":"on_preset_load","midi_index":position,
                    "channel":msg.channel,"from_slot":from,"to_slot":to,
                    "old_pc":old,"new_pc":new,"preset_midi_changed":true}),
                );
                *bytes = Source::assemble(source.qc, None, None, None, None)?.member(name)?;
            }
        }
        ensure!(!differences.is_empty(), "no linked program");
        let updated = serde_json::to_vec_pretty(&index)?;
        files.insert(self.index_name.clone(), updated);
        let result = self.checked_revision(files, None)?;
        Ok((result, differences))
    }
}
