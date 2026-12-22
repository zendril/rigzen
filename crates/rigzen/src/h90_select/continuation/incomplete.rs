//! A separate exit from a repeated selection with failed feedback. Never
//! construct a successful outward receipt, replace its events or resume work.
use super::*;
use rigzen_core::h90::install::{Playlist, Selection, WorkingObservation};

struct Pending {
    prior: Continuation,
    observed: RecordedRecall,
    claim: Vec<u8>,
    recheck: WorkingObservation,
}

impl Pending {
    fn read(draft: &NativeDraft, dir: &Path, recheck: &Path) -> Result<Self> {
        let root = parent(dir)?;
        ensure!(
            sibling(&root, dir)? != sibling(&root, recheck)?
                && std::fs::read_dir(dir)?.count() == 5
                && !crate::h90_library_create::result_recorded(dir)?,
            "expected a separate H90 recheck and a stopped selection without a result"
        );
        let link =
            Link::from_dir(dir)?.context("only a repeated H90 audition can use this return")?;
        let prior = Continuation::resolve(root, link, draft)?;
        let log = RecallObservation {
            before: archive::checked(&dir.join("before"))?.installation_playlist()?,
            after: archive::checked(&dir.join("after"))?.installation_playlist()?,
            intent: archive::member(dir, "intent.json")?,
        };
        let claim = marker(dir, &log)?;
        Ok(Self {
            prior,
            claim,
            observed: h90_live::recorded(dir, log)?,
            recheck: archive::checked(recheck)?.working_observation()?,
        })
    }

    fn review(&self, draft: &NativeDraft, home: &Playlist, slot: u8) -> Result<Selection<'_>> {
        draft.return_after_incomplete_feedback(
            home,
            &self.observed,
            slot,
            &self.prior.proof,
            &self.claim,
            &self.recheck,
        )
    }

    // Claim the original outward ID as well as the evidence-specific return
    // ID. Different damaged bytes must not create a second departure.
    fn recovery_claim(&self, plan: &Selection<'_>) -> Result<String> {
        let outward = plan.preview()["return_from_selection"]
            .as_str()
            .context("missing H90 outward selection")?;
        ensure!(
            outward.len() == 64 && outward.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid H90 outward selection"
        );
        Ok(format!("h90-feedback-return-{outward}.attempt.json"))
    }

    fn verify(&self, plan: &Selection<'_>, dir: &Path, slot: u8) -> Result<Value> {
        self.prior.check(dir, true)?;
        ensure!(
            archive::member(&self.prior.root, &self.recovery_claim(plan)?)?
                == serde_json::to_vec_pretty(plan.preview())?,
            "missing or changed H90 feedback return claim"
        );
        verify(plan, dir, slot)
    }
}

impl Select {
    pub(in crate::h90_select) fn incomplete_feedback(
        &self,
        draft: &NativeDraft,
        home: &Playlist,
    ) -> Result<Value> {
        ensure!(
            self.return_after_incomplete_feedback
                && self.live_history.is_empty()
                && self.forward_edit.is_none()
                && self.reverse_edit.is_none()
                && self.after_return.is_none()
                && !self.reload_matching
                && !self.trial_h90_pair
                && !self.discard_unreported_edits
                && !self.discard_interrupted_position
                && !self.discard_interrupted_pre_delay,
            "H90 feedback recovery permits only a clean return without edits"
        );
        let outward = self
            .return_trial
            .as_deref()
            .context("missing H90 repeated selection")?;
        let recheck = self.recheck.as_deref().context("missing H90 recheck")?;
        let evidence = Pending::read(draft, outward, recheck)?;
        let plan = evidence.review(draft, home, self.slot)?;
        if let Some(dir) = &self.verify {
            return evidence.verify(&plan, dir, self.slot);
        }
        let name = evidence.recovery_claim(&plan)?;
        let recovery = evidence.prior.root.join(&name);
        ensure!(
            matches!(recovery.symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound),
            "H90 feedback return already attempted. Inspect the journal without resending"
        );
        evidence.prior.unclaimed(plan.preview())?;
        if !self.execute {
            return Ok(plan.preview().clone());
        }
        let id = self
            .selection_id
            .as_deref()
            .context("missing H90 feedback return approval")?;
        let out = self
            .out
            .as_deref()
            .context("missing H90 return directory")?;
        evidence.prior.destination(out)?;
        ensure!(
            plan.preview()["selection_id"] == id
                && self.muted
                && self.confirm_clean
                && self.confirm_pc_map,
            "confirm the exact reviewed H90 feedback return, muted monitoring, clean program and isolated PC map"
        );
        #[cfg(windows)]
        {
            let marker = evidence
                .prior
                .root
                .join(format!("h90-select-{id}.attempt.json"));
            let intent = serde_json::to_vec_pretty(plan.preview())?;
            plan.return_after_incomplete_feedback(
                id,
                self.muted,
                self.confirm_clean,
                self.confirm_pc_map,
                |permit| {
                    crate::live::guarded_h90_role(permit, out, &marker, || {
                        let confirmed = Pending::read(draft, outward, recheck)?;
                        let current = confirmed.review(draft, home, self.slot)?;
                        ensure!(
                            current.preview()["selection_id"] == id
                                && archive::member(out, "intent.json")? == intent
                                && archive::member(
                                    &evidence.prior.root,
                                    &format!("h90-select-{id}.attempt.json")
                                )? == intent,
                            "H90 recovery evidence or selection claim changed before delivery"
                        );
                        crate::write_new(&recovery, &intent)?;
                        ensure!(
                            archive::member(&evidence.prior.root, &name)? == intent,
                            "H90 feedback return claim changed"
                        );
                        Ok(())
                    })
                },
            )?;
            let mut report =
                evidence.verify(&evidence.review(draft, home, self.slot)?, out, self.slot)?;
            report["offline_verification"] = false.into();
            Ok(report)
        }
        #[cfg(not(windows))]
        anyhow::bail!("live H90 selection requires native Windows")
    }
}
