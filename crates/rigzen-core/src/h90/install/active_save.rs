//! Persist only a verified working change in its current, uniquely bound slot.
//! A review never provides an import, rename, selection or generic MIDI tool.
use super::*;
use crate::h90::{
    Buffer,
    builder::{self, Ids},
    install::{Entry, packet, reidentify_meta},
    source::Definition,
    sysex::mix,
    tone::Tone,
};

pub struct ActiveSaveWrite(Vec<u8>);
impl ActiveSaveWrite {
    pub fn into_bytes(self) -> Vec<u8> {
        self.0
    }
}

pub struct ActiveSave<'a> {
    edited: &'a WorkingObservation,
    expected: Definition,
    review: Value,
    request: Option<ActiveSaveWrite>,
}

fn frame(slot: u8, name: &str) -> Result<Vec<u8>> {
    let msg = wire::frame_body(1, 0x31, builder::active_save(slot, name)?);
    let mut budget = 512;
    let (kind, body) = wire::decode(&msg, &mut budget)?;
    let b = Buffer(&body);
    let root = b.follow(0)?;
    let payload = b.payload(0x31)?;
    ensure!(
        kind == 0x31
            && msg[4] == 1
            && root == 12
            && b.has_shape(root, &[8, 12, 7, 8])?
            && b.has_shape(payload, &[8, 12, 4, 8])?
            && b.text(payload, 0)? == name
            && b.uint(payload, 1)? == u32::from(slot - 1)
            && body.len() == 48 + (name.len() + 1).next_multiple_of(4),
        "unexpected active H90 save encoding"
    );
    Ok(msg)
}

// Independently reconstruct every byte, including controller tables and
// opaque settings. Numeric spelling in the algorithm object can differ.
fn checked_entry(e: &Entry, definition: &Definition) -> Result<()> {
    ensure!(e.matches(definition), "unexpected saved H90 settings");
    let status = builder::encoding_evidence(definition, &e.ids, &e.raw)?;
    ensure!(
        matches!(
            status["status"].as_str(),
            Some("exact" | "algorithm_json_spelling_only")
        ),
        "unexplained saved H90 bytes, cannot verify preservation"
    );
    Ok(())
}

impl WorkingObservation {
    /// Both ends of the session must be complete. Require the same
    /// exact net changes even if many revisions were auditioned.
    pub fn active_save<'a>(
        &'a self,
        clean: &Self,
        tone: &Tone,
        start: &str,
        revision: usize,
    ) -> Result<ActiveSave<'a>> {
        let s = self.slot;
        ensure!(
            revision > 0 && !start.is_empty(),
            "missing H90 working session"
        );
        clean.inventory.require_known_start()?;
        clean.inventory.require_alternate(s)?;
        clean.same_target(self)?;
        ensure!(
            self.working.edit_marker == Some(1) && self.inventory.edit_marker == Some(1),
            "need a verified unsaved H90 edit"
        );
        let old = &self.inventory.entries[&s];
        let old_ids = old.ids.identities();
        ensure!(
            self.inventory
                .entries
                .iter()
                .all(|(slot, e)| *slot == s
                    || e.ids.identities().iter().all(|v| !old_ids.contains(v))),
            "H90 program or effect identity shared with another slot"
        );
        let mut expected = Definition::read(&old.raw)?;
        checked_entry(old, &expected)?;
        let check = self.tone_update(tone, None)?;
        ensure!(
            check.review()["can_apply"] == true
                && check.review()["changes"] == json!([])
                && check.review()["preserved"] == json!([]),
            "apply the exact accepted definition before saving"
        );
        let knobs = tone.requests(&expected)?;
        let changed = knobs
            .iter()
            .filter(|k| k.base != k.requested as f32)
            .collect::<Vec<_>>();
        ensure!(!changed.is_empty(), "no reviewed working changes to save");
        let binding = digest(&serde_json::to_vec(tone)?);
        clean
            .control_trial(&expected, &changed, &binding)?
            .check(self)?;
        self.saved_body(&old.ids)?;
        let mut controls = Vec::new();
        let mut updates = BTreeMap::new();
        for k in changed {
            let field = &k.model.controls[k.index];
            updates.insert(format!("{}.{}", k.side, field.key), k.requested);
            controls.push(json!({"control":format!("{}.{}",k.side,field.name),"from":k.base,"to":k.requested as u8}));
        }
        expected.set_controls(&updates.iter().map(|(k, v)| (k.as_str(), *v)).collect())?;
        let request = frame(s, &old.name)?;
        let mut review = json!({"format":"rigzen.h90.active_save","version":1,"experimental":true,
            "operation":"save_active_program","slot":s,"program":old.name,
            "revision":revision,"definition_id":binding,
            "previous_sha256":digest(&old.raw),"working_sha256":self.working_body,
            "request_sha256":digest(&request),"overwrite_active":true,"persistent_writes":1,
            "preserve_other_slots":98,"imports":0,"selections":0,"automatic_retry":false,
            "recall_verified":false,"hardware_acceptance_passed":false});
        if controls.len() == 1 {
            for key in ["control", "from", "to"] {
                review[key] = controls[0][key].take();
            }
        } else {
            review["changes"] = controls.into();
        }
        review["save_id"] = digest(&serde_json::to_vec(&(
            &review,
            start,
            clean.inventory.fingerprint()?,
            self.inventory.fingerprint()?,
            &self.list_body,
        ))?)
        .into();
        Ok(ActiveSave {
            edited: self,
            expected,
            review,
            request: Some(ActiveSaveWrite(request)),
        })
    }

    fn saved_body(&self, ids: &Ids) -> Result<String> {
        let b = Buffer(&self.working_data);
        let meta = b.required(b.required(b.payload(sysex::WORKING)?, 0)?, 0)?;
        let entry = &self.inventory.entries[&self.slot];
        let (actual, codes) = Ids::metadata(&b, meta)?;
        ensure!(
            actual == entry.ids && codes == entry.codes,
            "H90 working metadata differs from saved program"
        );
        let data = reidentify_meta(&self.working_data, meta, ids.identities())?;
        // Nothing may move during a save except identities and the edit marker.
        Ok(mix::observe(&data, &[])?.rest)
    }
}

impl ActiveSave<'_> {
    pub fn review(&self) -> &Value {
        &self.review
    }

    pub fn authorize(
        &mut self,
        id: &str,
        slot: u8,
        fresh: &WorkingObservation,
    ) -> Result<ActiveSaveWrite> {
        ensure!(
            id == self.review["save_id"] && slot == self.edited.slot,
            "active H90 save requires its own approval and exact displayed slot"
        );
        self.edited.same_target(fresh)?;
        ensure!(
            self.edited.working_body == fresh.working_body,
            "working program changed before H90 save"
        );
        self.request.take().context("H90 save already claimed")
    }

    pub fn verify(&self, after: &WorkingObservation, events: &[u8]) -> Result<Value> {
        let before = self.edited;
        let s = before.slot;
        let a = &before.inventory;
        let b = &after.inventory;
        ensure!(
            s == after.slot
                && a.profile == b.profile
                && a.list == b.list
                && a.name == b.name
                && b.entries.len() == 99
                && a.entries
                    .iter()
                    .all(|(i, e)| *i == s || b.entries.get(i) == Some(e)),
            "H90 device, selection or other saved program changed"
        );
        b.require_known_start()?;
        b.require_alternate(s)?;
        let old = &a.entries[&s];
        let new = &b.entries[&s];
        a.catalog.check(&new.ids, new.codes)?;
        new.ids.ensure_fresh(&a.reserved())?;
        checked_entry(new, &self.expected)?;
        ensure!(
            before.saved_body(&old.ids)? == after.saved_body(&old.ids)?
                && before.working.controls == after.working.controls
                && before.working.tables.mappings == after.working.tables.mappings,
            "unrelated working controls, assignments or properties changed during save"
        );

        crate::check_size(events)?;
        let mut frames = events.split_inclusive(|c| *c == 0xf7);
        packet::check_response(
            frames.next().context("missing H90 slot notification")?,
            &a.list,
            s,
            old,
            new,
        )?;
        let mut budget = crate::MAX_INPUT_BYTES;
        let (kind, mut event) = wire::decode(
            frames
                .next()
                .context("missing H90 active program notification")?,
            &mut budget,
        )?;
        ensure!(
            kind == 0x17 && frames.next().is_none(),
            "unexpected H90 save events"
        );
        sysex::recall::check_working_event(&mut event, &after.working_data)?;
        let mut result = json!({"format":"rigzen.h90.active_save_result","version":1,"slot":s,
            "save_id":self.review["save_id"],"saved_sha256":digest(&new.raw),
            "observed_sha256":b.fingerprint()?,"events_sha256":digest(events),
            "saved_readback_verified":true,"working_readback_verified":true,"other_slots_unchanged":98,
            "assignments_unchanged":true,"automatic_retry":false,
            "recall_verified":false,"hardware_acceptance_passed":false});
        if self.review["control"] == "A.Mix" {
            result["mix_percent"] = self.review["to"].clone();
        } else if self.review["changes"].is_array() {
            result["changes"] = self.review["changes"].clone();
        } else {
            result["control"] = self.review["control"].clone();
            result["value"] = self.review["to"].clone();
        }
        Ok(result)
    }
}

#[cfg(test)]
#[path = "revision_tests.rs"]
mod revisions;

#[cfg(test)]
mod tests {
    use super::super::tests::{mix_sample, model};
    use super::*;
    use crate::h90::install::catalog::synthetic;
    use flate2::{Compression, write::ZlibEncoder};
    use std::io::Write;

    fn revision(value: u8) -> Result<Tone> {
        Tone::parse(&serde_json::to_vec(
            &json!({"format":"rigzen.h90","version":1,"mode":"working",
            "a":{"algorithm":"Room","controls":{"Mix":value}}}),
        )?)
    }

    fn complete(edited: &WorkingObservation, value: f64) -> Result<(WorkingObservation, Vec<u8>)> {
        let old = &edited.inventory.entries[&99];
        let mut d = Definition::read(&old.raw)?;
        let mix_key =
            if d.a.algorithm.as_ref().unwrap().code == crate::h90::install::catalog::ROTARY {
                "A.mmis"
            } else {
                "A.mmix"
            };
        d.set_controls(&BTreeMap::from([(mix_key, value)]))?;
        complete_definition(edited, d)
    }

    pub(super) fn complete_definition(
        edited: &WorkingObservation,
        d: Definition,
    ) -> Result<(WorkingObservation, Vec<u8>)> {
        let mut p = edited.inventory.clone();
        let old = p.entries[&99].clone();
        let mut ids = old.ids.clone();
        ids.program = synthetic("next-program");
        ids.sides = [synthetic("next-a"), synthetic("next-b")];
        let new = Entry::decode(builder::build_with(&d, &ids)?.into())?;
        let mut events = packet::simulated_response(&p.list, 99, &old, &new)?;
        p.entries.insert(99, new);
        let mut after = model(p.clone(), None, None)?;
        after.inventory = after.inventory.with_profile(p.profile.unwrap())?;
        let mut published = after.working_data.clone();
        let b = Buffer(&published);
        let at = b.field_pos(b.follow(0)?, 0, 1)?.unwrap();
        published[at] = 0x17;
        let mut zip = ZlibEncoder::new(Vec::new(), Compression::default());
        zip.write_all(&published)?;
        events.extend(wire::frame_body(3, 0x17, zip.finish()?));
        Ok((after, events))
    }

    #[test]
    fn one_complete_document_covers_creation_revision_save_and_zero_write_reapply() -> Result<()> {
        use crate::{
            h90::{install::device::tests::guarded_program, tone::EXAMPLE},
            source::{Installer, Source},
        };
        let spring = r#"format: rigzen.h90
version: 1
name: Example
a:
  algorithm: Spring
  controls: {Mix: 24}
  assignments: {Tremolo Speed: {expression: [0, 1]}}
"#;
        let rotary = r#"format: rigzen.h90
version: 1
name: Example
a:
  algorithm: Rotary
  controls: {Mix: 24, Mod Source: Sine, Mod Rate: 0.125}
  assignments: {Horn Speed: {expression: [0, 1]}}
b:
  algorithm: Spring
  controls: {Mix: 40}
  assignments: {Tremolo Speed: {expression: [1, 0]}}
"#;
        let mut wire = None;
        for (algorithm, source_text) in [("Room", EXAMPLE), ("Spring", spring), ("Rotary", rotary)]
        {
            let initial = Tone::parse(source_text.as_bytes())?;
            let check = initial.check()?;
            let eligible = &check["working"]["eligible_for_preview"];
            assert!(eligible.as_array().unwrap().contains(&json!("A.Mix")));
            if algorithm == "Rotary" {
                assert!(eligible.as_array().unwrap().contains(&json!("B.Mix")));
            }
            let mut data = serde_json::to_value(&initial)?;
            data["a"]["controls"]["Mix"] = json!(26);
            let t = Tone::parse(&serde_json::to_vec(&data)?)?;
            let inventory = guarded_program(&initial.definition()?).context(algorithm)?;
            let observation = |marker, mix| -> Result<WorkingObservation> {
                let mut obs = model(inventory.clone(), marker, mix)?;
                obs.inventory = obs
                    .inventory
                    .with_profile(inventory.profile.clone().unwrap())?;
                Ok(obs)
            };
            let before = observation(None, None)?;
            let edited = observation(Some(1), Some(26.))?;
            let update = before.tone_update(&t, None)?;
            assert_eq!(update.review()["working_edits"], 1);
            if algorithm != "Room" {
                assert_eq!(update.review()["changes"][0]["hardware_verified"], false);
                assert!(before.tone_update(&revision(26)?, None).is_err());
            }
            if algorithm == "Rotary" {
                let mut wrong = data.clone();
                wrong["b"]["controls"]["Mix"] = json!(39.5);
                let blocked = Tone::parse(&serde_json::to_vec(&wrong)?)?;
                let rejected = before.tone_update(&blocked, None)?;
                assert_eq!(rejected.review()["working_edits"], 0);
                assert_eq!(rejected.review()["blockers"][0]["side"], "B");
                assert!(rejected.approved("").is_err());
            }
            let id = update.review()["preview_id"].as_str().unwrap().to_owned();
            let mut trial = update.approved(&id)?.unwrap();
            assert_eq!(trial.review()["algorithm"], algorithm);
            let edit_id = trial.review()["edit_id"].as_str().unwrap().to_owned();
            let frame = trial.authorize(&edit_id, &before)?.into_bytes();
            assert_eq!(&frame, wire.get_or_insert_with(|| frame.clone()));
            let response = builder::mix_events(&before.working.id, 99, 26);
            trial.verify(&edited, &response)?;
            assert_eq!(
                edited.tone_update(&t, Some((&before, &initial)))?.review()["working_edits"],
                0
            );
            let save = edited.active_save(&before, &t, "bound", 2)?;
            let (after, events) = complete(&edited, 26.)?;
            assert!(save.verify(&after, &events)?["saved_readback_verified"] == true);
            let source = Source::parse(t.yaml()?.as_bytes())?;
            let installer = Installer::source(&source, &Default::default(), Some(99))?;
            assert!(after.inventory.entries[&99].matches(&t.definition()?));
            assert!(!after.inventory.entries[&99].matches(&initial.definition()?));
            // No selection is necessary or permitted while it remains active.
            assert!(installer.h90_selection(&after.inventory, 99).is_err());
            assert_eq!(after.tone_update(&t, None)?.review()["working_edits"], 0);
        }
        Ok(())
    }

    #[test]
    fn active_save_checks_slot_authority_and_independent_readback() -> Result<()> {
        let clean = mix_sample(None, None)?;
        let current = mix_sample(Some(1), Some(15.))?;
        let mut pending = current.active_save(&clean, &revision(15)?, "one", 1)?;
        let id = pending.review()["save_id"].as_str().unwrap().to_owned();
        assert!(pending.authorize("one", 99, &current).is_err());
        assert!(pending.authorize(&id, 98, &current).is_err());
        assert!(pending.authorize(&id, 99, &clean).is_err());
        let request = pending.authorize(&id, 99, &current)?.into_bytes();
        assert!(pending.authorize(&id, 99, &current).is_err());
        assert_eq!(request[7], 0x31);
        let mut budget = 512;
        let (_, body) = wire::decode(&request, &mut budget)?;
        assert_eq!(u32::from_le_bytes(body[40..44].try_into()?), 98);
        assert!(body[48..].starts_with(clean.working.name.as_bytes()));
        let (mut after, events) = complete(&current, 15.)?;
        let proof = pending.verify(&after, &events)?;
        assert_eq!(proof["saved_readback_verified"], true);
        assert_eq!(proof["other_slots_unchanged"], 98);
        assert_eq!(proof["recall_verified"], false);
        assert!(pending.verify(&after, &events[..events.len() - 1]).is_err());
        assert!(
            pending
                .verify(&after, &[events.as_slice(), &[0xf7]].concat())
                .is_err()
        );
        assert!(pending.verify(&current, &events).is_err());
        let (wrong, reply) = complete(&current, 16.)?;
        assert!(pending.verify(&wrong, &reply).is_err());
        assert!(pending.verify(&after, &reply).is_err());
        after
            .inventory
            .entries
            .insert(5, after.inventory.entries[&99].clone());
        assert!(pending.verify(&after, &events).is_err());
        Ok(())
    }

    #[test]
    fn the_save_is_blocked_before_dispatch_when_the_session_does_not_explain_the_edit() -> Result<()>
    {
        let clean = mix_sample(None, None)?;
        let current = mix_sample(Some(1), Some(15.))?;
        let t = revision(15)?;
        assert!(clean.active_save(&clean, &revision(14)?, "one", 1).is_err());
        assert!(current.active_save(&current, &t, "one", 1).is_err());
        assert!(
            current
                .active_save(&clean, &revision(16)?, "one", 1)
                .is_err()
        );
        let mut changed = mix_sample(Some(1), Some(15.))?;
        changed.working.controls[1].object.push('x');
        assert!(changed.active_save(&clean, &t, "one", 1).is_err());
        let first = current.active_save(&clean, &t, "one", 1)?;
        let later = current.active_save(&clean, &t, "one", 2)?;
        assert_ne!(first.review()["save_id"], later.review()["save_id"]);
        for (slot, name) in [(1, "First"), (100, "Other"), (2, ""), (3, "Bad\nName")] {
            assert!(frame(slot, name).is_err());
        }
        for name in ["A", "AB", "ABC", "ABCD", "Control Center"] {
            frame(2, name)?;
        }
        Ok(())
    }
}
