//! A library selection verifies the exact native save before authorizing one
//! Program Change. Never promote a partial comparison to an edit baseline.
use super::*;
use crate::h90::install::{RecordedRecall, RestoredLibrary, ReturnEvidence};
use crate::{digest, h90::tone::NativeDraft};

const DISCARDED: &str = "discard_interrupted_pre_delay_sha256";
const POSITION: &str = "discard_interrupted_position_sha256";
const HOME: &str = "clean_return_sha256";
const INCOMPLETE: &str = "incomplete_feedback_sha256";
const FAILED_EVENTS: &str = "failed_outward_events_sha256";
const REVERSED: &str = "restored_edit_sha256";

/// Created only by replaying both selection legs and any verified
/// restoration. Never import an approval, arbitrary digest or counter.
#[derive(PartialEq, Eq)]
pub struct ClosedLibraryReturn {
    home: String,
    draft: String,
    slot: u8,
    return_id: String,
    confirmed_start: String,
    confirmed_destination: String,
    confirmed_snapshot: String,
    confirmed_events: Vec<u8>,
}

fn confirmed(record: &RecordedRecall, slot: u8) -> Result<()> {
    let checked = record
        .log
        .selection_receipt(slot, Some((&record.snapshot, &record.events)))?;
    ensure!(
        record.read.matches_clean(&record.log.after, slot)?
            && checked["feedback"]["working_body_match"] == true
            && checked["feedback"]["property_value_match"] == true,
        "missing exact clean H90 selection and both notifications"
    );
    Ok(())
}

impl Playlist {
    pub(in crate::h90::install) fn library_observation(
        &self,
        observed: &Playlist,
        slot: u8,
    ) -> Result<Value> {
        ensure!(
            self.profile.is_some()
                && self.profile == observed.profile
                && self.manifest.is_some()
                && observed.manifest.is_some()
                && self.list == observed.list
                && self.name == observed.name
                && self.entries.len() == 99
                && self.entries == observed.entries,
            "H90 saved playlist changed during library selection"
        );
        ensure!(
            observed.working == Some(slot)
                && observed.edit_marker.is_none()
                && observed.library_working.is_some()
                && self.entries.get(&slot).is_some_and(|e| !e.blank)
                && self.aliases(slot) == [slot],
            "expected exact H90 library identity, routing and clean selection"
        );
        // Keep the receipt stable when additional knob comparisons are added.
        Ok(
            json!({"slot":slot,"saved_playlist_unchanged":true,"saved_positions_compared":99,
            "observation_sha256":observed.fingerprint()?,"working_identity_and_labels_match":true,
            "routing_match":true,"complete_working_state_verified":false,
            "recall_cause_verified":false,"hardware_ready":false}),
        )
    }
}

impl NativeDraft {
    pub fn closed_library_return(
        &self,
        first: &RecordedRecall,
        back: &RecordedRecall,
        restored: Option<&RestoredLibrary>,
        previous: Option<&ClosedLibraryReturn>,
    ) -> Result<ClosedLibraryReturn> {
        let saved = &first.log.before;
        let home = saved.working.context("missing H90 original position")?;
        let slot = first
            .log
            .after
            .working
            .context("missing H90 audition position")?;
        ensure!(
            restored.is_none_or(|r| matches!(r.evidence, ReturnEvidence::Reversal(_))),
            "discarded H90 work cannot start another audition"
        );
        let returned = self.audition_return(saved, &first.log, home, restored, previous)?;
        returned.verify(&back.log)?;
        confirmed(first, slot)?;
        confirmed(back, home)?;
        back.log.after.require_known_start()?;
        Ok(ClosedLibraryReturn {
            home: back.log.after.fingerprint()?,
            confirmed_start: first.log.before.fingerprint()?,
            confirmed_destination: first.log.after.fingerprint()?,
            confirmed_snapshot: digest(&first.snapshot),
            confirmed_events: first.events.clone(),
            draft: returned.preview["source_sha256"]
                .as_str()
                .context("missing H90 draft digest")?
                .into(),
            slot,
            return_id: returned.preview["selection_id"]
                .as_str()
                .context("missing H90 return ID")?
                .into(),
        })
    }

    /// Return only from a repeated audition with a retained, truncated
    /// notification. This creates neither an outward receipt nor a session.
    pub fn return_after_incomplete_feedback<'a>(
        &self,
        saved: &Playlist,
        pending: &'a RecordedRecall,
        slot: u8,
        previous: &ClosedLibraryReturn,
        claim: &[u8],
        recheck: &crate::h90::install::WorkingObservation,
    ) -> Result<Selection<'a>> {
        let log = &pending.log;
        let target = previous.slot;
        ensure!(
            claim == log.intent
                && previous.confirmed_start == previous.home
                && previous.home == saved.fingerprint()?
                && log.before.fingerprint()? == previous.home
                && log.after.fingerprint()? == previous.confirmed_destination
                && pending.read.matches_clean(&log.after, target)?
                && recheck.matches_clean(&log.after, target)?
                && previous.confirmed_snapshot == digest(&pending.snapshot),
            "expected the original repeated H90 selection claim, clean target and exact independent read"
        );
        let ordinary = self.audition_return(saved, log, slot, None, Some(previous))?;
        crate::h90::sysex::recall::incomplete_repeat(&previous.confirmed_events, &pending.events)?;
        ensure!(
            log.after
                .check_library_events(target, &pending.snapshot, &pending.events)
                .is_err(),
            "a complete H90 selection cannot request feedback recovery"
        );
        let mut proof = ordinary.preview["library_save"].clone();
        let failed = digest(&pending.events);
        proof[INCOMPLETE] = digest(&serde_json::to_vec(&json!({
            "format":"rigzen.h90.incomplete-feedback","version":1,
            "previous_return_id":previous.return_id,"original_claim_sha256":digest(claim),
            "confirmed_events_sha256":digest(&previous.confirmed_events),
            "failed_events_sha256":failed,"target_sha256":previous.confirmed_destination,
            "recheck_sha256":previous.confirmed_destination,"home_sha256":previous.home,
            "slot":slot,"outward_feedback_verified":false
        }))?)
        .into();
        proof[HOME] = json!(previous.home);
        proof[FAILED_EVENTS] = failed.into();
        Selection::library(
            &log.after,
            slot,
            &proof,
            Some(&ordinary.preview["return_from_selection"]),
        )
    }

    /// Require a verified reversal or the separate proof of a stopped
    /// pre-delay exercise. The ordinary library return requires a clean slot.
    pub fn library_restored_return<'a>(
        &self,
        saved: &Playlist,
        first: &RecallObservation,
        slot: u8,
        restored: &'a super::super::RestoredLibrary,
    ) -> Result<Selection<'a>> {
        let normal = self.library_return(saved, first, slot)?;
        Self::with_restoration(normal, first, slot, restored)
    }

    fn with_restoration<'a>(
        normal: Selection<'_>,
        first: &RecallObservation,
        slot: u8,
        restored: &'a RestoredLibrary,
    ) -> Result<Selection<'a>> {
        let before = &restored.playlist;
        ensure!(
            normal.preview["return_from_selection"] == restored.selection_id
                && before.working == first.after.working
                && before.profile == first.after.profile
                && before.list == first.after.list
                && before.name == first.after.name
                && before.manifest.is_some()
                && before.entries == first.after.entries,
            "H90 edit reversal belongs to another selection or playlist"
        );
        before.require_alternate(slot)?;
        let mut proof = normal.preview["library_save"].clone();
        let (field, digest) = match &restored.evidence {
            ReturnEvidence::InterruptedPreDelay(id) => (DISCARDED, id),
            ReturnEvidence::InterruptedPosition(id) => {
                first.before.require_known_start()?;
                proof[HOME] = first.before.fingerprint()?.into();
                (POSITION, id)
            }
            ReturnEvidence::Reversal(id) => (REVERSED, id),
        };
        proof[field] = digest.clone().into();
        Selection::library(
            before,
            slot,
            &proof,
            Some(&normal.preview["return_from_selection"]),
        )
    }

    pub fn library_selection<'a>(&self, prior: &'a Playlist, slot: u8) -> Result<Selection<'a>> {
        self.library_audition(prior, slot, None)
    }

    /// Same one-shot selection, optionally following a closed return.
    /// Only its deterministic return ID changes the next approval.
    pub fn library_audition<'a>(
        &self,
        prior: &'a Playlist,
        slot: u8,
        previous: Option<&ClosedLibraryReturn>,
    ) -> Result<Selection<'a>> {
        prior.require_known_start()?;
        prior.require_alternate(prior.working.context("missing original slot")?)?;
        let mut proof = self.verify_saved_for(prior, slot)?;
        if let Some(cycle) = previous {
            ensure!(
                slot == cycle.slot
                    && prior.fingerprint()? == cycle.home
                    && proof["draft_sha256"] == cycle.draft,
                "new H90 audition requires the same draft, position and exact clean returned playlist"
            );
            proof["after_return"] = json!(cycle.return_id);
        }
        Selection::library(prior, slot, &proof, None)
    }

    /// Only the original selection is permitted, after independently
    /// replaying the draft-bound outward selection and both archives.
    pub fn library_return<'a>(
        &self,
        saved: &Playlist,
        first: &'a RecallObservation,
        slot: u8,
    ) -> Result<Selection<'a>> {
        self.audition_return(saved, first, slot, None, None)
    }

    pub fn audition_return<'a>(
        &self,
        saved: &Playlist,
        first: &'a RecallObservation,
        slot: u8,
        restored: Option<&'a RestoredLibrary>,
        previous: Option<&ClosedLibraryReturn>,
    ) -> Result<Selection<'a>> {
        ensure!(
            saved.working == Some(slot),
            "expected the original H90 working slot"
        );
        let destination = first
            .after
            .working
            .context("missing H90 library selection")?;
        let outward = self.library_audition(saved, destination, previous)?;
        outward.verify(first)?;
        first.after.require_alternate(slot)?;
        let proof = self.verify_saved_for(&first.after, destination)?;
        let normal = Selection::library(
            &first.after,
            slot,
            &proof,
            Some(&outward.preview["selection_id"]),
        )?;
        match restored {
            Some(proof) => Self::with_restoration(normal, first, slot, proof),
            None => Ok(normal),
        }
    }
}

impl<'a> Selection<'a> {
    pub(in crate::h90::install) fn library(
        prior: &'a Playlist,
        slot: u8,
        proof: &Value,
        first: Option<&Value>,
    ) -> Result<Self> {
        let entry = prior
            .entries
            .get(&slot)
            .context("invalid library selection")?;
        let position = proof.get(POSITION).is_some();
        let discard = position || proof.get(DISCARDED).is_some();
        let incomplete = proof.get(INCOMPLETE).is_some();
        let digest_field = |k: &str| {
            proof[k]
                .as_str()
                .is_some_and(|id| id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        };
        ensure!(
            (position || incomplete) == proof.get(HOME).is_some()
                && incomplete == proof.get(FAILED_EVENTS).is_some(),
            "unexpected H90 clean return binding"
        );
        if incomplete {
            ensure!(
                first.is_some()
                    && prior.edit_marker.is_none()
                    && !discard
                    && proof.get(REVERSED).is_none()
                    && proof.get("live_save").is_none()
                    && digest_field(HOME)
                    && digest_field(INCOMPLETE)
                    && digest_field(FAILED_EVENTS),
                "invalid H90 incomplete notification return proof"
            );
        }
        if discard {
            ensure!(
                first.is_some()
                    && prior.edit_marker == Some(1)
                    && if position {
                        proof.get(DISCARDED).is_none()
                            && digest_field(POSITION)
                            && digest_field(HOME)
                    } else {
                        digest_field(DISCARDED)
                    }
                    && proof.get(REVERSED).is_none()
                    && proof.get("live_save").is_none(),
                "invalid interrupted H90 return proof"
            );
        }
        let (operation, step) = if first.is_some() && (proof[REVERSED].is_string() || discard) {
            ("return", TrialStep::ReviewedReturn)
        } else if first.is_some() {
            ("return", TrialStep::LibraryReturn)
        } else if proof["live_save"].is_object() {
            ensure!(
                prior.edit_marker == Some(1)
                    && prior.working
                        == Some(serde_json::from_value(
                            proof["live_save"]["working_slot"].clone()
                        )?)
                    && proof["live_save"]["save_id"].is_string()
                    && proof["live_save"]["post_save_sha256"] == prior.fingerprint()?,
                "missing exact H90 saved edit and post-save inventory"
            );
            ("recall", TrialStep::SavedEdit)
        } else {
            ("recall", TrialStep::Library)
        };
        let mut preview = json!({"format":"rigzen.h90-library-selection","version":1,
            "library_trial":operation,"before_sha256":prior.fingerprint()?,
            "source_sha256":proof["draft_sha256"],"saved_sha256":digest(&entry.raw),
            "library_save":proof,"return_from_selection":first,"from_slot":prior.working,"slot":slot,
            "channel":1,"program_change":slot-1,"max_messages":1,"saved_programs_to_preserve":99,
            "persistent_write":false,"automatic_retry":false,"automatic_return":false});
        if step == TrialStep::SavedEdit {
            preview["requires_leave_saved_edit"] = true.into();
        }
        if incomplete {
            preview["return_after_incomplete_feedback"] = true.into();
            preview["outward_feedback_verified"] = false.into();
            preview["outward_recall_verified"] = false.into();
            preview["outward_feedback_failure"] = "truncated_working_notification".into();
            preview["return_only"] = true.into();
            preview["working_edits_allowed"] = false.into();
            preview["recheck_matches_confirmed_destination"] = true.into();
        }
        if discard {
            if position {
                preview["discard_interrupted_position"] = true.into();
                preview["exercise_verified"] = false.into();
                preview["position_and_display_restored"] = true.into();
                preview["scalar_difference_f32_steps"] = 1.into();
            } else {
                preview["discard_interrupted_pre_delay"] = true.into();
            }
            preview["working_restored"] = false.into();
        }
        let id = digest(&serde_json::to_vec(&preview)?);
        let mut transition = Transition::checked(prior, slot, &id, 1, Some(step))?;
        preview["selection_id"] = id.into();
        transition.intent = preview.clone();
        Ok(Self {
            transition,
            preview,
        })
    }
}

impl RecallObservation {
    // Recompute the transport receipt only. Selection::verify separately
    // requires the exact source, original playlist and full transition.
    pub(super) fn library_receipt(&self, slot: u8, intent: &Value) -> Result<Value> {
        let first = match intent["library_trial"].as_str() {
            Some("recall") => {
                if !intent["library_save"]["live_save"].is_object() {
                    self.before.require_known_start()?;
                }
                None
            }
            Some("return") => {
                self.before.require_alternate(slot)?;
                Some(&intent["return_from_selection"])
            }
            _ => anyhow::bail!("invalid library recall intent"),
        };
        let proof = &intent["library_save"];
        let trial = if first.is_some() {
            self.before
                .working
                .context("missing H90 library selection")?
        } else {
            slot
        };
        let entry = self
            .before
            .entries
            .get(&trial)
            .context("unknown H90 library slot")?;
        ensure!(
            proof["slot"] == trial
                && proof["saved_sha256"] == digest(&entry.raw)
                && proof["saved_file_matches"] == true,
            "invalid H90 library save evidence"
        );
        Selection::library(&self.before, slot, proof, first)?
            .transition
            .verify(self)
    }
}
