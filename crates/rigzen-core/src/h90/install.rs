//! H90 installation. Profiles and staging are offline. A separately
//! authorized permit can deliver one import to a checked, journaled target.
//! There is no generic sender or access to hardware from the source API.
use super::{
    Buffer,
    builder::{self, Ids},
    source::Definition,
    sysex::wire::canonical_id,
};
use crate::digest;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
mod catalog;
use catalog::{Catalog, EMPTY, codes, fresh_id, synthetic};
mod delivery;
mod deployment;
pub use delivery::{CaptureStep, Creation, Delivery, Permit, Submission};
pub(crate) use deployment::ProgramGoal;
mod device;
#[cfg(test)]
pub(crate) use device::tests::{guarded_target, scene_targets};
pub use device::{DeviceProfile, TargetRead, read_target};
mod independent;
mod initialize;
pub use initialize::{InitPermit, Initialization};
mod installed;
mod inventory;
use inventory::Entry;
pub use inventory::Playlist;
mod library_create;
pub use library_create::{LibraryCreation, LibraryPermit};
mod packet;
mod pair;
#[cfg(test)]
pub(crate) use pair::tests::paired_receiver;
pub use pair::{Pair, PairInput, PairObservation, PairReceipt};
mod readiness;
mod recall;
mod saved;
mod scenes;
pub use recall::{
    ClosedLibraryReturn, ProgramChange, RecallObservation, RecallPermit, RecallTransport, Selection,
};
pub use saved::References;
#[cfg(test)]
mod tests;
mod transaction;
mod trial;
pub use trial::PairTrial;
mod working;
pub(crate) use readiness::creation_supported;
pub(in crate::h90) use working::numeric_domain;
pub use working::{
    ActiveSave, ActiveSaveWrite, LiveChange, LiveRequest, LiveRevision, LiveSaved, LiveSession,
    LiveTone, ParameterTrial, ParameterWrite, ToneUpdate, WorkingObservation,
};

/// A complete recorded selection with both notifications and an independent
/// working read. The comparison replays the transition before using any data.
pub struct RecordedRecall {
    pub log: RecallObservation,
    pub read: WorkingObservation,
    pub snapshot: Vec<u8>,
    pub events: Vec<u8>,
}

/// A verified return to the original library selection. A failed
/// pre-delay exercise is always distinguished from a restored edit.
pub struct RestoredLibrary {
    pub(in crate::h90) playlist: Playlist,
    pub(in crate::h90) selection_id: String,
    pub(in crate::h90) evidence: ReturnEvidence,
}

pub(in crate::h90) enum ReturnEvidence {
    Reversal(String),
    InterruptedPreDelay(String),
    InterruptedPosition(String),
}

// Create synthetic, independently verifiable saved and working H90
// evidence before reviewing QC load settings. No real device endpoints.
#[cfg(test)]
pub(crate) fn load_evidence(slot: u8, raw: &[u8]) -> Result<(Playlist, Playlist)> {
    let d = Definition::read(raw)?;
    let mut saved = guarded_target()?;
    saved.manifest = None;
    let bound = saved.bind(slot, &d, true, &mut saved.reserved())?;
    let init = saved.entries[&slot].clone();
    receive(&mut saved, slot, &bound.frame, &init)?;
    saved.manifest = Some(digest(b"installed archive"));
    let mut active = saved.clone();
    active.working = Some(slot);
    active.working_sha256 = digest(b"recalled");
    active.manifest = Some(digest(b"working archive"));
    active.working_performance = Some(builder::performance_example(
        &active.entries[&slot].raw,
        slot,
    )?);
    Ok((saved, active))
}

/// Two independently observed program selections against one saved playlist.
#[cfg(test)]
pub(crate) fn two_roles(a: &[u8], b: &[u8]) -> Result<(Playlist, Playlist, Playlist)> {
    let (mut saved, _) = load_evidence(1, a)?;
    let slot = 3;
    let d = Definition::read(b)?;
    let bound = saved.bind(slot, &d, true, &mut saved.reserved())?;
    let original = saved.entries[&slot].clone();
    saved.manifest = None;
    receive(&mut saved, slot, &bound.frame, &original)?;
    saved.manifest = Some(digest(b"both roles"));
    let read = |slot| -> Result<Playlist> {
        let mut observed = saved.clone();
        observed.working = Some(slot);
        observed.working_sha256 = digest(&[slot, 1]);
        observed.manifest = Some(digest(&[slot, 2]));
        observed.working_performance = Some(builder::performance_example(
            &observed.entries[&slot].raw,
            slot,
        )?);
        Ok(observed)
    };
    Ok((saved.clone(), read(1)?, read(3)?))
}

#[derive(Default)]
pub struct Policy {
    /// Explicit destinations for offline candidate creation. All others
    /// remain protected. An occupied slot can only be an exact no-op.
    pub allowed: BTreeSet<u8>,
    /// One shared file digest or two exact `slot=digest` entries in numeric order.
    pub init_sha256: Option<String>,
}

pub struct Plan {
    before: Playlist,
    create: BTreeMap<u8, Definition>,
    review: Value,
    pair_trial: bool,
}

pub struct Staged {
    pub report: Value,
    /// Local, independently bound native programs only. No MIDI frames.
    pub programs: BTreeMap<u8, Vec<u8>>,
}

struct Candidate {
    entry: Entry,
    frame: Vec<u8>,
}

// The pedal can replace all three IDs at save time. Digest or compare every
// other byte, including padding and opaque fields. Follow metadata pointers
// rather than searching for UUID-looking strings in algorithm data.
fn reidentify(raw: &[u8], replacements: [&str; 3]) -> Result<Vec<u8>> {
    let b = Buffer(raw);
    let m = b.required(b.follow(0)?, 0)?;
    reidentify_meta(raw, m, replacements)
}

fn reidentify_meta(raw: &[u8], m: usize, replacements: [&str; 3]) -> Result<Vec<u8>> {
    let b = Buffer(raw);
    let a = b.required(m, 3)?;
    let z = b.required(m, 4)?;
    let mut spans = BTreeSet::new();
    let mut copy = raw.to_vec();
    for (table, field, n) in [(m, 0, 0), (a, 0, 1), (z, 0, 2), (a, 4, 0), (z, 4, 0)] {
        let at = b.required(table, field)?;
        ensure!(
            b.number(at)? == 36
                && canonical_id(&b.text(table, field)?)
                && canonical_id(replacements[n])
                && spans.iter().all(|other: &usize| other.abs_diff(at) >= 41),
            "ambiguous H90 identity span"
        );
        spans.insert(at);
        copy[at + 4..at + 40].copy_from_slice(replacements[n].as_bytes());
    }
    Ok(copy)
}

impl Playlist {
    // An import of a new INIT can give it an independent program ID. Compare
    // both complete files against the exact two allowed positions. No parsing
    // or inference from a missing pin, a reordered pair or another playlist.
    fn pins_init(&self, slot: u8, policy: &Policy) -> bool {
        let Some(pin) = policy.init_sha256.as_deref() else {
            return false;
        };
        if self.init_digest(slot).is_ok_and(|sha| sha == pin) {
            return true;
        }
        let mut slots = policy.allowed.iter();
        let (Some(&a), Some(&b), None) = (slots.next(), slots.next(), slots.next()) else {
            return false;
        };
        let (Ok(left), Ok(right)) = (self.init_digest(a), self.init_digest(b)) else {
            return false;
        };
        pin == format!("{a}={left},{b}={right}")
    }

    fn problem(&self, slot: u8, d: &Definition, policy: &Policy) -> Result<Option<&'static str>> {
        let current = self
            .entries
            .get(&slot)
            .context("H90 slot must be in 1..99")?;
        if self.entries.iter().any(|(k, e)| {
            *k != slot && e.name.trim().to_lowercase() == d.name.trim().to_lowercase()
        }) {
            return Ok(Some("name_collision"));
        }
        if current.matches(d) {
            if self.aliases(slot).len() != 1 {
                return Ok(Some("shared_occupied_program"));
            }
            return Ok(None);
        }
        if !current.blank {
            return Ok(Some("occupied_or_unrecognized"));
        }
        if !policy.allowed.contains(&slot) {
            return Ok(Some("destination_not_allowed"));
        }
        if !self.pins_init(slot, policy) {
            return Ok(Some("init_digest_not_pinned"));
        }
        if self
            .working
            .is_some_and(|s| self.aliases(slot).contains(&s))
        {
            return Ok(Some("active_destination_or_alias"));
        }
        if self.edit_marker.is_some() {
            return Ok(Some("working_edit_marker"));
        }
        if self.active_trial().is_some() {
            return Ok(Some("active_pair_trial_requires_verified_return"));
        }
        if self.working.is_some() && self.working_controls.is_none() {
            return Ok(Some("working_controls_unverified"));
        }
        if self.working.is_some() && self.checked_working().is_none() {
            return Ok(Some("working_performance_unverified"));
        }
        if self.catalog.bind(codes(d), |_| Ok(String::new())).is_err() {
            return Ok(Some("missing_effect_reference"));
        }
        Ok(None)
    }

    pub(crate) fn plan(
        &self,
        source: &str,
        programs: &BTreeMap<u8, Definition>,
        policy: &Policy,
    ) -> Result<Plan> {
        ensure!(!programs.is_empty(), "no H90 programs in source");
        ensure!(
            policy.allowed.iter().all(|s| programs.contains_key(s)),
            "allow only declared H90 destinations"
        );
        let mut actions = BTreeMap::new();
        let mut names = BTreeSet::new();
        let mut create = BTreeMap::new();
        let mut blockers = Vec::new();
        for (&slot, d) in programs {
            let problem = if !names.insert(d.name.trim().to_lowercase())
                || d.name.trim().eq_ignore_ascii_case("INIT Program")
            {
                Some("duplicate_or_reserved_source_name")
            } else {
                self.problem(slot, d, policy)?
            };
            let action = if let Some(reason) = problem {
                blockers.push(json!({"slot":slot,"reason":reason}));
                "blocked"
            } else if self.entries[&slot].blank {
                create.insert(slot, d.clone());
                "create_detached"
            } else {
                "already_present"
            };
            let entry = self.entries.get(&slot).context("invalid H90 slot")?;
            actions.insert(slot,json!({
                "action":action,"previous_sha256":digest(&entry.raw),"aliases_before":self.aliases(slot),
                "name":d.name,"source_sha256":digest(&serde_json::to_vec(d)?),"dependencies":d.dependencies(),
            }));
            if action == "already_present" {
                let encoding = builder::encoding_evidence(d, &entry.ids, &entry.raw)?;
                if encoding["status"] == "unexplained_native_differences" {
                    blockers.push(json!({"slot":slot,"reason":"unexplained_native_differences"}));
                    actions.get_mut(&slot).unwrap()["action"] = "blocked".into();
                }
                actions.get_mut(&slot).unwrap()["native_encoding"] = encoding;
            }
        }
        let mut review = json!({
            "format":"rigzen.h90-install-plan","version":1,"offline_only":true,"hardware_ready":false,
            "target_firmware_assumption":crate::firmware::H90,"firmware_detected":false,
            "source_sha256":source,"inventory":self.inventory()?,"allowed":policy.allowed,"init_sha256":policy.init_sha256,
            "actions":actions,"can_stage":blockers.is_empty(),"blockers":blockers,
            "unverified":["device_firmware","working_state_clean","device_import","device_save","device_recall"]
        });
        if self.profile.is_some() {
            review["firmware_detected"] = true.into();
            review["unverified"] = json!([
                "working_state_clean",
                "device_import",
                "device_save",
                "device_recall"
            ]);
        }
        if create.is_empty() && blockers.is_empty() {
            review["can_stage"] = false.into();
            review["already_satisfied"] = true.into();
        }
        review["plan_id"] = digest(&serde_json::to_vec(&review)?).into();
        Ok(Plan {
            before: self.clone(),
            create,
            review,
            pair_trial: false,
        })
    }

    fn bind(
        &self,
        slot: u8,
        d: &Definition,
        simulated: bool,
        reserved: &mut BTreeSet<String>,
    ) -> Result<Candidate> {
        let ids = if simulated {
            self.catalog.bind(codes(d), |part| {
                Ok(synthetic(&format!("packet/{slot}/{part}")))
            })?
        } else {
            self.catalog.bind(codes(d), fresh_id)?
        };
        ids.ensure_fresh(reserved)?;
        ids.reserve(reserved);
        let native = builder::build_with(d, &ids)?;
        let frame = packet::encode(&self.list, slot, &native)?;
        let entry = Entry::decode(native.into())?;
        ensure!(
            entry.ids == ids && entry.matches(d),
            "H90 staging changed identity or settings"
        );
        Ok(Candidate { entry, frame })
    }

    fn check_others(&self, after: &Self, slots: &BTreeSet<u8>) -> Result<()> {
        ensure!(
            self.profile == after.profile
                && self.list == after.list
                && self.name == after.name
                && after.entries.len() == 99,
            "H90 playlist changed"
        );
        ensure!(
            self.working == after.working && self.working_sha256 == after.working_sha256,
            "H90 working state changed during import"
        );
        for (i, row) in &self.entries {
            if !slots.contains(i) {
                ensure!(
                    Some(row) == after.entries.get(i),
                    "unrelated H90 slot {i} changed"
                );
            }
        }
        Ok(())
    }

    fn verify_saved(
        &self,
        after: &Self,
        targets: &BTreeMap<u8, Definition>,
        programs: &BTreeMap<u8, Vec<u8>>,
    ) -> Result<()> {
        ensure!(
            targets.keys().eq(programs.keys()),
            "staged H90 program set changed"
        );
        self.check_others(after, &targets.keys().copied().collect())?;
        let mut offered = BTreeMap::new();
        for (slot, raw) in programs {
            let (ids, _) = Ids::read(raw)?;
            for (role, id) in ids.identities().into_iter().enumerate() {
                ensure!(
                    offered.insert(id.to_string(), (*slot, role)).is_none(),
                    "duplicate staged H90 identity"
                );
            }
        }
        let mut supplied = self.reserved();
        let mut saved = supplied.clone();
        for (&slot, d) in targets {
            let candidate = Entry::decode(programs[&slot].clone().into())?;
            let entry = after.entries.get(&slot).context("missing saved program")?;
            candidate.ids.ensure_fresh(&supplied)?;
            candidate.ids.reserve(&mut supplied);
            entry.ids.ensure_fresh(&saved)?;
            for (role, id) in entry.ids.identities().into_iter().enumerate() {
                ensure!(
                    offered
                        .get(id)
                        .is_none_or(|binding| *binding == (slot, role)),
                    "H90 saved identity belongs to another target or role"
                );
            }
            entry.ids.reserve(&mut saved);
            self.catalog.check(&entry.ids, codes(d))?;
            self.catalog.check(&candidate.ids, codes(d))?;
            ensure!(
                entry.matches(d)
                    && candidate.matches(d)
                    && reidentify(&entry.raw, candidate.ids.identities())?.as_slice()
                        == &*candidate.raw,
                "H90 saved slot {slot} differs outside identity fields"
            );
        }
        Ok(())
    }
}

impl Plan {
    pub(crate) fn with_selection(mut self, selection: Option<&Value>) -> Result<Self> {
        if let Some(scope) = selection {
            self.review
                .as_object_mut()
                .context("invalid H90 review")?
                .remove("plan_id");
            self.review["collection_selection"] = scope.clone();
            self.review["plan_id"] = digest(&serde_json::to_vec(&self.review)?).into();
        }
        Ok(self)
    }

    pub fn report(&self) -> &Value {
        &self.review
    }

    fn ready(&self, current: &Playlist, expected_id: &str) -> Result<()> {
        ensure!(
            self.review["already_satisfied"] != true,
            "all requested H90 programs are already present"
        );
        ensure!(
            self.review["can_stage"] == true,
            "H90 installation blocked: {}",
            self.review["blockers"]
        );
        ensure!(self.review["plan_id"] == expected_id, "stale H90 plan");
        ensure!(
            current.fingerprint()? == self.before.fingerprint()?,
            "H90 baseline changed"
        );
        Ok(())
    }

    /// Bind new identities after a review. Even the validated in-memory
    /// request has no path to a port or a raw SysEx output file.
    pub fn stage(&self, current: &Playlist, expected_id: &str) -> Result<Staged> {
        self.ready(current, expected_id)?;
        ensure!(
            current.manifest.is_some(),
            "private staging needs a verified capture"
        );
        let mut reserved = current.reserved();
        let mut programs = BTreeMap::new();
        let mut prepared = BTreeMap::new();
        for (&slot, d) in &self.create {
            let c = current.bind(slot, d, false, &mut reserved)?;
            prepared.insert(slot,json!({"native_sha256":digest(&c.entry.raw),"compressed_frame_sha256":digest(&c.frame),
                "envelope_decoded":true,"detached_identities":3}));
            programs.insert(slot, c.entry.raw.to_vec());
        }
        let report = json!({"format":"rigzen.h90-staging","version":1,"plan":self.review,
            "programs":prepared,"offline_only":true,"hardware_ready":false,"transmitted":false});
        Ok(Staged { report, programs })
    }

    pub fn verify_stage(&self, staged: &Staged) -> Result<()> {
        ensure!(
            staged.report == self.stage_report(&staged.programs)?,
            "staging report changed"
        );
        Ok(())
    }

    // An individual operation can re-bind an already reviewed candidate
    // to a checked successor playlist, without generating a new identity.
    fn stage_report(&self, programs: &BTreeMap<u8, Vec<u8>>) -> Result<Value> {
        let id = self.review["plan_id"]
            .as_str()
            .context("missing H90 plan identifier")?;
        self.ready(&self.before, id)?;
        ensure!(
            programs.keys().eq(self.create.keys()),
            "staged program set mismatch"
        );
        let mut reserved = self.before.reserved();
        let mut prepared = BTreeMap::new();
        for (&slot, d) in &self.create {
            let data = &programs[&slot];
            let entry = Entry::decode(data.clone().into())?;
            entry.ids.ensure_fresh(&reserved)?;
            for id in entry.ids.identities() {
                ensure!(
                    id.as_bytes()[14] == b'4'
                        && matches!(id.as_bytes()[19], b'8' | b'9' | b'a' | b'b'),
                    "expected fresh version 4 identity"
                );
            }
            entry.ids.reserve(&mut reserved);
            self.before.catalog.check(&entry.ids, codes(d))?;
            ensure!(
                entry.matches(d) && *data == builder::build_with(d, &entry.ids)?,
                "staged H90 program changed"
            );
            let frame = packet::encode(&self.before.list, slot, data)?;
            prepared.insert(
                slot,
                json!({"native_sha256":digest(data),"compressed_frame_sha256":digest(&frame),
                "envelope_decoded":true,"detached_identities":3}),
            );
        }
        Ok(
            json!({"format":"rigzen.h90-staging","version":1,"plan":self.review,
            "programs":prepared,"offline_only":true,"hardware_ready":false,"transmitted":false}),
        )
    }

    // Use the actual pre-import input as independent evidence when auditing
    // a historical operation. It is never a template for a new candidate.
    pub fn audit_import(&self, candidate: &[u8], after: &Playlist) -> Result<Value> {
        let id = self.review["plan_id"]
            .as_str()
            .context("missing H90 plan identifier")?;
        self.ready(&self.before, id)?;
        ensure!(
            self.create.len() == 1,
            "a historical import must describe exactly one new slot"
        );
        let slot = *self.create.keys().next().context("expected an import")?;
        self.before.verify_saved(
            after,
            &self.create,
            &BTreeMap::from([(slot, candidate.to_vec())]),
        )?;
        let frame = packet::encode(&self.before.list, slot, candidate)?;
        let encoding =
            builder::encoding_evidence(&self.create[&slot], &Ids::read(candidate)?.0, candidate)?;
        Ok(
            json!({"format":"rigzen.h90-import-audit","version":1,"offline_only":true,"hardware_ready":false,
            "plan_id":id,"evidence":"historical_input_and_saved_playlist","slot":slot,
            "input_sha256":digest(candidate),"saved_sha256":digest(&after.entries[&slot].raw),
            "native_encoding":encoding,
            "source_settings_match":true,"non_identity_bytes_match":true,
            "remapped_identities":Ids::read(candidate)?.0.identities().iter().zip(after.entries[&slot].ids.identities()).filter(|(a,b)|**a!=*b).count(),
            "other_slots_unchanged":98,"working_unchanged":true,"reencoded_frame_bytes":frame.len(),
            "rigzen_delivery_verified":false,"freshness_proven":false,"recall_verified":false}),
        )
    }

    pub fn compare_recall(&self, saved: &Playlist, recalled: &Playlist) -> Result<Value> {
        ensure!(self.review["can_stage"] == true, "blocked H90 plan");
        ensure!(
            saved.profile == self.before.profile
                && saved.list == self.before.list
                && saved.name == self.before.name,
            "H90 saved playlist changed during recall"
        );
        let slot = recalled.working.context("no observed H90 working slot")?;
        let expected = self
            .create
            .get(&slot)
            .context("unexpected H90 recall destination")?;
        let entry = recalled
            .entries
            .get(&slot)
            .context("missing recalled H90 slot")?;
        ensure!(
            entry.matches(expected) && recalled.aliases(slot) == [slot],
            "recalled H90 program does not match the installation"
        );
        saved.recalled(recalled, slot)
    }

    pub fn compare_saved(&self, staged: &Staged, after: &Playlist) -> Result<Value> {
        self.verify_stage(staged)?;
        self.before
            .verify_saved(after, &self.create, &staged.programs)?;
        Ok(
            json!({"format":"rigzen.h90-saved-comparison","version":1,"offline_only":true,
            "plan_id":self.review["plan_id"],"created":self.create.keys().collect::<Vec<_>>(),
            "other_slots_unchanged":99-self.create.len(),"saved_files_match":true,"working_unchanged":true,
            "device_write_proven":false,"freshness_proven":false,"recall_verified":false,"hardware_ready":false}),
        )
    }
}

// This is the only request consumer. It receives bytes and explicit routing
// information, never the source definition. Reassign all three identities
// on save to exercise a real import boundary.
fn receive(state: &mut Playlist, slot: u8, frame: &[u8], before: &Entry) -> Result<()> {
    ensure!(
        state.manifest.is_none() && before.blank && state.entries.get(&slot) == Some(before),
        "simulated H90 target changed"
    );
    let data = packet::decode(frame, &state.list, slot)?;
    let incoming = Entry::decode(data.into())?;
    state.catalog.check(&incoming.ids, incoming.codes)?;
    let reserved = state.reserved();
    incoming.ids.ensure_fresh(&reserved)?;
    let replacements = state.catalog.bind(incoming.codes, |part| {
        Ok(synthetic(&format!("saved/{slot}/{part}")))
    })?;
    replacements.ensure_fresh(&reserved)?;
    let bytes = reidentify(&incoming.raw, replacements.identities())?;
    let saved = Entry::decode(bytes.into())?;
    ensure!(
        saved.ids == replacements,
        "H90 simulated save lost an identity"
    );
    state.entries.insert(slot, saved);
    Ok(())
}

pub(crate) fn rehearse(source: &str, programs: &BTreeMap<u8, Definition>) -> Result<Staged> {
    let initial = Playlist::simulated()?;
    let policy = Policy {
        allowed: programs.keys().copied().collect(),
        init_sha256: Some(digest(&initial.entries[&1].raw)),
    };
    let plan = initial.plan(source, programs, &policy)?;
    plan.ready(&initial, plan.review["plan_id"].as_str().unwrap())?;
    ensure!(
        plan.create.len() == programs.len(),
        "rehearsal requires independent H90 creates"
    );
    simulate(
        &initial,
        programs,
        &programs.keys().copied().collect::<Vec<_>>(),
    )
}

impl Plan {
    pub(crate) fn all_new(&self, order: &[u8]) -> bool {
        self.review["can_stage"] == true
            && self.before.profile.is_some()
            && self.before.manifest.is_some()
            && order.len() == self.create.len()
            && order.iter().copied().collect::<BTreeSet<_>>()
                == self.create.keys().copied().collect()
    }

    pub(crate) fn simulate_creates(&self, order: &[u8]) -> Result<Staged> {
        ensure!(
            self.all_new(order),
            "every paired H90 destination must be a reviewed creation"
        );
        self.ready(
            &self.before,
            self.review["plan_id"]
                .as_str()
                .context("missing H90 plan ID")?,
        )?;
        simulate(&self.before, &self.create, order)
    }
}

fn simulate(
    initial: &Playlist,
    programs: &BTreeMap<u8, Definition>,
    order: &[u8],
) -> Result<Staged> {
    ensure!(!order.is_empty(), "missing H90 import order");
    let mut reserved = initial.reserved();
    let mut state = initial.clone();
    let archived = state.manifest.take().is_some();
    let mut staged = BTreeMap::new();
    let mut results = BTreeMap::new();
    for &slot in order {
        let d = programs.get(&slot).context("missing H90 import")?;
        let candidate = initial.bind(slot, d, true, &mut reserved)?;
        let guard = state.clone();
        receive(&mut state, slot, &candidate.frame, &initial.entries[&slot])?;
        guard.check_others(&state, &BTreeSet::from([slot]))?;
        let reply = packet::simulated_response(
            &guard.list,
            slot,
            &guard.entries[&slot],
            &state.entries[&slot],
        )?;
        packet::check_response(
            &reply,
            &guard.list,
            slot,
            &guard.entries[&slot],
            &state.entries[&slot],
        )?;
        staged.insert(slot, candidate.entry.raw.to_vec());
        results.insert(slot,json!({"name":d.name,"dependencies":d.dependencies(),"frame_bytes":candidate.frame.len(),
            "frame_decoded":true,"slot_change_checked":true,"independent_saved_identities":3,"other_slots_unchanged":98,
            "saved_sha256":digest(&state.entries[&slot].raw)}));
    }
    initial.verify_saved(&state, programs, &staged)?;
    let mut recalled = BTreeMap::new();
    for (&slot, d) in programs {
        // Fetch a fresh native value from the receiver by position.
        let raw = state.entries[&slot].raw.to_vec();
        ensure!(
            Definition::read(&raw)? == *d,
            "H90 simulated recall mismatch"
        );
        recalled.insert(slot, raw);
    }
    let report = json!({
        "receiver":if archived {"simulated_clone_of_target"}else{"simulated_empty_playlist"},
        "slots":results,"import_count":programs.len(),"import_order":order,
        "unrelated_slots_unchanged":99-programs.len(),"initial_shared_slots":initial.aliases(order[0]).len(),
        "simulated_recall_match":true,"hardware_ready":false,"transmitted":false,"working_unchanged":true,
        "synthetic_references":!archived,"synthetic_program_identities":true,"device_recall_verified":false
    });
    Ok(Staged {
        programs: recalled,
        report,
    })
}
