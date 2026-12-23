//! One inactive H90 position. An initialization is a destructive operation,
//! separate from the creation policy and never a general overwrite permit.
use super::*;

pub struct Initialization<'a> {
    target: &'a Playlist,
    slot: u8,
    candidate: Entry,
    frame: Option<Vec<u8>>,
    review: Value,
    id: String,
    attempt: String,
}

pub struct InitPermit<'a>(Initialization<'a>);

impl Playlist {
    // The H90 assigns real IDs to both empty sides on import. Only a complete
    // target inventory can establish the Thru binding and their uniqueness.
    pub(super) fn recognize_imported_inits(&mut self) -> Result<()> {
        let profile = self.device_profile()?;
        let Some(thru) = profile.effect_reference(crate::h90::models::BOOK.thru.name) else {
            return Ok(());
        };
        let mut recognized = Vec::new();
        for (&slot, entry) in &self.entries {
            if entry.blank
                || entry.catalog_only
                || entry.name != "INIT Program"
                || entry.codes != [0, 0]
                || !entry.ids.references.iter().all(|r| r == thru)
                || !profile.owns_scope(&entry.ids.scope)
                || builder::empty(&entry.ids)?.as_slice() != entry.raw.as_ref()
            {
                continue;
            }
            let mut reserved = BTreeSet::from([self.list.clone(), EMPTY.to_owned()]);
            profile.reserve(&mut reserved);
            for (&other, row) in &self.entries {
                if other != slot {
                    row.ids.reserve(&mut reserved);
                }
            }
            if entry.ids.ensure_fresh(&reserved).is_ok() {
                recognized.push(slot);
            }
        }
        for slot in recognized {
            self.entries
                .get_mut(&slot)
                .context("missing INIT slot")?
                .blank = true;
        }
        Ok(())
    }
}

impl<'a> Initialization<'a> {
    /// Construct an empty program from the current target's independent
    /// effect directory. A staged file may supply only the fresh program ID.
    pub fn prepare(target: &'a Playlist, slot: u8, staged: Option<&[u8]>) -> Result<Self> {
        target.require_known_start()?;
        let old = target
            .entries
            .get(&slot)
            .context("H90 slot must be in 1..99")?;
        ensure!(
            target.working != Some(slot),
            "cannot initialize the active H90 slot"
        );
        let profile = target.device_profile()?;
        let thru = profile
            .effect_reference(crate::h90::models::BOOK.thru.name)
            .context("missing Thru effect in H90 directory")?;
        let candidate = if old.blank {
            old.clone()
        } else {
            ensure!(
                target.aliases(slot) == [slot],
                "cannot initialize a shared H90 program"
            );
            let program = match staged {
                Some(raw) => Ids::read(raw)?.0.program,
                None => fresh_id("program")?,
            };
            ensure!(
                canonical_id(&program)
                    && program.as_bytes()[14] == b'4'
                    && matches!(program.as_bytes()[19], b'8' | b'9' | b'a' | b'b')
                    && !target.reserved().contains(&program),
                "invalid or reused INIT identity"
            );
            let ids = Ids {
                program,
                sides: [EMPTY.to_owned(), EMPTY.to_owned()],
                references: [thru.to_owned(), thru.to_owned()],
                scope: old.ids.scope.clone(),
            };
            Entry::decode_target(builder::empty(&ids)?.into(), profile)?
        };
        ensure!(
            candidate.blank
                && candidate.ids.references.iter().all(|r| r == thru)
                && candidate.ids.scope == old.ids.scope
                && profile.owns_scope(&candidate.ids.scope),
            "unrecognized H90 INIT binding"
        );
        target.catalog.check(&candidate.ids, [0, 0])?;
        ensure!(
            staged.is_none_or(|bytes| bytes == candidate.raw.as_ref()),
            "INIT review changed"
        );
        let frame = if old.blank {
            None
        } else {
            Some(packet::encode_init(&target.list, slot, &candidate.raw)?)
        };
        let fingerprint = target.fingerprint()?;
        // Restaging creates a different program identity, but must never
        // allow a second attempt against the same baseline and position.
        let attempt = digest(&serde_json::to_vec(&(
            "h90-init-attempt-v1",
            &fingerprint,
            slot,
        ))?);
        let mut review = json!({
            "format":"rigzen.h90-init","version":1,"experimental":true,
            "operation":if old.blank {"already_initialized"} else {"initialize"},
            "playlist_sha256":fingerprint,"slot":slot,"working_slot":target.working,
            "previous_name":old.name,"previous_sha256":digest(&old.raw),
            "candidate_sha256":digest(&candidate.raw),
            "request_sha256":frame.as_ref().map(|f|digest(f)),
            "configuration_writes":usize::from(!old.blank),"destructive":!old.blank,
            "requires_new_readback":!old.blank,"device_access":false,
            "device_write_allowed":false,"automatic_retry":false,"recall":false
        });
        let id = digest(&serde_json::to_vec(&review)?);
        review["init_id"] = json!(id);
        Ok(Self {
            target,
            slot,
            candidate,
            frame,
            review,
            id,
            attempt,
        })
    }

    pub fn preview(&self) -> &Value {
        &self.review
    }
    pub fn candidate(&self) -> &[u8] {
        &self.candidate.raw
    }
    pub fn attempt_id(&self) -> &str {
        &self.attempt
    }

    /// Compare encoding with a separately observed empty program. No
    /// reference bytes or identities are copied into a submission.
    pub fn compare_reference(&self, archive: &Playlist, position: u8) -> Result<Value> {
        let reference = archive.init_digest(position)?;
        ensure!(
            archive.device_profile()? == self.target.device_profile()?,
            "different H90 reference device or effect directory"
        );
        let observed = &archive.entries[&position];
        ensure!(
            observed.ids.scope == self.candidate.ids.scope
                && observed.ids.references == self.candidate.ids.references
                && builder::empty(&observed.ids)?.as_slice() == observed.raw.as_ref(),
            "saved H90 INIT differs from the canonical encoding"
        );
        Ok(
            json!({"slot":position,"init_sha256":reference,"encoding_matches":true,
            "device_delivery_verified":false}),
        )
    }

    fn intent(&self) -> Value {
        json!({"format":"rigzen.h90-init-intent","version":1,"init_id":self.id,
               "attempt_id":self.attempt,"slot":self.slot,"delivery":"unknown","automatic_retry":false})
    }

    fn check_before(&self, state: &Playlist) -> Result<()> {
        state.require_known_start()?;
        ensure!(
            state.fingerprint()? == self.target.fingerprint()?
                && state.entries == self.target.entries
                && state.profile == self.target.profile,
            "H90 differs from the reviewed initialization target"
        );
        Ok(())
    }

    fn check_after(&self, state: &Playlist, response: Option<&[u8]>) -> Result<String> {
        self.target.check_others(state, &[self.slot].into())?;
        state.require_known_start()?;
        let saved = &state.entries[&self.slot];
        let init = state.init_digest(self.slot)?;
        // An imported INIT may acquire three new identities. A side must
        // never reuse the staged program ID or any pre-import identity.
        if saved.ids.sides != [EMPTY, EMPTY] {
            saved.ids.ensure_fresh(&self.target.reserved())?;
            ensure!(
                !saved.ids.sides.contains(&self.candidate.ids.program),
                "INIT side reused the staged program identity"
            );
        }
        ensure!(
            saved.ids.scope == self.candidate.ids.scope
                && saved.ids.references == self.candidate.ids.references
                && builder::empty(&saved.ids)?.as_slice() == saved.raw.as_ref()
                && !self.target.reserved().contains(&saved.ids.program)
                && state.aliases(self.slot) == [self.slot],
            "unexpected saved H90 INIT settings or identity"
        );
        if let Some(reply) = response {
            packet::check_response(
                reply,
                &self.target.list,
                self.slot,
                &self.target.entries[&self.slot],
                saved,
            )?;
        }
        Ok(init)
    }

    pub fn verify(
        &self,
        before: &Playlist,
        intent: &[u8],
        after: &Playlist,
        response: Option<&[u8]>,
    ) -> Result<Value> {
        ensure!(
            self.frame.is_some() && intent == serde_json::to_vec_pretty(&self.intent())?,
            "H90 initialization intent differs from the review"
        );
        self.check_before(before)?;
        let init = self.check_after(after, response)?;
        Ok(
            json!({"format":"rigzen.h90-init-result","version":1,"slot":self.slot,
            "init_id":self.id,"init_sha256":init,"after_sha256":after.manifest,
            "verified_saved_init":true,"working_unchanged":true,"other_slots_unchanged":98,
            "notification_matches":response.is_some(),"response_sha256":response.map(digest),
            "delivery_confirmed":response.is_some(),"recall_verified":false,"automatic_retry":false}),
        )
    }

    pub fn simulate(&self) -> Result<Value> {
        if let Some(frame) = &self.frame {
            let raw = packet::decode_init(frame, &self.target.list, self.slot)?;
            let received = Entry::decode_target(raw.into(), self.target.device_profile()?)?;
            ensure!(received == self.candidate, "INIT packet lost settings");
            let mut state = self.target.clone();
            let mut ids = received.ids;
            ids.program = synthetic(&format!("simulated INIT/{}", self.id));
            ids.sides =
                ["a", "b"].map(|side| synthetic(&format!("simulated INIT/{side}/{}", self.id)));
            let saved =
                Entry::decode_target(builder::empty(&ids)?.into(), state.device_profile()?)?;
            let response = packet::simulated_response(
                &state.list,
                self.slot,
                &state.entries[&self.slot],
                &saved,
            )?;
            state.entries.insert(self.slot, saved);
            state.recognize_imported_inits()?;
            state.manifest = Some(digest(b"simulated H90 INIT"));
            self.check_after(&state, Some(&response))?;
            ensure!(
                Initialization::prepare(&state, self.slot, None)?
                    .frame
                    .is_none(),
                "repeat initialization is not a no-op"
            );
        }
        Ok(
            json!({"simulated":true,"simulated_saves":usize::from(self.frame.is_some()),
            "repeat_configuration_writes":0,"device_access":false,"saved_on_device":false}),
        )
    }

    pub fn authorize(
        self,
        id: &str,
        replace: bool,
        muted: bool,
        clean: bool,
    ) -> Result<InitPermit<'a>> {
        ensure!(
            self.frame.is_some(),
            "H90 position is already initialized. No write needed"
        );
        ensure!(
            id == self.id && replace && muted && clean,
            "confirm the exact H90 initialization, replacement, muted monitoring and clean working state"
        );
        self.simulate()?;
        Ok(InitPermit(self))
    }
}

impl InitPermit<'_> {
    pub fn record(&self) -> &Value {
        self.0.preview()
    }
    pub fn candidate(&self) -> &[u8] {
        self.0.candidate()
    }

    /// A final read fences the journal boundary. Even a lost response
    /// requires a complete post-read. There is deliberately no retry edge.
    pub fn deliver(self, session: &mut impl Delivery) -> Result<Value> {
        let plan = self.0;
        let frame = plan.frame.as_deref().context("no INIT required")?;
        let before = session.observe(CaptureStep::Before)?;
        plan.check_before(&before)?;
        let intent = plan.intent();
        session.journal(&intent)?;
        plan.check_before(&session.observe(CaptureStep::Check)?)?;
        let response = session.submit(Submission { frame });
        let after = session
            .observe(CaptureStep::After)
            .context("uncertain H90 initialization. Inspect without retrying")?;
        let response = response
            .context("missing H90 INIT acknowledgement. Verify the saved state without retrying")?;
        plan.verify(
            &before,
            &serde_json::to_vec_pretty(&intent)?,
            &after,
            Some(&response),
        )
        .context("H90 initialization not verified. Preserve the journal and do not retry")
    }
}

#[cfg(test)]
mod tests;
