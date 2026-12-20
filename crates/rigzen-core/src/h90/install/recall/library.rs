//! A library selection verifies the exact native save before authorizing one
//! Program Change. Never promote a partial comparison to an edit baseline.
use super::*;
use crate::h90::install::ReturnEvidence;
use crate::{digest, h90::tone::NativeDraft};

const DISCARDED: &str = "discard_interrupted_pre_delay_sha256";
const REVERSED: &str = "restored_edit_sha256";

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
        prior.require_known_start()?;
        prior.require_alternate(prior.working.context("missing original slot")?)?;
        let proof = self.verify_saved_for(prior, slot)?;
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
        ensure!(
            saved.working == Some(slot),
            "expected the original H90 working slot"
        );
        let destination = first
            .after
            .working
            .context("missing H90 library selection")?;
        let outward = self.library_selection(saved, destination)?;
        outward.verify(first)?;
        first.after.require_alternate(slot)?;
        let proof = self.verify_saved_for(&first.after, destination)?;
        Selection::library(
            &first.after,
            slot,
            &proof,
            Some(&outward.preview["selection_id"]),
        )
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
        let discard = proof.get(DISCARDED).is_some();
        if discard {
            ensure!(
                first.is_some()
                    && prior.edit_marker == Some(1)
                    && proof[DISCARDED].as_str().is_some_and(
                        |id| id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit())
                    )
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
        if discard {
            preview["discard_interrupted_pre_delay"] = true.into();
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
