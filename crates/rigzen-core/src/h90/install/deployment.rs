//! All saved comparisons start with a complete checked target playlist.
//! Never equate a display name or active effect snapshot with a saved file.
use super::{Definition, Entry, Playlist};
use crate::{h90::tone::PortableProgram, sound::deployment::Finding};
use anyhow::{Context, Result, ensure};
use std::collections::BTreeSet;

pub(crate) enum ProgramGoal<'a> {
    Source(&'a Definition),
    Portable(&'a PortableProgram),
}

impl ProgramGoal<'_> {
    fn matches(&self, playlist: &Playlist, entry: &Entry) -> Result<bool> {
        if entry.blank {
            return Ok(false);
        }
        match self {
            Self::Source(d) => Ok(entry.matches(d)),
            // A different title rules out an exact match. An equal title
            // still requires a complete saved-settings comparison.
            Self::Portable(p) if entry.name != p.name => Ok(false),
            Self::Portable(p) => {
                let profile = playlist.device_profile()?;
                let name = |index: usize| {
                    profile
                        .effect_name(&entry.ids.references[index])
                        .context("missing saved algorithm")
                };
                p.matches_saved(&entry.raw, [name(0)?, name(1)?])
            }
        }
    }
}

impl Playlist {
    pub(crate) fn deployment_binding(&self, prior: Option<&Self>) -> Result<String> {
        self.device_profile()?;
        ensure!(
            self.manifest.is_some() && self.entries.len() == 99,
            "expected a complete H90 target archive"
        );
        if let Some(old) = prior {
            ensure!(
                old.manifest.is_some()
                    && old.profile == self.profile
                    && old.list == self.list
                    && old.entries.len() == 99,
                "H90 baseline must cover the same device and playlist"
            );
        }
        Ok(crate::digest(&serde_json::to_vec(&(
            self.fingerprint()?,
            prior.map(Self::fingerprint).transpose()?,
        ))?))
    }

    pub(crate) fn deployment_slot(
        &self,
        slot: u8,
        goal: ProgramGoal<'_>,
        baseline: Option<&Self>,
        key: &str,
        blockers: &mut BTreeSet<String>,
    ) -> Result<Finding> {
        let profile = self.device_profile()?;
        let available = match &goal {
            ProgramGoal::Source(d) => self.catalog.requirements(d)?["available"] == true,
            ProgramGoal::Portable(p) => p
                .names()
                .iter()
                .all(|name| profile.effect_reference(name).is_some()),
        };
        if !available {
            blockers.insert(format!("{key}: unresolved H90 effect references"));
        }
        if self.edit_marker.is_some() {
            blockers.insert(format!("{key}: H90 has a pending edit"));
        }
        let entry = self.entries.get(&slot).context("missing H90 destination")?;
        let aliases = self.aliases(slot);
        if entry.blank {
            if self.working.is_some_and(|active| aliases.contains(&active)) {
                return Ok(Finding::Protected);
            }
            if self.require_known_start().is_err() {
                blockers.insert(format!(
                    "{key}: H90 working selection has not been verified"
                ));
            }
            return Ok(Finding::Vacant);
        }
        if aliases.len() != 1 {
            return Ok(Finding::Ambiguous);
        }
        match goal.matches(self, entry) {
            Ok(true) => return Ok(Finding::Matching),
            Err(_) => return Ok(Finding::Unreadable),
            Ok(false) => {}
        }
        // Classify drift only if this exact identity was uniquely bound
        // to the full requested content at this position in the prior archive.
        if let Some(old) = baseline {
            let before = &old.entries[&slot];
            if old.aliases(slot).len() == 1
                && before.ids.program == entry.ids.program
                && before.ids.scope == entry.ids.scope
                && matches!(goal.matches(old, before), Ok(true))
            {
                return Ok(Finding::ModifiedManaged);
            }
        }
        Ok(Finding::Unrelated)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::digest;
    use crate::h90::{builder::NativeProgram, install::device::tests::guarded_program};

    #[test]
    fn deployment_compares_saved_settings_and_binds_drift_to_the_prior_identity() -> Result<()> {
        let fixture =
            crate::source::Source::parse(crate::h90::tone::EXAMPLE.as_bytes())?.build()?;
        let old = guarded_program(&Definition::read(&fixture.files["h90-offline.pgm90"])?)?;
        let before = &old.entries[&99];
        let source = Definition::read(&before.raw)?;
        let program = PortableProgram::from_source(&source)?;
        let classify = |p: &Playlist, goal: ProgramGoal<'_>, prior: Option<&Playlist>| {
            p.deployment_slot(99, goal, prior, "room", &mut BTreeSet::new())
        };
        assert_eq!(
            classify(&old, ProgramGoal::Source(&source), None)?,
            Finding::Matching
        );
        assert_eq!(
            classify(&old, ProgramGoal::Portable(&program), None)?,
            Finding::Matching
        );
        let mut current = old.clone();
        let mut different = NativeProgram::decode(&before.raw)?;
        different.routing = if different.routing == "series" {
            "parallel"
        } else {
            "series"
        }
        .into();
        let bytes = different.build_with(&before.ids)?;
        current.entries.insert(99, Entry::decode(bytes.into())?);
        current.manifest = Some(digest(b"changed"));
        assert_eq!(
            classify(&current, ProgramGoal::Portable(&program), None)?,
            Finding::Unrelated
        );
        assert_eq!(
            classify(&current, ProgramGoal::Portable(&program), Some(&old))?,
            Finding::ModifiedManaged
        );
        current.entries.insert(98, current.entries[&99].clone());
        assert_eq!(
            classify(&current, ProgramGoal::Portable(&program), Some(&old))?,
            Finding::Ambiguous
        );
        current.list.push('x');
        assert!(current.deployment_binding(Some(&old)).is_err());
        Ok(())
    }
}
