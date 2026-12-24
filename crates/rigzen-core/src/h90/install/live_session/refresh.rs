//! Read-only observation of changes outside Rigzen. Protect the first
//! approved state of each control until an exact manual reversal is seen.
use super::{LiveSession, Target, WorkingObservation, wire_live};
use crate::digest;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Clone)]
struct Protected {
    approved: wire_live::Sample,
    current: wire_live::Sample,
}

#[derive(Clone, Default)]
pub(super) struct Manual(BTreeMap<[u32; 3], Protected>);

impl Manual {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn protects(&self, target: &Target) -> bool {
        self.0.contains_key(&target.address)
    }

    pub(super) fn approved(&self, target: &Target) -> Option<(f32, f32)> {
        let state = self.0.get(&target.address)?;
        Some((state.approved.row.value, state.current.row.value))
    }

    pub(super) fn controls(&self, targets: &[Target]) -> Vec<Value> {
        targets.iter().filter_map(|target| {
            let state = self.0.get(&target.address)?;
            let mut entry = json!({
                "side":target.side, "control":target.control, "algorithm":target.algorithm,
                "unit":target.unit, "current":state.current.row.value, "approved":state.approved.row.value
            });
            if let Some(position) = state.approved.row.position {
                entry["approved_position"] = json!(position);
                entry["current_position"] = json!(state.current.row.position);
            }
            Some(entry)
        }).collect()
    }

    fn record(&mut self, old: wire_live::Sample, new: wire_live::Sample) -> Result<bool> {
        let address = new.row.address;
        let approved = match self.0.remove(&address) {
            Some(state) => {
                ensure!(
                    state.current.matches(&old),
                    "manual H90 control changed since its observation"
                );
                state.approved
            }
            None => old,
        };
        if new.matches(&approved) {
            return Ok(false);
        }
        ensure!(
            new.row.value != approved.row.value,
            "H90 manual reversal did not restore the exact approved position and display"
        );
        self.0.insert(
            address,
            Protected {
                approved,
                current: new,
            },
        );
        Ok(true)
    }
}

impl LiveSession {
    /// Record one independently captured working state. The observation
    /// cannot authorize a write or establish who made a change.
    pub fn refresh(&mut self, after: WorkingObservation) -> Result<Value> {
        ensure!(
            !self.restore_only,
            "restore the interrupted H90 revision before refresh"
        );
        self.current.same_target(&after)?;
        ensure!(
            after.inventory.entries.len() == 99
                && after.inventory.manifest.is_some()
                && after.inventory.list == self.current.inventory.list
                && after.inventory.name == self.current.inventory.name
                && after.inventory.working == Some(self.current.slot)
                && after.working.slot == u32::from(self.current.slot)
                && after.inventory.edit_marker == after.working.edit_marker
                && after.working_body == digest(&after.working_data),
            "invalid H90 refresh inventory or working observation"
        );
        let edits = wire_live::manual_changes(&self.current.working_data, &after.working_data)?;
        let marker = if edits.is_empty() {
            self.current.working.edit_marker
        } else {
            Some(1)
        };
        ensure!(
            after.working.edit_marker == marker,
            "expected an H90 edit marker for a manual change"
        );

        // Build the full next state separately. A later unsupported control
        // or an invalid receipt must not commit an earlier valid change.
        let mut manual = self.manual.clone();
        let mut changes = Vec::new();
        for (old, new) in edits {
            let address = new.row.address;
            let target = self
                .targets
                .iter()
                .find(|t| t.address == address)
                .context("manual edit outside the available H90 controls")?;
            let observed = after
                .working
                .controls
                .iter()
                .find(|c| c.address == address)
                .context("missing manual H90 working control")?;
            self.additional_target(target, f64::from(new.row.value))
                .unwrap_or(target)
                .validate_observation(&new.row, observed)?;
            if new.row.value == target.current {
                ensure!(
                    new.matches_original(&self.baseline)?,
                    "H90 control differs from its original position or display"
                );
            }
            let (from, to) = (old.row.value, new.row.value);
            let protected = manual.record(old, new)?;
            changes.push(json!({
                "side":target.side, "algorithm":target.algorithm, "control":target.control,
                "unit":target.unit, "from":from, "to":to, "protected":protected
            }));
        }
        let mut report = json!({
            "format":"rigzen.h90.live-refresh","version":1,"slot":self.current.slot,
            "selection_id":self.selection,"revision_id":self.chain,
            "changed_count":changes.len(),"changes":changes,
            "manual_controls":manual.controls(&self.targets),
            "saved_programs_unchanged":99,"device_writes":0,"edit_marker":after.working.edit_marker,
            "before_sha256":self.current.inventory.fingerprint()?,
            "after_sha256":after.inventory.fingerprint()?,
            "working_sha256":after.working_body
        });
        let id = digest(&serde_json::to_vec(&report)?);
        report["result_id"] = json!(id);
        self.rechecked_revision = (changes.is_empty()
            && self.current.working_data == after.working_data
            && self.current.list_body == after.list_body
            && report["before_sha256"] == report["after_sha256"])
            .then(|| self.chain.clone());
        self.chain = id;
        self.manual = manual;
        self.current = after;
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{LiveChange, LiveRequest, LiveTone, tests::Rig};
    use super::*;
    use crate::h90::{Buffer, builder, sysex::wire};

    const MIX: [u32; 3] = [0, 6, 0];
    const SIZE: [u32; 3] = [0, 6, 2];

    fn changes(values: &[(&str, f64)]) -> LiveRequest {
        LiveRequest::Change {
            changes: values
                .iter()
                .map(|(name, n)| LiveChange {
                    side: 'A',
                    control: (*name).into(),
                    value: *n,
                })
                .collect(),
        }
    }

    fn tone(session: &LiveSession) -> Result<LiveTone> {
        LiveTone::parse(session.tone()?["yaml"].as_str().unwrap().as_bytes())
    }

    #[test]
    fn recorded_reads_are_deterministic_and_expire_prior_reviews() -> Result<()> {
        let rig = Rig::new()?;
        let mut session = rig.session()?;
        let mut replay = rig.session()?;
        let mut preview = session.plan(&changes(&[("Mix", 21.)]))?;
        let key = preview.review()["edit_id"].as_str().unwrap().to_owned();
        let previous = session.controls()?;
        assert!(previous.get("manual_controls").is_none());
        let report = session.refresh(rig.session()?.current)?;
        assert_eq!(report, replay.refresh(rig.session()?.current)?);
        assert_eq!(report["format"], "rigzen.h90.live-refresh");
        assert_eq!(report["selection_id"], previous["selection_id"]);
        assert_eq!(report["revision_id"], previous["revision_id"]);
        assert_ne!(report["result_id"], report["revision_id"]);
        assert_eq!(report["changed_count"], 0);
        assert_eq!(report["saved_programs_unchanged"], 99);
        assert_eq!(report["device_writes"], 0);
        assert_eq!(session.controls()?["revision_id"], report["result_id"]);
        assert!(session.controls()?.get("manual_controls").is_none());
        assert!(
            preview
                .authorize(&session, &key, &rig.session()?.current)
                .is_err()
        );
        let hand = rig.marked(&[(MIX, 21.)])?;
        let next = session.refresh(rig.read(&hand)?)?;
        assert_eq!(next, replay.refresh(rig.read(&hand)?)?);
        assert_eq!(next["revision_id"], report["result_id"]);
        assert_eq!(next["changed_count"], 1);
        let repeated = session.refresh(rig.read(&hand)?)?;
        assert_eq!(repeated["changed_count"], 0);
        assert_eq!(repeated["manual_controls"], next["manual_controls"]);
        assert_ne!(repeated["result_id"], next["result_id"]);
        Ok(())
    }

    #[test]
    fn protects_hand_edits_across_tone_import_and_unrelated_reviewed_changes() -> Result<()> {
        let rig = Rig::new()?;
        let mut session = rig.session()?;
        let clean = tone(&session)?;
        let hand = rig.marked(&[(MIX, 21.)])?;
        let report = session.refresh(rig.read(&hand)?)?;
        assert_eq!(
            report["manual_controls"],
            session.controls()?["manual_controls"]
        );
        let item = &report["manual_controls"][0];
        assert_eq!(item["control"], "Mix");
        assert_eq!(item["approved"], 16.);
        assert_eq!(item["current"], 21.);
        assert_eq!(item["approved_position"], 16. / 128.);
        let current = tone(&session)?;
        for t in [&clean, &current] {
            let request = session.tone_request(t)?;
            assert!(session.plan(&request)?.is_empty());
        }
        let restored = rig.session()?;
        let request = restored.tone_request(&current)?;
        assert_eq!(restored.plan(&request)?.len(), 1);
        let mut conflicting = session.tone()?["definition"].clone();
        conflicting["settings"][0]["value"] = 22.into();
        assert!(
            session
                .tone_request(&LiveTone::parse(&serde_json::to_vec(&conflicting)?)?)
                .is_err()
        );
        assert!(
            session
                .plan(&changes(&[("Size", 32.), ("Mix", 16.)]))
                .is_err()
        );
        assert!(session.plan(&LiveRequest::Restore {}).is_err());
        let mut plan = session.plan(&changes(&[("Mix", 21.), ("Size", 32.)]))?;
        assert_eq!(plan.len(), 1);
        assert_eq!(plan.review()["steps"][0]["control"], "Size");
        let next = rig.marked(&[(MIX, 21.), (SIZE, 32.)])?;
        plan.observe(&rig.events(SIZE, 32), &next, None)?;
        plan.finish(&mut session, rig.read(&next)?)?;
        assert_eq!(
            report["manual_controls"],
            session.controls()?["manual_controls"]
        );
        assert_eq!(
            session.tone()?["definition"]["settings"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        let released = session.refresh(rig.read(&rig.marked(&[(SIZE, 32.)])?)?)?;
        assert_eq!(released["changes"][0]["protected"], false);
        assert!(session.controls()?.get("manual_controls").is_none());
        assert_eq!(session.plan(&LiveRequest::Restore {})?.len(), 1);
        Ok(())
    }

    #[test]
    fn several_hand_edits_keep_the_last_machine_approved_value_until_exact_return() -> Result<()> {
        let rig = Rig::new()?;
        let mut session = rig.session()?;
        let mut plan = session.plan(&changes(&[("Mix", 21.)]))?;
        let approved = rig.marked(&[(MIX, 21.)])?;
        plan.observe(&rig.events(MIX, 21), &approved, None)?;
        plan.finish(&mut session, rig.read(&approved)?)?;
        // The hand edit happens to match the clean selection. It is still
        // distinct from the last machine-approved sound.
        session.refresh(rig.read(&rig.marked(&[])?)?)?;
        assert!(session.restored().is_err());
        assert!(session.plan(&LiveRequest::Restore {}).is_err());
        assert!(
            session
                .plan(&LiveRequest::Exercise {
                    changes: vec![LiveChange {
                        side: 'A',
                        control: "Size".into(),
                        value: 32.
                    }]
                })
                .is_err()
        );
        assert!(session.plan(&changes(&[("Mix", 16.)]))?.is_empty());
        assert!(session.plan(&changes(&[("Mix", 21.)])).is_err());
        let multiple = rig.marked(&[(MIX, 23.), (SIZE, 32.)])?;
        let report = session.refresh(rig.read(&multiple)?)?;
        assert_eq!(report["changed_count"], 2);
        assert_eq!(report["manual_controls"][0]["approved"], 21.);
        assert_eq!(report["manual_controls"][1]["approved"], 40.);
        let one = session.refresh(rig.read(&rig.marked(&[(MIX, 23.)])?)?)?;
        assert_eq!(one["manual_controls"].as_array().unwrap().len(), 1);
        let before = session.controls()?;
        for bad in [
            with_mix_field(&rig, 1, &0.2f32.to_le_bytes())?,
            with_mix_field(&rig, 2, b"21 ")?,
        ] {
            assert!(session.refresh(bad).is_err());
            assert_eq!(session.controls()?, before);
        }
        session.refresh(rig.read(&approved)?)?;
        assert!(session.controls()?.get("manual_controls").is_none());
        assert_eq!(session.plan(&LiveRequest::Restore {})?.len(), 1);
        Ok(())
    }

    // Change a linked property of the synthetic 21% Mix without changing
    // its primary scalar. Both snapshots remain independently decodable.
    fn with_mix_field(rig: &Rig, key: u32, bytes: &[u8]) -> Result<WorkingObservation> {
        let raw = rig.marked(&[(MIX, 21.)])?;
        let mut frames = raw.split_inclusive(|b| *b == 0xf7);
        let list = frames.next().unwrap();
        let mut budget = crate::MAX_INPUT_BYTES;
        let (_, mut body) = wire::decode(frames.next().unwrap(), &mut budget)?;
        let b = Buffer(&body);
        let program = b.required(b.payload(0x15)?, 0)?;
        let row = b
            .tables(program, 1, 1024)?
            .into_iter()
            .find(|&r| b.byte(r, 1).unwrap() == 6 && b.uint(r, 2).unwrap() == 0)
            .unwrap();
        let prop = b
            .tables(row, 3, 128)?
            .into_iter()
            .find(|&p| b.uint(p, 0).unwrap() == key)
            .unwrap();
        let cell = b.required(prop, 2)?;
        let pos = if key == 1 {
            b.field_pos(cell, 0, 4)?.unwrap()
        } else {
            b.required(cell, 0)? + 4
        };
        body[pos..pos + bytes.len()].copy_from_slice(bytes);
        rig.read(&[list.to_vec(), wire::frame_body(1, 0x15, body)].concat())
    }

    #[test]
    fn refresh_is_atomic_for_drift_unmarked_mapped_or_unreproducible_settings() -> Result<()> {
        let rig = Rig::new()?;
        let mut session = rig.session()?;
        let previous = session.controls()?;
        let raw = rig.marked(&[(MIX, 21.)])?;
        let mut other_program = rig.read(&raw)?;
        other_program
            .inventory
            .entries
            .insert(2, other_program.inventory.entries[&99].clone());
        let mut other_device = rig.read(&raw)?;
        other_device.inventory.profile = None;
        let mut metadata = rig.read(&raw)?;
        *metadata.working_data.last_mut().unwrap() ^= 1;
        metadata.working_body = digest(&metadata.working_data);
        let p = &session.current.inventory;
        let slot = session.current.slot;
        let unmarked = builder::working_recall(
            &p.list,
            p.entries.values().map(|e| (&e.ids, e.name.as_str())),
            &p.entries[&slot].raw,
            slot,
            None,
            &[(MIX, 21.)],
            |_| {},
        )?;
        for bad in [
            other_program,
            other_device,
            metadata,
            rig.read(&unmarked)?,
            rig.read(&rig.marked(&[])?)?,
            rig.read(&rig.marked(&[(MIX, 21.), (SIZE, 32.25)])?)?,
            rig.read(&rig.marked(&[(MIX, 21.), ([0, 6, 1], 2.)])?)?,
            with_mix_field(&rig, 2, b" 22")?,
            with_mix_field(&rig, 1, &(16.0f32 / 128.).to_le_bytes())?,
        ] {
            assert!(session.refresh(bad).is_err());
            assert_eq!(session.controls()?, previous);
        }
        session.refresh(rig.read(&raw)?)?;
        Ok(())
    }
}
