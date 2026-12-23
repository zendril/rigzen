//! One separately authorized import of a library draft. Select by the
//! target's effect references, including effects without a legacy code.
use super::{
    CaptureStep, Delivery, Entry, Ids, LiveSaved, LiveSession, Playlist, Submission, fresh_id,
    packet, reidentify, synthetic,
};
use crate::{
    digest,
    h90::{
        factory::Library,
        tone::{NativeDraft, NativeLibrary},
    },
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// One complete playlist and exact definition. Only a verified live
/// session can bind an import to a marked working program.
pub struct LibraryCreation<'a> {
    target: &'a Playlist,
    live: Option<&'a LiveSession>,
    slot: u8,
    draft: NativeDraft,
    reserved: BTreeSet<String>,
    candidate: Entry,
    preview: Value,
}

pub struct LibraryPermit<'a>(LibraryCreation<'a>);

impl NativeDraft {
    /// Compare an already stored program with this draft. This checks no
    /// transition, working state, recall or history of the three identities.
    pub fn verify_saved_for(&self, playlist: &Playlist, slot: u8) -> Result<Value> {
        let profile = playlist.device_profile()?;
        let entry = playlist.entries.get(&slot).context("invalid H90 slot")?;
        ensure!(
            playlist.manifest.is_some() && !entry.blank && playlist.aliases(slot) == [slot],
            "expected a unique saved H90 program on a verified target"
        );
        let mut reserved = BTreeSet::from([playlist.list.clone()]);
        profile.reserve(&mut reserved);
        for (&other, item) in &playlist.entries {
            if other != slot {
                item.ids.reserve(&mut reserved);
            }
        }
        entry.ids.ensure_fresh(&reserved)?;
        let expected = self.build_with(profile, &entry.ids)?;
        self.verify_saved(profile, &expected, &entry.raw)?;
        Ok(json!({"slot":slot,"saved_sha256":digest(&entry.raw),
            "draft_sha256":self.report["native_sha256"],"algorithms":self.names,
            "saved_file_matches":true,"recall_verified":false}))
    }
}

impl<'a> LibraryCreation<'a> {
    /// Supply an existing candidate on every reopen. Allocate three fresh
    /// identities only on the initial offline review or in-memory rehearsal.
    pub fn prepare(
        target: &'a Playlist,
        library: &Library,
        source: &[u8],
        slot: u8,
        staged: Option<Vec<u8>>,
    ) -> Result<Self> {
        Self::prepare_bound(target, library, source, slot, staged, None)
    }

    pub(super) fn prepare_bound(
        target: &'a Playlist,
        library: &Library,
        source: &[u8],
        slot: u8,
        staged: Option<Vec<u8>>,
        live: Option<&'a LiveSession>,
    ) -> Result<Self> {
        if live.is_none() {
            target.require_known_start()?;
        }
        let profile = target.device_profile()?;
        let init = target.init_digest(slot)?;
        let old = &target.entries[&slot];
        let aliases = target.aliases(slot);
        let active = target.working.context("missing H90 working selection")?;
        ensure!(
            !aliases.contains(&active)
                && aliases.iter().all(|n| target.entries[n] == *old)
                && profile.effect_name(&old.ids.references[0])
                    == Some(crate::h90::models::BOOK.thru.name),
            "active or ambiguous H90 INIT destination"
        );
        ensure!(library.profile() == profile, "H90 library target changed");
        let draft = NativeLibrary::new(library)?.compile(source, None)?;
        // Opening an accepted definition for an exact saved comparison
        // gives no authority to stage a selector in an ordinary import.
        ensure!(
            !draft.guarded_selector || live.is_some(),
            "a guarded H90 selector requires an exercised working selection and live save"
        );
        ensure!(
            !draft.guarded_position || live.is_some(),
            "a measured H90 point requires an exercised working selection and live save"
        );
        ensure!(
            target.available_name(&draft.program.name),
            "reserved or existing H90 program name"
        );
        let mut reserved = target.reserved();
        for example in library.programs.values() {
            Ids::read(example)?.0.reserve(&mut reserved);
        }
        let native = match staged {
            Some(bytes) => bytes,
            None => {
                let reference = |i: usize| -> Result<String> {
                    Ok(profile
                        .effect_reference(&draft.names[i])
                        .context("H90 library effect missing from target")?
                        .to_owned())
                };
                let ids = Ids {
                    program: fresh_id("program")?,
                    sides: [fresh_id("a")?, fresh_id("b")?],
                    scope: old.ids.scope.clone(),
                    references: [reference(0)?, reference(1)?],
                };
                draft.build_with(profile, &ids)?
            }
        };
        let candidate = Entry::decode_target(native.into(), profile)?;
        candidate.ids.ensure_fresh(&reserved)?;
        ensure!(
            candidate.ids.scope == old.ids.scope
                && candidate.ids.identities().iter().all(|id| {
                    id.as_bytes()[14] == b'4'
                        && matches!(id.as_bytes()[19], b'8' | b'9' | b'a' | b'b')
                })
                && draft.build_with(profile, &candidate.ids)?.as_slice() == &*candidate.raw,
            "H90 library candidate differs from its draft or target binding"
        );
        let frame = packet::encode(&target.list, slot, &candidate.raw)?;
        // Retain the original v1 approval for drafts with no assignment
        // edits. A replacement must contribute its per-side counts to the ID.
        let changes = &draft.report["changed_assignments"];
        let changed_assignments = if changes == &json!([0, 0]) {
            Value::Null
        } else {
            changes.clone()
        };
        let mut preview = json!({
            "format":"rigzen.h90-library-create","version":1,"experimental":true,
            "operation":"one_persistent_import","firmware":crate::firmware::H90,
            "target_sha256":target.fingerprint()?,"working_slot":active,
            "slot":slot,"init_sha256":init,"aliases_before":aliases,
            "source_sha256":digest(source),"draft_sha256":draft.report["native_sha256"],
            "definition_sha256":digest(&serde_json::to_vec(&draft.report["definition"])?),
            "algorithms":draft.names,"routing":draft.program.routing,
            "preserved_assignments":draft.report["preserved_assignments"],
            "changed_assignments":changed_assignments,
            "candidate_sha256":digest(&candidate.raw),"frame_sha256":digest(&frame),
            "preserve_other_slots":98,"requires_clean_working_confirmation":true,
            "auto_retry":false,"auto_recall":false,"device_access":false,
            "hardware_verified":false,"saved":false,"recall_verified":false
        });
        if let Some(actions) = draft.report.get("assignment_actions") {
            preview["assignment_actions"] = actions.clone();
        }
        if let Some(copies) = draft.report.get("controller_free_copies") {
            preview["controller_free_copies"] = copies.clone();
        }
        if let Some(session) = live {
            preview["format"] = "rigzen.h90.live-save".into();
            preview["operation"] = "save_working_edit_to_inactive_init".into();
            preview["requires_clean_working_confirmation"] = false.into();
            preview["requires_init_confirmation"] = true.into();
            preview["live"] = session.save_evidence(target, &draft)?;
            preview["name"] = draft.program.name.clone().into();
            preview["saved_tone"] =
                json!({"definition":draft.report["definition"],"yaml":draft.report["yaml"]});
            preview["save_id"] = digest(&serde_json::to_vec(&preview)?).into();
        } else {
            preview["create_id"] = digest(&serde_json::to_vec(&preview)?).into();
        }
        Ok(Self {
            target,
            live,
            slot,
            draft,
            reserved,
            candidate,
            preview,
        })
    }

    pub fn preview(&self) -> &Value {
        &self.preview
    }

    pub fn candidate(&self) -> &[u8] {
        &self.candidate.raw
    }

    fn intent(&self) -> Value {
        let mut intent = json!({"slot":self.slot,
            "target_sha256":self.preview["target_sha256"],"init_sha256":self.preview["init_sha256"],
            "candidate_sha256":self.preview["candidate_sha256"],"frame_sha256":self.preview["frame_sha256"],
            "delivery":"unknown","automatic_retry":false});
        if self.live.is_some() {
            intent["save_id"] = self.preview["save_id"].clone();
            intent["live"] = self.preview["live"].clone();
        } else {
            intent["create_id"] = self.preview["create_id"].clone();
        }
        intent
    }

    fn check_before(&self, observed: &Playlist) -> Result<()> {
        if self.live.is_some() {
            ensure!(
                observed.edit_marker == Some(1),
                "expected the reviewed H90 working edit"
            );
        } else {
            observed.require_known_start()?;
        }
        ensure!(
            observed.fingerprint()? == self.target.fingerprint()?
                && observed.profile == self.target.profile
                && observed.entries == self.target.entries,
            "H90 target differs from the reviewed playlist"
        );
        Ok(())
    }

    fn compare(&self, after: &Playlist, response: &[u8]) -> Result<Value> {
        let slot = self.slot;
        self.target.check_others(after, &[slot].into())?;
        let preserved = if self.live.is_some() {
            after.edit_marker == Some(1)
        } else {
            after.edit_marker.is_none() && after.checked_working().is_some()
        };
        ensure!(
            preserved && after.aliases(slot) == [slot],
            "unexpected H90 edit marker, unverified selection or duplicate destination"
        );
        let old = &self.target.entries[&slot];
        let saved = &after.entries[&slot];
        let ids =
            self.draft
                .verify_saved(self.target.device_profile()?, self.candidate(), &saved.raw)?;
        ids.ensure_fresh(&self.reserved)?;
        let offered = self.candidate.ids.identities();
        ensure!(
            ids == saved.ids
                && ids
                    .identities()
                    .iter()
                    .enumerate()
                    .all(|(i, id)| { !offered.contains(id) || *id == offered[i] }),
            "H90 saved identity was reused for a different role"
        );
        packet::check_response(response, &self.target.list, slot, old, saved)?;
        let mut result = json!({"format":"rigzen.h90-library-create-result","version":1,"slot":slot,
            "candidate_sha256":self.preview["candidate_sha256"],
            "saved_sha256":digest(&saved.raw),"response_sha256":digest(response),
            "after_sha256":after.manifest,"saved_file_matches":true,
            "notification_matches":true,"working_unchanged":true,"other_slots_unchanged":98,
            "recall_verified":false,"automatic_retry":false});
        if self.live.is_some() {
            result["format"] = "rigzen.h90.live-save-result".into();
            result["save_id"] = self.preview["save_id"].clone();
            result["live"] = self.preview["live"].clone();
            result["working_edit_preserved"] = true.into();
            result["original_slot_unchanged"] = true.into();
        } else {
            result["create_id"] = self.preview["create_id"].clone();
        }
        Ok(result)
    }

    /// Replay the exact approval and journal against independent archives.
    /// Never accept a candidate, notification or receipt alone as a save.
    pub fn verify(
        &self,
        before: &Playlist,
        intent: &[u8],
        after: &Playlist,
        response: &[u8],
    ) -> Result<Value> {
        self.check_before(before)?;
        ensure!(
            intent == serde_json::to_vec_pretty(&self.intent())?,
            "H90 operation differs from the approved library creation"
        );
        if self.live.is_some() {
            ensure!(
                after.manifest.is_some(),
                "missing independent post-save H90 capture"
            );
        } else {
            after.require_known_start()?;
        }
        let mut receipt = self.compare(after, response)?;
        receipt["saved_readback_verified"] = true.into();
        receipt["freshness_proven"] = false.into();
        receipt["device_write_proven"] = false.into();
        Ok(receipt)
    }

    pub fn authorize(self, id: &str, muted: bool, clean: bool) -> Result<LibraryPermit<'a>> {
        ensure!(
            self.live.is_none() && clean && muted,
            "confirm the H90 is muted, clean and idle"
        );
        ensure!(
            self.preview["create_id"] == id,
            "stale H90 library creation approval"
        );
        Ok(LibraryPermit(self))
    }

    pub fn authorize_save(
        self,
        id: &str,
        muted: bool,
        confirm_init: bool,
    ) -> Result<LibraryPermit<'a>> {
        ensure!(
            self.live.is_some() && muted && confirm_init && self.preview["save_id"] == id,
            "confirm isolated monitoring, the exact H90 save approval and the inactive INIT"
        );
        self.live
            .context("expected an accepted H90 live save")?
            .check_new_save()?;
        Ok(LibraryPermit(self))
    }

    /// Only complete original observations can mint the subsequent recall review.
    pub fn saved_live(
        &self,
        before: &Playlist,
        intent: &[u8],
        after: Playlist,
        response: &[u8],
    ) -> Result<LiveSaved<'a>> {
        let session = self.live.context("expected an accepted H90 live save")?;
        let receipt = self.verify(before, intent, &after, response)?;
        LiveSaved::verified(session, after, &self.draft, self.slot, receipt)
    }

    pub fn simulate(&self) -> Result<Value> {
        let mut simulation = Simulation {
            state: self.target.clone(),
            slot: self.slot,
        };
        let mut receipt = self.execute(&mut simulation, true)?;
        receipt["simulated"] = true.into();
        receipt["simulated_submissions"] = 1.into();
        receipt["device_access"] = false.into();
        receipt["device_writes"] = 0.into();
        receipt["saved"] = false.into();
        receipt["saved_readback_verified"] = false.into();
        Ok(receipt)
    }

    fn execute(&self, session: &mut impl Delivery, simulated: bool) -> Result<Value> {
        let frame = packet::encode(&self.target.list, self.slot, self.candidate())?;
        ensure!(
            self.preview["frame_sha256"] == digest(&frame),
            "changed H90 request"
        );
        let before = session
            .observe(CaptureStep::Before)
            .and_then(|before| {
                self.check_before(&before)?;
                Ok(before)
            })
            .context("H90 preflight stopped before recording intent or sending an import")?;
        let intent = self.intent();
        session
            .journal(&intent)
            .context("H90 intent recording failed. Preserve any attempt record")?;
        session
            .observe(CaptureStep::Check)
            .and_then(|check| self.check_before(&check))
            .context("H90 final check failed after recording intent. Keep the attempt record")?;
        let response = session.submit(Submission { frame: &frame });
        // Always attempt the independent full read, even after a timeout.
        let after = session.observe(CaptureStep::After);
        let check = || -> Result<Value> {
            let after = after.context("missing post-import H90 archive")?;
            let response = response.context("missing H90 slot notification")?;
            if simulated {
                ensure!(
                    after.manifest.is_none(),
                    "unexpected simulated archive provenance"
                );
                self.compare(&after, &response)
            } else {
                self.verify(
                    &before,
                    &serde_json::to_vec_pretty(&intent)?,
                    &after,
                    &response,
                )
            }
        };
        check().context("H90 library creation outcome uncertain. Inspect without retrying")
    }
}

impl LibraryPermit<'_> {
    pub fn record(&self) -> &Value {
        self.0.preview()
    }

    pub fn candidate(&self) -> &[u8] {
        self.0.candidate()
    }

    pub fn deliver(self, session: &mut impl Delivery) -> Result<Value> {
        self.0.execute(session, false)
    }
}

// Decode the actual request and replace only the three identities. The
// receiver has no source or compiler access and drops capture provenance.
struct Simulation {
    state: Playlist,
    slot: u8,
}

impl Delivery for Simulation {
    fn observe(&mut self, _: CaptureStep) -> Result<Playlist> {
        Ok(self.state.clone())
    }

    fn journal(&mut self, _: &Value) -> Result<()> {
        Ok(())
    }

    fn submit(&mut self, request: Submission<'_>) -> Result<Vec<u8>> {
        let slot = self.slot;
        let old = &self.state.entries[&slot];
        ensure!(
            old.blank && self.state.manifest.is_some(),
            "expected an unused H90 INIT"
        );
        let native = packet::decode(request.into_bytes(), &self.state.list, slot)?;
        let ids = ["program", "a", "b"].map(|role| synthetic(&format!("library/{slot}/{role}")));
        let saved = reidentify(&native, ids.each_ref().map(String::as_str))?;
        let entry = Entry::decode_target(saved.into(), self.state.device_profile()?)?;
        let response = packet::simulated_response(&self.state.list, slot, old, &entry)?;
        self.state.entries.insert(slot, entry);
        self.state.manifest = None;
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    mod audition;
    mod live_save;
    use super::*;
    use crate::h90::{
        Buffer,
        builder::{
            self,
            factory_tests::{count, setup},
        },
        comparison, factory,
        install::{
            Catalog, EMPTY, ProgramChange, RecallObservation, RecallTransport, Selection,
            WorkingObservation, guarded_target,
        },
        source::Definition,
        sysex,
    };

    const SOURCE: &[u8] = br#"format: rigzen.h90.draft
version: 1
name: New pair
routing: parallel
a: {algorithm: Room, reference: 3, controls: {Mix: 21}}
b: {algorithm: Spring, reference: 2}
"#;

    fn fixture() -> Result<(Playlist, Library)> {
        let (profile, directory, files) = setup()?;
        let library = Library::replay(
            &profile,
            2,
            count(3),
            directory,
            (1..=3).zip(files).collect(),
        )?;
        let mut base = guarded_target()?;
        let active = Entry::decode_target(library.programs[&3].clone().into(), &profile)?;
        let blank = Ids {
            program: synthetic("init"),
            sides: [EMPTY.into(), EMPTY.into()],
            scope: active.ids.scope.clone(),
            references: [
                active.ids.references[1].clone(),
                active.ids.references[1].clone(),
            ],
        };
        let init = Entry::decode_target(builder::empty(&blank)?.into(), &profile)?;
        base.profile = None;
        base.catalog = Catalog::default();
        base.catalog.register(&init.ids, init.codes)?;
        base.catalog.register(&active.ids, active.codes)?;
        base.working_performance = Some(builder::performance_example(&active.raw, 99)?);
        base.entries = (1..=98).map(|n| (n, init.clone())).collect();
        base.entries.insert(99, active);
        Ok((base.with_profile(profile)?, library))
    }

    struct Selector {
        log: RecallObservation,
        check: Playlist,
        sent: Vec<[u8; 2]>,
    }

    impl Selector {
        fn new(before: &Playlist, after: &Playlist) -> Self {
            Self {
                log: RecallObservation {
                    before: before.clone(),
                    intent: Vec::new(),
                    after: after.clone(),
                },
                check: before.clone(),
                sent: Vec::new(),
            }
        }

        fn send(&mut self, selection: Selection<'_>, approval: &str) -> Result<Value> {
            selection.deliver(approval, true, true, true, |permit| permit.deliver(self))
        }
    }

    impl RecallTransport for Selector {
        fn observe(&mut self, step: CaptureStep) -> Result<Playlist> {
            Ok(match step {
                CaptureStep::Before => self.log.before.clone(),
                CaptureStep::Check => self.check.clone(),
                CaptureStep::After => self.log.after.clone(),
            })
        }

        fn journal(&mut self, intent: &Value) -> Result<()> {
            assert!(self.sent.is_empty() && self.log.intent.is_empty());
            self.log.intent = serde_json::to_vec_pretty(intent)?;
            Ok(())
        }

        fn select(&mut self, change: ProgramChange) -> Result<()> {
            assert!(!self.log.intent.is_empty());
            self.sent.push(change.into_bytes());
            Ok(())
        }
    }

    // Build a working observation and both notifications from synthetic
    // data. Each read decodes all saved entries and compares actual knobs.
    fn observation(
        saved: &Playlist,
        slot: u8,
        values: &[([u32; 3], f32)],
    ) -> Result<(Playlist, Vec<u8>, Vec<u8>)> {
        let selected = &saved.entries[&slot];
        let snapshot = builder::working_recall(
            &saved.list,
            saved.entries.values().map(|e| (&e.ids, e.name.as_str())),
            &selected.raw,
            slot,
            None,
            values,
            |_| {},
        )?;
        let (_, mut after) = WorkingObservation::test_capture(saved, snapshot.clone())?;
        // test_capture attaches the device profile after decoding the wire
        // reply. Apply its two effect references to that same comparison.
        let profile = saved.device_profile()?;
        let names = selected
            .ids
            .references
            .each_ref()
            .map(|r| profile.effect_name(r).unwrap());
        let working = sysex::inspect(&snapshot)?.working.unwrap();
        after.library_working = Some(comparison::performance::library(
            &factory::program(&selected.raw)?,
            &working,
            names,
        )?);
        let reply = snapshot.split_inclusive(|&b| b == 0xf7).nth(1).unwrap();
        let mut budget = crate::MAX_INPUT_BYTES;
        let (_, mut body) = sysex::wire::decode(reply, &mut budget)?;
        let b = Buffer(&body);
        let tag = b.field_pos(b.follow(0)?, 0, 1)?.unwrap();
        body[tag] = 0x17;
        let tempo = working
            .controls
            .iter()
            .find(|c| c.address == [0, 0, 23])
            .and_then(|c| c.value.as_f64())
            .unwrap() as f32;
        let mut events = sysex::wire::frame_body(1, 0x17, body);
        events.extend(builder::tempo_event(tempo, 9));
        Ok((after, snapshot, events))
    }

    #[test]
    fn library_selection_and_return_replay_distinct_pcs_and_preserve_the_whole_playlist()
    -> Result<()> {
        let (base, library) = fixture()?;
        let slot = 42;
        let review = LibraryCreation::prepare(&base, &library, SOURCE, slot, None)?;
        let mut creation = Probe::new(base.clone(), slot, "ok");
        let approval = review.preview()["create_id"].as_str().unwrap().to_owned();
        review
            .authorize(&approval, true, true)?
            .deliver(&mut creation)?;
        let draft = NativeLibrary::new(&library)?.compile(SOURCE, None)?;
        let (saved, original_snapshot, original_events) =
            observation(&creation.sim.state, 99, &[])?;
        // Correct identity, routing and both side bindings, with a real
        // discrepancy in one control. It can only support a reviewed return.
        let (selected, snapshot, events) = observation(&saved, slot, &[([0, 6, 0], 22.)])?;
        let recall = || draft.library_selection(&saved, slot);
        let first = recall()?;
        let id = first.preview()["selection_id"].as_str().unwrap();
        assert_eq!(first.preview()["library_trial"], "recall");
        assert_eq!(first.preview()["automatic_return"], false);
        assert!(draft.library_selection(&saved, 1).is_err());
        assert!(draft.library_selection(&saved, 99).is_err());

        let mut pedal = Selector::new(&saved, &selected);
        assert!(pedal.send(recall()?, "wrong").is_err());
        assert!(pedal.log.intent.is_empty() && pedal.sent.is_empty());
        pedal.check.working_sha256 = digest(b"changed before recall");
        assert!(pedal.send(recall()?, id).is_err());
        assert!(!pedal.log.intent.is_empty() && pedal.sent.is_empty());
        let mut pedal = Selector::new(&saved, &selected);
        let mut receipt = pedal.send(recall()?, id)?;
        assert_eq!(pedal.sent, [[0xc0, 41]]);
        let log = &pedal.log;
        receipt["feedback"] = Value::Null;
        assert_eq!(log.selection_receipt(slot, None)?, receipt);
        let proof = first.verify(log)?;
        assert_eq!(proof["saved_positions_compared"], 99);
        assert_eq!(proof["persistent_write"], false);
        assert_eq!(proof["working"]["knobs"]["complete"], false);
        assert_eq!(proof["working"]["knobs"]["working_write_allowed"], false);
        assert_eq!(proof["complete_working_state_verified"], false);
        let events_checked = log.selection_receipt(slot, Some((&snapshot, &events)))?;
        assert_eq!(events_checked["feedback"]["working_body_match"], true);
        assert_eq!(events_checked["feedback"]["property_value_match"], true);
        assert!(
            log.selection_receipt(slot, Some((&original_snapshot, &events)))
                .is_err()
        );
        assert!(
            log.selection_receipt(slot, Some((&snapshot, &original_events)))
                .is_err()
        );
        assert!(
            log.selection_receipt(slot, Some((&snapshot, &events[1..])))
                .is_err()
        );

        assert!(selected.checked_working().is_none());
        assert!(selected.require_known_start().is_err());
        assert!(saved.reference_observation(&selected).is_err());
        let original = Definition::read(&saved.entries[&99].raw)?;
        assert!(Selection::new(&selected, 99, &original, &digest(b"ordinary")).is_err());
        assert!(LibraryCreation::prepare(&selected, &library, SOURCE, 1, None).is_err());
        assert!(draft.library_return(&saved, log, 98).is_err());
        let mut dirty = saved.clone();
        dirty.edit_marker = Some(1);
        assert!(draft.library_selection(&dirty, slot).is_err());
        assert!(draft.library_return(&dirty, log, 99).is_err());
        for fault in ["intent", "original", "dirty", "missing", "unexpected"] {
            let mut bad = log.clone();
            match fault {
                "intent" => bad.intent.push(b' '),
                "original" => {
                    bad.after.entries.insert(99, saved.entries[&1].clone());
                }
                "dirty" => bad.after.edit_marker = Some(1),
                "missing" => bad.after.library_working = None,
                _ => bad.after.working = Some(1),
            }
            assert!(first.verify(&bad).is_err(), "{fault}");
            assert!(bad.selection_receipt(slot, None).is_err(), "{fault}");
            assert!(draft.library_return(&saved, &bad, 99).is_err(), "{fault}");
        }

        let back = || draft.library_return(&saved, log, 99);
        let review = back()?;
        let return_id = review.preview()["selection_id"].as_str().unwrap();
        assert_eq!(review.preview()["return_from_selection"], id);
        assert_eq!(review.preview()["library_trial"], "return");
        assert_ne!(id, return_id);
        let mut stale = Selector::new(&selected, &saved);
        assert!(stale.send(back()?, id).is_err());
        stale.check.edit_marker = Some(1);
        assert!(stale.send(back()?, return_id).is_err());
        assert!(stale.sent.is_empty());
        let mut returning = Selector::new(&selected, &saved);
        let mut receipt = returning.send(back()?, return_id)?;
        assert_eq!(returning.sent, [[0xc0, 98]]);
        receipt["feedback"] = Value::Null;
        assert_eq!(returning.log.selection_receipt(99, None)?, receipt);
        assert_eq!(
            review.verify(&returning.log)?["saved_positions_compared"],
            99
        );
        returning
            .log
            .selection_receipt(99, Some((&original_snapshot, &original_events)))?;
        assert!(review.verify(log).is_err());
        returning.log.after.edit_marker = Some(1);
        assert!(review.verify(&returning.log).is_err());
        Ok(())
    }

    #[test]
    fn adopt_only_an_exact_native_save_and_keep_its_source_protected() -> Result<()> {
        let (base, library) = fixture()?;
        let slot = 42;
        let review = LibraryCreation::prepare(&base, &library, SOURCE, slot, None)?;
        let mut creation = Probe::new(base.clone(), slot, "ok");
        let id = review.preview()["create_id"].as_str().unwrap().to_owned();
        review.authorize(&id, true, true)?.deliver(&mut creation)?;
        let (saved, _, _) = observation(&creation.sim.state, 99, &[])?;
        let references = Library::from_playlist(saved.clone())?;
        let native = NativeLibrary::new(&references)?;
        let variation = native.adopt(slot, "Private variation")?;
        assert_eq!(variation["adoption"]["original_verified"], true);
        assert_eq!(variation["adoption"]["working_edits_included"], false);
        assert_eq!(variation["device_writes"], 0);
        assert_eq!(variation["recall_verified"], false);
        assert_eq!(variation["changed_assignments"], json!([0, 0]));
        let yaml = variation["yaml"].as_str().unwrap().as_bytes();
        let mut expected = NativeLibrary::new(&library)?.compile(SOURCE, None)?.program;
        expected.name = "Private variation".into();
        assert!(native.compile(yaml, None)?.program == expected);
        assert!(native.adopt(slot, " New PAIR ").is_err());
        assert!(native.adopt(1, "Private variation").is_err());
        assert!(
            NativeLibrary::new(&library)?
                .adopt(slot, "Private variation")
                .is_err()
        );
        assert!(NativeLibrary::new(&library)?.compile(yaml, None).is_err());
        assert!(LibraryCreation::prepare(&saved, &references, yaml, slot, None).is_err());
        let mut stale = variation["definition"].clone();
        stale["a"]["reference"]["sha256"] = "stale".into();
        assert!(native.compile(&serde_json::to_vec(&stale)?, None).is_err());
        let mut aliases = saved.clone();
        aliases.entries.insert(41, aliases.entries[&slot].clone());
        assert!(aliases.adoption_source(slot)?.is_none());
        let mut no_manifest = saved;
        no_manifest.manifest = None;
        assert!(Library::from_playlist(no_manifest).is_err());
        Ok(())
    }

    fn adoption_fixture(
        base: &Playlist,
        library: &Library,
        bpm: f32,
        thru_kill_dry: Option<u32>,
    ) -> Result<(Library, builder::NativeProgram)> {
        use crate::h90::source::PropertyValue;
        let slot = 42;
        let one = std::str::from_utf8(SOURCE)?.split_once("\nb:").unwrap().0;
        let source = if thru_kill_dry.is_some() {
            one.as_bytes()
        } else {
            SOURCE
        };
        let review = LibraryCreation::prepare(base, library, source, slot, None)?;
        let ids = Ids::read(review.candidate())?.0;
        let mut saved = base.clone();
        let mut program = NativeLibrary::new(library)?.compile(source, None)?.program;
        program.program.get_mut(&23).unwrap().scalar = PropertyValue::Float(bpm);
        if let Some(n) = thru_kill_dry {
            program.effects[1].properties.get_mut(&6).unwrap().scalar = PropertyValue::Integer(n);
        }
        let raw = program.build_with(&ids)?;
        saved.entries.insert(
            slot,
            Entry::decode_target(raw.into(), base.device_profile()?)?,
        );
        let (verified, _, _) = observation(&saved, 99, &[])?;
        Ok((Library::from_playlist(verified)?, program))
    }

    #[test]
    fn adopted_thru_keeps_its_own_verified_kill_dry_without_widening_the_editor() -> Result<()> {
        use crate::h90::source::PropertyValue;
        let (base, library) = fixture()?;
        for (bpm, choice, label) in [(126.123, 1, "off"), (127.5, 2, "on")] {
            let (references, mut expected) = adoption_fixture(&base, &library, bpm, Some(choice))?;
            let native = NativeLibrary::new(&references)?;
            let adoption = native.adopt(42, "Thru variation")?;
            let doc = &adoption["definition"];
            assert!(doc.get("b").is_none());
            assert_eq!(doc["program"]["thru_b"]["kill_dry"], label);
            assert_eq!(
                doc["program"]["thru_b"]["sha256"],
                doc["a"]["reference"]["sha256"]
            );
            expected.name = "Thru variation".to_owned();
            let compile = |source: &Value| native.compile(&serde_json::to_vec(source)?, None);
            assert!(compile(doc)?.program == expected);
            let mut edit = doc.clone();
            edit["program"]["tempo_bpm"] = json!(115.25);
            expected.program.get_mut(&23).unwrap().scalar = PropertyValue::Float(115.25);
            assert!(compile(&edit)?.program == expected);
            for (key, val) in [
                ("inherit_saved", json!(41)),
                ("sha256", json!("changed")),
                ("kill_dry", json!("global")),
                ("bypass", json!(true)),
            ] {
                let mut changed = edit.clone();
                changed["program"]["thru_b"][key] = val;
                assert!(compile(&changed).is_err(), "{key}");
            }
            edit["b"] = doc["a"].clone();
            assert!(compile(&edit).is_err());
        }
        let (unsupported, _) = adoption_fixture(&base, &library, 120., Some(3))?;
        assert!(
            NativeLibrary::new(&unsupported)?
                .adopt(42, "Thru variation")
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn adopted_tempo_requires_the_exact_source_and_keeps_the_entry_grid() -> Result<()> {
        use crate::h90::source::PropertyValue;
        use crate::source::Adjustment;
        let (base, library) = fixture()?;
        let slot = 42;
        let archive = |bpm| adoption_fixture(&base, &library, bpm, None);
        let (references, mut expected) = archive(126.123)?;
        let native = NativeLibrary::new(&references)?;
        let report = native.adopt(slot, "Tempo variation")?;
        let doc = &report["definition"];
        let marker = &doc["program"]["tempo_bpm"];
        assert_eq!(marker["inherit_saved"], slot);
        assert_eq!(marker["bpm"], "126.123");
        assert_eq!(marker["sha256"], doc["a"]["reference"]["sha256"]);
        assert_eq!(report["adoption"]["original_verified"], true);
        assert_eq!(report["device_writes"], 0);
        let yaml = report["yaml"].as_str().unwrap().as_bytes();
        expected.name = "Tempo variation".to_owned();
        assert!(native.compile(yaml, None)?.program == expected);
        let resolved = crate::h90::tone::resolve_program(yaml, Some(&native), false)?;
        let portable = resolved["yaml"].as_str().unwrap();
        assert!(!portable.contains("inherit_saved") && !portable.contains("reference"));
        let built =
            crate::sound::SoundDefinition::parse("tempo", portable.as_bytes())?.rebuild()?;
        let recovered = builder::NativeProgram::decode(&built.files["h90-offline.pgm90"])?;
        assert!(recovered == expected);
        let revision = |at: &str, control: &str, value| {
            native.compile(
                yaml,
                Some(&[Adjustment {
                    at: at.into(),
                    control: control.into(),
                    value,
                    scene: None,
                }]),
            )
        };
        let revised = revision("layout", "routing", json!("series"))?;
        expected.routing = "series".to_owned();
        assert!(revised.program == expected);
        assert!(
            native
                .compile(revised.report()["yaml"].as_str().unwrap().as_bytes(), None)?
                .program
                == expected
        );
        let edited = revision("program", "tempo_bpm", json!(112.25))?;
        assert!(edited.program.program[&23].scalar == PropertyValue::Float(112.25));
        assert_eq!(
            edited.report()["definition"]["program"]["tempo_bpm"],
            112.25
        );
        assert!(revision("program", "tempo_bpm", json!(126.123)).is_err());
        assert!(revision("program", "output_gain_db", marker.clone()).is_err());
        for (path, value) in [
            ("/program/tempo_bpm/bpm", json!("126.124")),
            ("/program/tempo_bpm/sha256", json!("changed")),
            ("/program/tempo_bpm/inherit_saved", json!(41)),
            ("/program/tempo_bpm", json!(126.123)),
            ("/a/reference", json!(slot)),
            ("/b/reference", json!(slot)),
            ("/b/reference/side", json!("A")),
            ("/b", Value::Null),
        ] {
            let mut changed = doc.clone();
            *changed.pointer_mut(path).unwrap() = value;
            assert!(
                native
                    .compile(&serde_json::to_vec(&changed)?, None)
                    .is_err(),
                "{path}"
            );
        }
        assert!(NativeLibrary::new(&library)?.compile(yaml, None).is_err());
        let (other, _) = archive(126.124)?;
        assert!(NativeLibrary::new(&other)?.compile(yaml, None).is_err());
        let (ordinary, _) = archive(126.25)?;
        let normal = NativeLibrary::new(&ordinary)?.adopt(slot, "Tempo variation")?;
        assert_eq!(normal["definition"]["program"]["tempo_bpm"], 126.25);
        let (out_of_range, _) = archive(19.999)?;
        assert!(
            NativeLibrary::new(&out_of_range)?
                .adopt(slot, "Tempo variation")
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn one_bound_candidate_requires_a_clean_unambiguous_target_and_exact_approval() -> Result<()> {
        let (base, library) = fixture()?;
        let prepare =
            |slot, source, native| LibraryCreation::prepare(&base, &library, source, slot, native);
        let first = prepare(1, SOURCE, None)?;
        let candidate = || Some(first.candidate().to_vec());
        let id = first.preview()["create_id"].as_str().unwrap();
        assert_eq!(prepare(1, SOURCE, candidate())?.preview(), first.preview());
        assert!(prepare(1, SOURCE, None)?.authorize(id, true, true).is_err());
        assert!(
            prepare(2, SOURCE, candidate())?
                .authorize(id, true, true)
                .is_err()
        );
        let whitespace = [SOURCE, b"\n"].concat();
        assert!(
            prepare(1, &whitespace, candidate())?
                .authorize(id, true, true)
                .is_err()
        );
        assert!(
            prepare(1, SOURCE, candidate())?
                .authorize(id, false, true)
                .is_err()
        );
        assert!(
            prepare(1, SOURCE, candidate())?
                .authorize(id, true, false)
                .is_err()
        );
        let mut altered = candidate().unwrap();
        altered.extend([0; 4]);
        assert!(prepare(1, SOURCE, Some(altered)).is_err());
        let mut reused = first.candidate.ids.clone();
        reused.sides[0].clone_from(&base.entries[&99].ids.program);
        let collision = first.draft.build_with(base.device_profile()?, &reused)?;
        assert!(prepare(1, SOURCE, Some(collision)).is_err());
        for slot in [0, 99, 100] {
            assert!(prepare(slot, SOURCE, None).is_err());
        }
        for name in ["INIT Program", "SAME PRIVATE TITLE"] {
            let text = std::str::from_utf8(SOURCE)?.replace("New pair", name);
            assert!(LibraryCreation::prepare(&base, &library, text.as_bytes(), 1, None).is_err());
        }
        for issue in [
            "marker",
            "unverified",
            "active_alias",
            "wrong_profile",
            "no_manifest",
        ] {
            let mut bad = base.clone();
            match issue {
                "marker" => bad.edit_marker = Some(1),
                "unverified" => bad.working_controls = None,
                "active_alias" => bad.working = Some(2),
                "wrong_profile" => bad.profile = guarded_target()?.profile,
                _ => bad.manifest = None,
            }
            assert!(
                LibraryCreation::prepare(&bad, &library, SOURCE, 1, None).is_err(),
                "{issue}"
            );
        }
        let result = first.simulate()?;
        assert_eq!(result["simulated_submissions"], 1);
        assert_eq!(result["other_slots_unchanged"], 98);
        assert_eq!(result["device_writes"], 0);
        assert_eq!(result["saved"], false);
        assert_eq!(result["saved_readback_verified"], false);
        assert_eq!(result["recall_verified"], false);
        Ok(())
    }

    // Use the same receiver as rehearsal, adding synthetic archive
    // fingerprints only in tests so production replay cannot accept it.
    struct Probe<'a> {
        sim: Simulation,
        fault: &'a str,
        reads: usize,
        submissions: usize,
        intent: Vec<u8>,
        response: Vec<u8>,
    }

    impl<'a> Probe<'a> {
        fn new(state: Playlist, slot: u8, fault: &'a str) -> Self {
            Self {
                sim: Simulation { state, slot },
                fault,
                reads: 0,
                submissions: 0,
                intent: vec![],
                response: vec![],
            }
        }
    }

    impl Delivery for Probe<'_> {
        fn observe(&mut self, step: CaptureStep) -> Result<Playlist> {
            self.reads += 1;
            let mut state = self.sim.observe(step)?;
            match (step, self.fault) {
                (CaptureStep::Before, "unstable") => {
                    anyhow::bail!("working program changed during read")
                }
                (CaptureStep::Before, "stale") | (CaptureStep::Check, "race") => {
                    state.working_sha256 = digest(b"different");
                }
                (CaptureStep::After, "unrelated") => {
                    state.entries.insert(4, state.entries[&99].clone());
                }
                (CaptureStep::After, "lost_read") => anyhow::bail!("missing readback"),
                (CaptureStep::After, "working") => state.working_sha256 = digest(b"different"),
                (CaptureStep::After, "marker") => state.edit_marker = Some(1),
                (CaptureStep::After, "unsaved") => {
                    state
                        .entries
                        .insert(self.sim.slot, state.entries[&1].clone());
                }
                _ => {}
            }
            Ok(state)
        }

        fn journal(&mut self, intent: &Value) -> Result<()> {
            ensure!(
                self.fault != "journal" && self.intent.is_empty(),
                "cannot journal"
            );
            self.intent = serde_json::to_vec_pretty(intent)?;
            Ok(())
        }

        fn submit(&mut self, request: Submission<'_>) -> Result<Vec<u8>> {
            self.submissions += 1;
            ensure!(
                !self.intent.is_empty() && self.submissions == 1,
                "unexpected submission"
            );
            self.response = self.sim.submit(request)?;
            self.sim.state.manifest = Some(digest(&self.intent));
            ensure!(self.fault != "lost", "lost response");
            if self.fault == "invalid" {
                self.response[6] ^= 1;
            }
            Ok(self.response.clone())
        }
    }

    #[test]
    fn successive_saves_detach_one_init_alias_and_require_the_new_baseline() -> Result<()> {
        let (mut state, library) = fixture()?;
        let old = state.entries[&1].clone();
        // An ID reviewed against the first playlist must be stale even
        // if the next INIT is still byte-for-byte identical.
        let original = state.clone();
        let stale = LibraryCreation::prepare(&original, &library, SOURCE, 98, None)?;
        let old_id = stale.preview()["create_id"].as_str().unwrap().to_owned();
        for slot in 1..=38 {
            let text = std::str::from_utf8(SOURCE)?.replace("New pair", &format!("Pair {slot}"));
            let review = LibraryCreation::prepare(&state, &library, text.as_bytes(), slot, None)?;
            let approval = review.preview()["create_id"].as_str().unwrap().to_owned();
            let mut session = Probe::new(state.clone(), slot, "ok");
            let result = review
                .authorize(&approval, true, true)?
                .deliver(&mut session)?;
            assert_eq!(result["other_slots_unchanged"], 98);
            state = session.sim.state;
            assert_eq!(state.aliases(slot), [slot]);
            assert_eq!(state.aliases(98), (slot + 1..=98).collect::<Vec<_>>());
            assert!(state.entries[&98] == old);
        }
        let mut session = Probe::new(state.clone(), 98, "ok");
        assert!(
            stale
                .authorize(&old_id, true, true)?
                .deliver(&mut session)
                .is_err()
        );
        assert_eq!(session.submissions, 0);
        assert!(
            LibraryCreation::prepare(&state, &library, SOURCE, 98, None)?
                .simulate()
                .is_ok()
        );
        Ok(())
    }

    #[test]
    fn stale_or_ambiguous_delivery_never_retries_and_replay_rechecks_all_evidence() -> Result<()> {
        let (base, library) = fixture()?;
        let slot = 42;
        let review = LibraryCreation::prepare(&base, &library, SOURCE, slot, None)?;
        let id = review.preview()["create_id"].as_str().unwrap();
        for fault in [
            "unstable",
            "stale",
            "race",
            "journal",
            "lost",
            "invalid",
            "lost_read",
            "unrelated",
            "working",
            "marker",
            "unsaved",
            "ok",
        ] {
            let mut session = Probe::new(base.clone(), slot, fault);
            let permit = LibraryCreation::prepare(
                &base,
                &library,
                SOURCE,
                slot,
                Some(review.candidate().to_vec()),
            )?
            .authorize(id, true, true)?;
            let result = permit.deliver(&mut session);
            if matches!(fault, "unstable" | "stale" | "race" | "journal") {
                assert_eq!(session.submissions, 0, "{fault}");
            } else {
                assert_eq!((session.submissions, session.reads), (1, 3), "{fault}");
            }
            if fault != "ok" {
                let error = result.unwrap_err().to_string();
                let initial = matches!(fault, "unstable" | "stale");
                assert_eq!(
                    error.contains("before recording intent"),
                    initial,
                    "{fault}"
                );
                assert_eq!(session.intent.is_empty(), initial || fault == "journal");
                assert_eq!(
                    error.contains("outcome uncertain"),
                    session.submissions == 1
                );
                continue;
            }
            let after = &session.sim.state;
            let reply = &session.response;
            let intent = &session.intent;
            let replay = review.verify(&base, intent, after, reply)?;
            assert_eq!(result?, replay);
            assert_eq!(replay["saved_readback_verified"], true);
            assert_eq!(replay["recall_verified"], false);
            assert_eq!(replay["other_slots_unchanged"], 98);
            assert!(review.verify(&base, b"{}", after, reply).is_err());
            assert!(review.verify(&base, intent, after, &[]).is_err());
            assert!(review.verify(after, intent, after, reply).is_err());
            assert!(review.verify(&base, intent, &base, reply).is_err());
            assert!(review.draft.verify_saved_for(after, slot).is_ok());
            assert!(review.draft.verify_saved_for(after, 99).is_err());
            assert!(LibraryCreation::prepare(after, &library, SOURCE, slot, None).is_err());
            for bad in ["alias", "role", "collision", "setting"] {
                let mut changed = after.clone();
                let entry = &after.entries[&slot];
                let mut ids = entry.ids.clone();
                let mut program = review.draft.program.clone();
                match bad {
                    "alias" => {
                        changed.entries.insert(5, entry.clone());
                    }
                    "role" => ids.sides[0].clone_from(&review.candidate.ids.program),
                    "collision" => ids.sides[0].clone_from(&after.entries[&99].ids.program),
                    _ => program.routing = "series".into(),
                }
                let saved =
                    Entry::decode_target(program.build_with(&ids)?.into(), base.device_profile()?)?;
                let response =
                    packet::simulated_response(&base.list, slot, &base.entries[&slot], &saved)?;
                changed.entries.insert(slot, saved);
                assert!(
                    review.verify(&base, intent, &changed, &response).is_err(),
                    "{bad}"
                );
            }
        }
        Ok(())
    }
}
