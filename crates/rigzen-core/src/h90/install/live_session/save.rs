//! Preserve the exact accepted working sound as a separately reviewed new
//! library program. The marked original is never overwritten or reloaded.
use super::*;
use crate::h90::{
    builder::Effect,
    edit::number_token,
    factory::Library,
    install::{LibraryCreation, Selection},
    source::PropertyValue,
};

#[path = "coverage.rs"]
mod coverage;
#[path = "recall_checks.rs"]
mod recall_checks;
#[path = "recall_comparison.rs"]
mod recall_comparison;

enum Check {
    Proposed,
    Observed,
}

impl LiveSession {
    /// The live definition has to explain the entire net change. Compile
    /// through the normal library writer, which may support fewer controls
    /// than the live editor. Never infer an encoding from a display label.
    pub fn prepare_save(
        &self,
        tone: &LiveTone,
        library: &Library,
        name: &str,
        slot: u8,
        staged: Option<Vec<u8>>,
    ) -> Result<LibraryCreation<'_>> {
        ensure!(
            self.manual.is_empty(),
            "restore protected H90 controls by hand and refresh before saving"
        );
        ensure!(
            !self.restore_only
                && self.chain != self.selection
                && self.current.working.edit_marker == Some(1)
                && self.current.inventory.edit_marker == Some(1),
            "saving requires a completed H90 revision with a verified working edit"
        );
        let changes = self.changed_settings()?;
        ensure!(
            !changes.is_empty()
                && changes.len() == tone.settings().len()
                && self.plan(&self.tone_request(tone)?)?.is_empty(),
            "the accepted H90 definition must match all net working changes with zero edits"
        );
        for &(target, value) in &changes {
            ensure!(
                !target.micropitch_shape(),
                "restore MicroPitch Shape to LFO before saving the working program"
            );
            ensure!(
                tone.settings().iter().any(|c| c.side == target.side
                    && c.control == target.control
                    && c.value as f32 == value),
                "missing accepted H90 setting"
            );
        }
        let mut source = self.draft_source(&changes)?;
        source["name"] = name.into();
        LibraryCreation::prepare_bound(
            &self.current.inventory,
            library,
            &serde_json::to_vec(&source)?,
            slot,
            staged,
            Some(self),
        )
    }

    fn draft_source(&self, changes: &[(&Target, f32)]) -> Result<Value> {
        let mut source = self.source.clone();
        for &(target, value) in changes {
            let bank = if target.side == 'A' { "a" } else { "b" };
            let (section, label) = if target.address[1] == 4 {
                ("settings", target.control.as_str())
            } else {
                (
                    "controls",
                    target.draft_control.with_context(|| {
                        format!(
                            "H90 {}.{} is working-only on this reference",
                            target.side, target.control
                        )
                    })?,
                )
            };
            source[bank][section][label] = if target.mode == "bypass" {
                json!(value == 1.)
            } else {
                json!(definition::observed(target, value)?.value)
            };
        }
        Ok(source)
    }

    /// Check the requested scalar at the actual saved address and undo
    /// just that scalar in a private copy. Rebuilding the original slot
    /// must then reproduce every byte, including unrelated assignments.
    pub(in crate::h90::install) fn save_evidence(
        &self,
        target: &Playlist,
        draft: &NativeDraft,
    ) -> Result<Value> {
        let current = &self.current;
        ensure!(
            std::ptr::eq(target, &current.inventory)
                && target.manifest.is_some()
                && target.entries.len() == 99
                && target.working == Some(current.slot)
                && target.aliases(current.slot) == [current.slot]
                && target.edit_marker == Some(1)
                && current.working.edit_marker == Some(1)
                && current.working_body == digest(&current.working_data),
            "invalid marked H90 source observation"
        );
        target.require_alternate(self.home)?;
        let entry = &target.entries[&current.slot];
        let edits = wire_live::manual_changes(&self.baseline, &current.working_data)?;
        let settings = self.changed_settings()?;
        ensure!(
            edits.len() == settings.len(),
            "unexplained working H90 controls"
        );
        for &(t, value) in &settings {
            let (_, observed) = edits
                .iter()
                .find(|(_, new)| new.row.address == t.address)
                .context("missing H90 net change")?;
            let control = current
                .working
                .controls
                .iter()
                .find(|c| c.address == t.address)
                .context("missing current H90 control")?;
            t.validate_observation(&observed.row, control)?;
            ensure!(
                observed.row.value.to_bits() == value.to_bits(),
                "H90 net edit differs from working value"
            );
        }
        let summary = self.check_draft(draft, &settings, Check::Observed)?;
        Ok(json!({
            "selection_id":self.selection,"revision_id":self.chain,"home_slot":self.home,
            "working_sha256":current.working_body,"working_slot":current.slot,"edit_marker":1,
            "original_saved_sha256":digest(&entry.raw),
            "accepted_definition_sha256":digest(&serde_json::to_vec(&self.tone()?["definition"])?),
            "changes":summary,"matching_revision_writes":0,"unrelated_fields_preserved":true
        }))
    }

    /// Both paths check the exact encoded fields and the complete restored
    /// program. Only a new observation can tie a proposal to the working sound.
    fn check_draft(
        &self,
        draft: &NativeDraft,
        settings: &[(&Target, f32)],
        check: Check,
    ) -> Result<Vec<Value>> {
        let current = &self.current;
        let entry = &current.inventory.entries[&current.slot];
        let original = parse_native(&entry.raw)?;
        let names = draft.names.each_ref().map(String::as_str);
        let controls = comparison::native_controls(&original, &current.working, names)?;
        let mut masked = draft.program.clone();
        masked.name.clone_from(&entry.name);
        let mut summary = Vec::new();
        for &(t, value) in settings {
            let [bank, group, index] = t.address;
            let effect = &mut masked.effects[bank as usize];
            let field = match (group, index) {
                (4, 0..=2) => {
                    let scalar = &mut effect
                        .properties
                        .get_mut(&index)
                        .context("missing proposed H90 property")?
                        .scalar;
                    let property = |n: f32| {
                        if index == 2 {
                            PropertyValue::Integer(n as u32)
                        } else {
                            PropertyValue::Float(n)
                        }
                    };
                    ensure!(
                        *scalar == property(value),
                        "H90 saved property differs from working value"
                    );
                    *scalar = property(t.current);
                    t.control.clone()
                }
                (6, _) => {
                    let before = Effect::read(&original, bank as usize)?;
                    let variant = comparison::live_variant(
                        &before,
                        original.algorithm_data.get(&t.side),
                        &t.algorithm,
                        bank,
                        &current.working.controls,
                    )?;
                    let rows = variant
                        .as_ref()
                        .or_else(|| controls["sides"][t.side.to_string()]["controls"].as_array())
                        .context("missing H90 saved knob comparison")?;
                    let row = rows
                        .iter()
                        .find(|r| r["address"] == json!(t.address))
                        .context("missing H90 saved knob")?;
                    ensure!(
                        row["saved"].as_f64().is_some_and(|n| n as f32 == t.current)
                            && (matches!(check, Check::Proposed)
                                || row["working"].as_f64() == Some(f64::from(value))),
                        "unverified saved H90 knob address or value"
                    );
                    let key = row["key"].as_str().context("unmapped H90 saved knob")?;
                    mask_knob(effect, &before, key, value, t.current, t.mode == "choice")?;
                    key.to_owned()
                }
                _ => anyhow::bail!("unsupported H90 save address"),
            };
            summary.push(
                json!({"side":t.side,"algorithm":t.algorithm,"control":t.control,
               "from":t.current,"to":value,"unit":t.unit,"saved_field":field}),
            );
        }
        masked
            .verify_readback(&entry.raw, &entry.ids)
            .context("the H90 save proposal changes unrelated settings")?;
        Ok(summary)
    }
}

fn mask_knob(
    effect: &mut Effect,
    before: &Effect,
    key: &str,
    value: f32,
    original: f32,
    choice: bool,
) -> Result<()> {
    if let Some(raw) = &mut effect.payload {
        let old = before
            .payload
            .as_deref()
            .context("H90 saved payload changed type")?;
        let a = number_token(std::str::from_utf8(old)?, key)?;
        let b = number_token(std::str::from_utf8(raw)?, key)?;
        ensure!(
            serde_json::from_slice::<f64>(&raw[b.clone()])? as f32 == value,
            "H90 saved knob differs from the accepted value"
        );
        raw.splice(b, old[a].iter().copied());
    } else {
        let row = effect
            .objects
            .iter_mut()
            .find(|r| r.name == key)
            .context("missing H90 saved object")?;
        mask_object(&mut row.properties, value, original, choice)?;
    }
    Ok(())
}

fn mask_object(
    properties: &mut [(u32, u8, u32)],
    value: f32,
    original: f32,
    choice: bool,
) -> Result<()> {
    let encode = |n: f32| -> Result<u32> {
        if choice {
            ensure!(
                f64::from(n as i32) == f64::from(n),
                "expected an exact H90 choice index"
            );
            Ok(n as i32 as u32)
        } else {
            Ok(n.to_bits())
        }
    };
    let kind = if choice { 3 } else { 1 };
    let scalar = properties
        .iter_mut()
        .find(|p| (p.0, p.1) == (0, kind))
        .context("missing or mistyped H90 saved value")?;
    ensure!(
        scalar.2 == encode(value)?,
        "H90 saved object differs from the accepted value"
    );
    scalar.2 = encode(original)?;
    Ok(())
}

#[test]
fn mask_only_a_matching_typed_scalar_and_keep_every_linked_property() -> Result<()> {
    let mut choice = [(0, 3, 2), (2, 3, 0)];
    for (n, discrete) in [(1., true), (2., false), (2.25, true)] {
        assert!(mask_object(&mut choice, n, 0., discrete).is_err());
    }
    mask_object(&mut choice, 2., 1., true)?;
    assert_eq!(choice, [(0, 3, 1), (2, 3, 0)]);
    let mut knob = [(2, 3, 0), (0, 1, 0.25f32.to_bits())];
    assert!(mask_object(&mut knob, 0.25f32.next_up(), 0., false).is_err());
    mask_object(&mut knob, 0.25, -1.5, false)?;
    assert_eq!(knob, [(2, 3, 0), (0, 1, (-1.5f32).to_bits())]);
    Ok(())
}

/// A checked transition, separate from any staged file or working snapshot.
pub struct LiveSaved<'a> {
    session: &'a LiveSession,
    after: Playlist,
    slot: u8,
    proof: Value,
    receipt: Value,
    names: [String; 2],
}

impl<'a> LiveSaved<'a> {
    pub(in crate::h90::install) fn verified(
        session: &'a LiveSession,
        after: Playlist,
        draft: &NativeDraft,
        slot: u8,
        receipt: Value,
    ) -> Result<Self> {
        let mut proof = draft.verify_saved_for(&after, slot)?;
        proof["live_save"] = json!({
            "save_id":receipt["save_id"],"post_save_sha256":after.fingerprint()?,
            "working_slot":session.current.slot,"home_slot":session.home,
            "name":draft.program.name,"changes":receipt["live"]["changes"]
        });
        Ok(Self {
            session,
            after,
            slot,
            proof,
            receipt,
            names: draft.names.clone(),
        })
    }

    pub fn receipt(&self) -> &Value {
        &self.receipt
    }

    /// Leaving the marked original requires a separate, exact recall review.
    pub fn recall(&self) -> Result<Selection<'_>> {
        Selection::library(&self.after, self.slot, &self.proof, None)
    }

    /// Check a clean selection without treating it as a match to the audition.
    /// Both return paths require the same device, notifications and complete
    /// playlist. Only the strict path can establish recall of the edited tone.
    fn checked_selection(
        &self,
        plan: &Selection<'_>,
        log: &RecallObservation,
        read: &WorkingObservation,
        snapshot: &[u8],
        events: &[u8],
    ) -> Result<Value> {
        let mut report = plan.verify(log)?;
        let feedback = log
            .after
            .check_library_events(self.slot, snapshot, events)?;
        ensure!(
            feedback["working_body_match"] == true
                && feedback["property_value_match"] == true
                && read.inventory.fingerprint()? == log.after.fingerprint()?
                && read.slot == self.slot
                && read.working.edit_marker.is_none()
                && read.inventory.edit_marker.is_none(),
            "missing independent clean H90 recall or matching notifications"
        );
        report["feedback"] = feedback;
        report["save_id"] = self.receipt["save_id"].clone();
        Ok(report)
    }

    pub(crate) fn inventory_id(&self, library: &Library) -> Result<String> {
        self.session.inventory_id(library)
    }

    fn edited_targets_match(
        &self,
        read: &WorkingObservation,
        differences: &[Value],
    ) -> Result<bool> {
        Ok(self
            .matches_by_change(read, differences)?
            .into_iter()
            .all(|same| same))
    }

    // Keep per-change detail out of the existing signed-off recall and return
    // records. Their hashes remain pinned to the complete original observation.
    pub(crate) fn matches_by_change(
        &self,
        read: &WorkingObservation,
        differences: &[Value],
    ) -> Result<Vec<bool>> {
        let targets = discover(read, self.names.each_ref().map(String::as_str))?;
        let changes = self.receipt["live"]["changes"]
            .as_array()
            .context("missing H90 edits")?;
        let settings = self.session.changed_settings()?;
        ensure!(settings.len() == changes.len(), "H90 change count differs");
        settings
            .iter()
            .zip(changes)
            .map(|((t, value), entry)| {
                ensure!(
                    entry["side"] == json!(t.side)
                        && entry["algorithm"] == t.algorithm
                        && entry["control"] == t.control,
                    "H90 edited target differs"
                );
                Ok(
                    !differences.iter().any(|d| d["address"] == json!(t.address))
                        && targets.iter().any(|now| {
                            now.address == t.address
                                && now.side == t.side
                                && now.algorithm == t.algorithm
                                && now.control == t.control
                                && now.current.to_bits() == value.to_bits()
                        }),
                )
            })
            .collect()
    }

    /// Diagnose an actual property mismatch and offer a separately bound
    /// return to the original program. Never produces a verified tone.
    pub fn inspect_recall<'s>(
        &self,
        log: &'s RecallObservation,
        read: &WorkingObservation,
        snapshot: &[u8],
        events: &[u8],
    ) -> Result<(Value, Selection<'s>)> {
        let mut report = self.checked_selection(&self.recall()?, log, read, snapshot, events)?;
        log.after.require_alternate(self.session.home)?;
        let differences =
            wire_live::recall_differences(&self.session.current.working_data, &read.working_data)?;
        ensure!(
            !differences.is_empty(),
            "no H90 working differences to inspect"
        );
        let matched = self.edited_targets_match(read, &differences)?;
        let mut proof = self.proof.clone();
        for item in [&mut report, &mut proof] {
            item["recall_verified"] = false.into();
            item["auditioned_controls_match"] = false.into();
            item["edited_targets_match"] = matched.into();
            item["recall_differences"] = json!(differences);
        }
        proof["recall_observation_sha256"] = crate::digest(&serde_json::to_vec(&report)?).into();
        let home = Selection::library(
            &log.after,
            self.session.home,
            &proof,
            Some(&report["selection_id"]),
        )?;
        Ok((report, home))
    }

    /// Require both selection notifications, a separately read saved playlist
    /// and the exact auditioned controls, including positions and assignments.
    /// Only then offer the original, pre-session working position as a return.
    pub fn recalled<'s>(
        &self,
        log: &'s RecallObservation,
        read: &WorkingObservation,
        snapshot: &[u8],
        events: &[u8],
    ) -> Result<(Value, Selection<'s>)> {
        let mut report = self.checked_selection(&self.recall()?, log, read, snapshot, events)?;
        log.after.require_alternate(self.session.home)?;
        wire_live::same_controls(&self.session.current.working_data, &read.working_data)?;
        let targets = discover(read, self.names.each_ref().map(String::as_str))?;
        for (t, value) in self.session.changed_settings()? {
            ensure!(
                targets.iter().any(|now| now.address == t.address
                    && now.side == t.side
                    && now.algorithm == t.algorithm
                    && now.control == t.control
                    && now.current.to_bits() == value.to_bits()),
                "H90 recall did not verify {}.{}",
                t.side,
                t.control
            );
        }
        let home = Selection::library(
            &log.after,
            self.session.home,
            &self.proof,
            Some(&report["selection_id"]),
        )?;
        report["verified_changes"] = self.receipt["live"]["changes"].clone();
        report["auditioned_controls_match"] = true.into();
        report["recall_verified"] = true.into();
        Ok((report, home))
    }
}
