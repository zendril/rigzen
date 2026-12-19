//! Check installed H90 dependencies without staging, rebinding IDs or
//! importing anything. A separate working archive is needed for each role.
//! Every comparison uses the same final saved playlist, including unrelated
//! slots that changed legitimately between sequential creations.
use super::*;

pub(crate) struct Installed {
    pub report: Value,
    pub programs: BTreeMap<u8, Vec<u8>>,
}

impl Playlist {
    pub(crate) fn reference_observation(&self, observed: &Playlist) -> Result<u8> {
        self.check_selection(&self.fingerprint()?, observed, None)?;
        observed.working.context("missing H90 observation slot")
    }

    pub(crate) fn require_known_start(&self) -> Result<()> {
        self.check_selection(&self.fingerprint()?, self, None)?;
        Ok(())
    }

    /// Known prerequisites for verifying the detour after a QC save.
    /// Validate the actual saved entry even when it is not active yet.
    pub(crate) fn require_alternate(&self, slot: u8) -> Result<()> {
        let entry = self
            .entries
            .get(&slot)
            .context("missing detour H90 program")?;
        ensure!(
            self.manifest.is_some()
                && self.profile.is_some()
                && !entry.blank
                && !entry.catalog_only
                && self.aliases(slot) == [slot],
            "detour requires a unique non-INIT H90 program on the reviewed target"
        );
        let saved = crate::h90::parse_native(&entry.raw)?;
        ensure!(
            crate::h90::comparison::recall_fields(&saved).is_some(),
            "unsupported detour H90 recall layout"
        );
        Definition::read(&entry.raw).context("unresolved detour H90 program settings")?;
        Ok(())
    }

    pub(crate) fn check_selection(
        &self,
        expected: &str,
        observed: &Playlist,
        slot: Option<u8>,
    ) -> Result<Value> {
        self.check_selection_for(expected, observed, slot, None)
    }

    pub(super) fn check_selection_for(
        &self,
        expected: &str,
        observed: &Playlist,
        slot: Option<u8>,
        trial_slot: Option<u8>,
    ) -> Result<Value> {
        ensure!(
            self.manifest.is_some()
                && self.profile.is_some()
                && observed.manifest.is_some()
                && self.fingerprint()? == expected,
            "H90 reference differs from the reviewed target"
        );
        let active = observed.working.context("missing H90 active position")?;
        let mut result = self.recalled_for(observed, slot.unwrap_or(active), trial_slot)?;
        ensure!(
            self.aliases(active) == [active],
            "ambiguous H90 working program identity"
        );
        result["observation_sha256"] = observed.fingerprint()?.into();
        result["saved_positions_compared"] = self.entries.len().into();
        if observed.trial_rounded_mix {
            result["working_controls_exact"] = 9.into();
            result["trial_readback_rounding"] = json!({"side":"A","control":"mmis","saved":20.0,"working":f64::from(20.0f32.next_up()),"unit":"%"});
        }
        Ok(result)
    }

    pub(super) fn recalled(&self, observed: &Playlist, slot: u8) -> Result<Value> {
        self.recalled_for(observed, slot, None)
    }

    fn recalled_for(&self, observed: &Playlist, slot: u8, trial_slot: Option<u8>) -> Result<Value> {
        ensure!(
            self.profile == observed.profile
                && self.list == observed.list
                && self.name == observed.name
                && self.entries == observed.entries,
            "H90 saved playlist changed during recall"
        );
        ensure!(
            observed.working == Some(slot),
            "unexpected H90 working position for this role"
        );
        ensure!(
            observed.edit_marker.is_none(),
            "possible working edits after recall"
        );
        ensure!(
            observed.active_trial() == trial_slot,
            "active H90 trial requires its separately verified recall and return"
        );
        let count=observed.checked_working_for(trial_slot).context("working controls, routing, assignments, properties or identities disagree with saved H90 program")?;
        Ok(
            json!({"slot":slot,"saved_playlist_unchanged":true,"working_controls_matched":count,
            "working_performance":observed.working_performance,
            "working_identity_and_labels_match":true,"complete_working_state_verified":false,
            "freshness_proven":false,"recall_cause_verified":false,"hardware_ready":false}),
        )
    }
}

impl Plan {
    pub(crate) fn installed(&self, roles: &[(u8, &Playlist)]) -> Result<Installed> {
        self.bind_saved(roles, false)
    }

    /// A separately requested, already existing program can be a QC
    /// dependency. Never use this mode as evidence of a Rigzen import.
    pub(crate) fn references(&self, roles: &[(u8, &Playlist)]) -> Result<Installed> {
        self.bind_saved(roles, true)
    }
    fn bind_saved(&self, roles: &[(u8, &Playlist)], reference_only: bool) -> Result<Installed> {
        let saved = &self.before;
        ensure!(
            saved.profile.is_some() && saved.manifest.is_some(),
            "installed H90 dependencies need a complete target archive"
        );
        ensure!(
            self.create.is_empty()
                && self.review["already_satisfied"] == true
                && self.review["can_stage"] == false
                && self.review["actions"]
                    .as_object()
                    .is_some_and(|entries| entries.len() == roles.len())
                && !roles.is_empty(),
            "all H90 roles must already be independently present"
        );
        let mut programs = BTreeMap::new();
        let mut observations = BTreeMap::new();
        for &(slot, working) in roles {
            let action = &self.review["actions"][slot.to_string()];
            let encoding = &action["native_encoding"];
            let status = &encoding["status"];
            ensure!(
                action["action"] == "already_present"
                    && (status == "exact"
                        || (reference_only && status == "algorithm_json_spelling_only")),
                "H90 slot {slot} does not exactly match the rebuilt native layout"
            );
            ensure!(
                working.manifest.is_some(),
                "working evidence needs an H90 target archive"
            );
            let mut result = saved.recalled(working, slot)?;
            let entry = saved
                .entries
                .get(&slot)
                .context("missing installed H90 dependency")?;
            ensure!(
                saved.aliases(slot) == [slot]
                    && programs.insert(slot, entry.raw.to_vec()).is_none(),
                "duplicate or shared H90 dependency"
            );
            result["saved_sha256"] = digest(&entry.raw).into();
            result["observation_sha256"] = working.fingerprint()?.into();
            result["native_encoding"] = status.clone();
            if reference_only {
                // Recovering the saved text layout must explain *every* byte.
                // Require the same source, identity and inventory as the review.
                let observed = Definition::read(&entry.raw)?;
                ensure!(
                    action["previous_sha256"] == digest(&entry.raw)
                        && action["source_sha256"] == digest(&serde_json::to_vec(&observed)?)
                        && *encoding
                            == builder::encoding_evidence(&observed, &entry.ids, &entry.raw)?,
                    "saved H90 reference differs from reviewed source"
                );
                result["layout_evidence"] = encoding.clone();
                result["fresh_import_verified"] = false.into();
            }
            observations.insert(slot, result);
        }
        let report = json!({"mode":if reference_only{"existing_references"}else{"installed_programs"},"source_plan_id":self.review["plan_id"],
            "final_target_sha256":saved.fingerprint()?,"programs":observations,
            "saved_positions_compared_per_observation":saved.entries.len(),
            "imports_required":0,"write_allowed":false,"physical_pairings_verified":false});
        Ok(Installed { report, programs })
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::programs;
    use super::*;

    #[test]
    fn detour_must_have_one_resolvable_saved_program_before_a_create() -> Result<()> {
        let mut playlist = super::super::guarded_target()?;
        playlist.require_alternate(99)?;
        for slot in [0, 1, 100] {
            assert!(playlist.require_alternate(slot).is_err());
        }
        let alias = playlist.entries[&99].clone();
        let previous = playlist.entries.insert(2, alias).unwrap();
        assert!(playlist.require_alternate(99).is_err());
        playlist.entries.insert(2, previous);
        playlist.entries.get_mut(&99).unwrap().raw = std::sync::Arc::from(&b"broken"[..]);
        assert!(playlist.require_alternate(99).is_err());
        Ok(())
    }

    #[test]
    fn require_the_final_playlist_for_both_installed_roles_and_strict_working_evidence()
    -> Result<()> {
        let start = super::super::guarded_target()?;
        let mut saved = start.clone();
        saved.manifest = None;
        let defs = programs()
            .into_values()
            .enumerate()
            .map(|(i, p)| ((i + 1) as u8, p))
            .collect::<BTreeMap<_, _>>();
        let mut early = None;
        for (&slot, d) in &defs {
            let c = saved.bind(slot, d, true, &mut saved.reserved())?;
            let old = saved.entries[&slot].clone();
            receive(&mut saved, slot, &c.frame, &old)?;
            if slot == 1 {
                early = Some(saved.clone());
            }
        }
        saved.manifest = Some(digest(b"new archive"));
        let observe = |base: &Playlist, slot: u8| -> Result<Playlist> {
            let mut p = base.clone();
            p.working = Some(slot);
            p.working_sha256 = digest(&[slot]);
            p.manifest = Some(digest(&[slot, 5]));
            p.working_performance =
                Some(builder::performance_example(&p.entries[&slot].raw, slot)?);
            Ok(p)
        };
        let a = observe(&saved, 1)?;
        let b = observe(&saved, 2)?;
        let intermediate = observe(&early.unwrap(), 1)?;
        let plan = saved.plan("test", &defs, &Policy::default())?;
        let report = plan.installed(&[(1, &a), (2, &b)])?.report;
        assert_eq!(report["imports_required"], 0);
        assert_eq!(report["saved_positions_compared_per_observation"], 99);
        assert!(plan.installed(&[(1, &a)]).is_err());
        assert!(plan.installed(&[(1, &a), (1, &a)]).is_err());
        assert!(plan.installed(&[(1, &b), (2, &a)]).is_err());
        assert!(plan.installed(&[(1, &intermediate), (2, &b)]).is_err());
        for case in [
            "different_device",
            "unrelated",
            "marked",
            "unmatched",
            "no_manifest",
            "performance",
        ] {
            let mut changed = b.clone();
            match case {
                "different_device" => changed.profile = None,
                "unrelated" => {
                    changed.entries.insert(3, b.entries[&1].clone());
                }
                "marked" => changed.edit_marker = Some(0),
                "unmatched" => changed.working_controls = None,
                "no_manifest" => changed.manifest = None,
                _ => {
                    changed
                        .working_performance
                        .as_mut()
                        .unwrap()
                        .supported_fields_match = false
                }
            }
            assert!(plan.installed(&[(1, &a), (2, &changed)]).is_err(), "{case}");
        }
        let mut existing = saved.clone();
        let ids = &saved.entries[&1].ids;
        let mut bytes = builder::with_lf(&defs[&1], ids)?;
        existing
            .entries
            .insert(1, Entry::decode(bytes.clone().into())?);
        let first = observe(&existing, 1)?;
        let second = observe(&existing, 2)?;
        let roles = [(1, &first), (2, &second)];
        let plan = existing.plan("test", &defs, &Policy::default())?;
        assert!(plan.installed(&roles).is_err());
        let bound = plan.references(&roles)?;
        assert_eq!(bound.report["mode"], "existing_references");
        assert_eq!(
            bound.report["programs"]["1"]["native_encoding"],
            "algorithm_json_spelling_only"
        );
        assert_eq!(
            bound.report["programs"]["1"]["fresh_import_verified"],
            false
        );
        assert!(plan.references(&[(1, &first), (2, &b)]).is_err());
        bytes.extend([0; 4]);
        existing.entries.insert(1, Entry::decode(bytes.into())?);
        let unexpected = existing.plan("test", &defs, &Policy::default())?;
        assert!(
            unexpected
                .references(&[(1, &observe(&existing, 1)?), (2, &observe(&existing, 2)?)])
                .is_err()
        );

        let missing = start.plan("test", &defs, &Policy::default())?;
        assert!(missing.installed(&[(1, &a), (2, &b)]).is_err());
        Ok(())
    }
}
