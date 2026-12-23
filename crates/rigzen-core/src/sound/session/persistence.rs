use super::*;

impl Track {
    fn publication(&self) -> Result<Stored> {
        let format = self.original.as_ref().map_or(Format::Yaml, |s| s.format);
        // Preserve comments, indentation and line endings on no-op saves of
        // independent files. A compact input must first become standalone.
        if let Some(prior) = &self.original
            && matches!(self.origin, Origin::Independent)
            && self.baseline.as_ref().is_some_and(|d| d.same(&self.draft))
        {
            return Ok(prior.clone());
        }
        Ok(Stored {
            format,
            bytes: self.draft.encode(format)?,
        })
    }

    // A failed publication can mean "already renamed". Recheck by exact
    // contents before allowing any other operation. Never resend on refresh.
    pub(super) fn verify_publication(&mut self, library: &impl Library) -> Result<()> {
        self.stage(Phase::VerificationIncomplete);
        let seen = library.read(&self.key)?;
        let expected = self.uncertain.as_ref().context("no pending publication")?;
        if seen.as_ref() != Some(expected) {
            self.uncertain = None;
            if seen == self.original {
                self.stage(Phase::Interrupted);
                anyhow::bail!("publication interrupted. Original intact. Refresh and preview again")
            }
            self.stage(Phase::LibraryConflict);
            anyhow::bail!("library changed during publication. Reopen the sound")
        }
        let file = seen.context("missing library readback")?;
        let reopened = Document::canonical(&self.key, &file.bytes)?;
        ensure!(
            self.draft.same(&reopened),
            "library readback differs from the accepted sound"
        );
        self.original = Some(file);
        self.uncertain = None;
        self.baseline = Some(reopened);
        self.origin = Origin::Independent;
        self.stage(Phase::Saved);
        Ok(())
    }
}

impl<L: Library> Session<L> {
    pub fn save_preview(&mut self) -> Result<Value> {
        let (auth, t) = self.active()?;
        ensure!(
            matches!(t.phase, Phase::Accepted | Phase::SavePreviewed),
            "accept an audition first"
        );
        t.stage(Phase::Accepted);
        let next = t.publication()?;
        let mut report = json!({"destination":"private_library","format":next.format,
            "previous_sha256":t.original.as_ref().map(|f|digest(&f.bytes)),"next_sha256":digest(&next.bytes),
            "library_writes":usize::from(t.original.as_ref()!=Some(&next)),
            "changes":t.baseline.as_ref().map(|old|diff(&old.fields,&t.draft.fields)),
            "new_entry":t.original.is_none(),"can_save":auth.allow_library_write});
        if auth.allow_library_write {
            let id = auth.issue(t, Phase::SavePreviewed, &report)?;
            // Retain exactly the bytes and format the operator reviewed.
            t.reviewed = Some(next);
            report["save_preview_id"] = id.into();
        }
        report["status"] = self.status();
        Ok(report)
    }

    pub fn save(&mut self, id: &str) -> Result<Value> {
        let (auth, t) = self.active()?;
        ensure!(
            auth.allow_library_write,
            "library updates disabled at startup"
        );
        t.require(Phase::SavePreviewed, id)?;
        let next = t.reviewed.take().context("missing reviewed definition")?;
        t.stage(Phase::Accepted);
        let changed = t.original.as_ref() != Some(&next);
        auth.check()?;
        t.uncertain = Some(next);
        t.stage(Phase::VerificationIncomplete);
        let t = self.track.as_mut().context("missing accepted sound")?;
        if changed {
            self.library
                .publish(
                    &t.key,
                    t.original.as_ref(),
                    t.uncertain.as_ref().context("missing publication")?,
                )
                .context("publication unconfirmed. Refresh before retrying")?;
        }
        t.verify_publication(&self.library)?;
        Ok(
            json!({"destination":"private_library","library_writes":usize::from(changed),
            "file_readback_verified":true,"status":self.status()}),
        )
    }

    pub fn recall(&mut self) -> Result<Value> {
        self.authority.check()?;
        let t = self.track.as_mut().context("open a sound first")?;
        ensure!(t.phase == Phase::Saved, "save to the library first");
        let file = t
            .check_file(&self.library)?
            .context("missing saved definition")?;
        let check = Document::canonical(&t.key, &file.bytes)?;
        ensure!(t.draft.same(&check), "library recall mismatch");
        t.working = Some(check.clone());
        t.applied = Some(check.clone());
        t.draft = check;
        t.stage(Phase::Recalled);
        Ok(json!({"source":"private_library","rebuilt":true,"status":self.status()}))
    }
}
