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
#[path = "independent.rs"]
mod independent;
#[path = "save_position.rs"]
mod measured;
#[path = "recall_checks.rs"]
mod recall_checks;
#[path = "recall_comparison.rs"]
mod recall_comparison;
#[path = "taper.rs"]
mod taper;
#[path = "save_time.rs"]
mod timing;

enum Check {
    Proposed,
    Observed,
}

impl LiveSession {
    pub(in crate::h90::install) fn check_new_save(&self) -> Result<()> {
        let changes = self.changed_settings()?;
        self.require_savable_points(&changes)?;
        for (t, v) in changes {
            recall_checks::check_new_save(t, v)?;
        }
        Ok(())
    }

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
        let mut source = self.accepted_source(tone, staged.is_none())?;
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

    fn accepted_source(&self, tone: &LiveTone, new_save: bool) -> Result<Value> {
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
        if new_save {
            self.check_new_save()?;
        }
        self.draft_source(&changes)
    }

    fn reviewed_draft(&self, library: &Library, tone: &LiveTone) -> Result<(NativeDraft, Value)> {
        let writer = self.writer(library)?;
        let changes = self.changed_settings()?;
        let (draft, summary) = if changes.is_empty() {
            ensure!(
                !self.restore_only
                    && tone.settings().is_empty()
                    && tone.program_bytes()? == serde_json::to_vec(&self.source)?,
                "the H90 live tone does not match this clean selection"
            );
            wire_live::same(&self.baseline, &self.current.working_data)?;
            (writer.compile(&tone.program_bytes()?, None)?, json!([]))
        } else {
            let source = self.accepted_source(tone, true)?;
            let draft = writer.compile(&serde_json::to_vec(&source)?, None)?;
            let evidence = self.save_evidence(&self.current.inventory, &draft)?;
            (draft, evidence["changes"].clone())
        };
        Ok((draft, summary))
    }

    /// Translate display controls using only the checked, unique native
    /// binding for this side and this freshly observed program. A protected
    /// manual value may match the request, or be left in place, never sent.
    pub(crate) fn sound_request(
        &self,
        library: &Library,
        desired: &crate::h90::tone::PortableProgram,
    ) -> Result<(LiveRequest, Value)> {
        let live = LiveTone::parse(&serde_json::to_vec(&self.tone()?["definition"])?)?;
        let (draft, _) = self.reviewed_draft(library, &live)?;
        self.program_request(&live, &draft.portable()?, desired)
    }

    fn program_request(
        &self,
        live: &LiveTone,
        original: &crate::h90::tone::PortableProgram,
        desired: &crate::h90::tone::PortableProgram,
    ) -> Result<(LiveRequest, Value)> {
        let mut changes = Vec::new();
        let mut pending = Vec::new();
        for edit in original.working_changes(desired)? {
            let side: char = edit.at.parse()?;
            let mut hits = self
                .targets
                .iter()
                .filter(|t| t.side == side && t.draft_control == Some(edit.control.as_str()));
            let target = hits
                .next()
                .with_context(|| format!("no live H90 control {side}.{}", edit.control))?;
            ensure!(hits.next().is_none(), "ambiguous H90 working control");
            let next = edit
                .value
                .as_f64()
                .context("expected a numeric H90 control")? as f32;
            if let Some((approved, current)) = self.manual.approved(target) {
                ensure!(
                    approved == next,
                    "manual H90 conflict on {side}.{} with previous value {approved}, working {current}, requested {next}",
                    target.control
                );
                pending.push(json!({"side":side, "control":edit.control,
                    "previous":approved,"working":current,"requested":next}));
                continue;
            }
            changes.push(definition::observed(target, next)?);
        }
        let request = if changes.is_empty() {
            let repeat = self.tone_request(live)?;
            ensure!(
                self.plan(&repeat)?.is_empty(),
                "expected a matching H90 readback"
            );
            repeat
        } else {
            LiveRequest::Change { changes }
        };
        Ok((request, Value::Array(pending)))
    }

    /// Review the complete working sound, including protected hand edits.
    /// Acceptance needs an unchanged, independently journaled refresh after
    /// this review. It never releases protections or authorizes persistence.
    pub fn resolve_program(
        &self,
        library: &Library,
        tone: &LiveTone,
        accept: Option<&str>,
    ) -> Result<Value> {
        let (draft, summary) = self.reviewed_draft(library, tone)?;
        let mut resolved = draft.resolved_program()?;
        let revision = if accept.is_some() {
            self.rechecked_revision
                .as_ref()
                .context("obtain an unchanged H90 refresh after reviewing the program")?
        } else {
            &self.chain
        };
        let manual = self.manual.controls(&self.targets);
        let review_id = digest(&serde_json::to_vec(&(
            "h90-program-review-v1",
            &self.selection,
            revision,
            &self.current.working_body,
            self.current.inventory.fingerprint()?,
            &summary,
            &manual,
            &resolved["definition"],
        ))?);
        if let Some(id) = accept {
            ensure!(id == review_id, "stale H90 program review");
            resolved["review_id"] = json!(review_id);
            resolved["accepted_manual_controls"] = json!(manual);
            resolved["matching_revision_writes"] = json!(0);
            resolved["unchanged_refresh"] = json!(true);
            return Ok(resolved);
        }
        let mut proposed = resolved["definition"].take();
        proposed
            .as_object_mut()
            .context("missing H90 program")?
            .remove("settings_sha256");
        Ok(
            json!({"format":"rigzen.h90.program-review","version":1,"review_id":review_id,
            "proposed":proposed,"manual_controls":manual,"changes":summary,
            "requires_unchanged_refresh":true,"matching_revision_writes":0,"device_writes":0,
            "device_access":false,"device_write_allowed":false,"saved":false,"hardware_verified":false}),
        )
    }

    fn require_savable_points(&self, changes: &[(&Target, f32)]) -> Result<()> {
        ensure!(
            changes
                .iter()
                .all(|(t, v)| self.additional_target(t, f64::from(*v)).is_none()),
            "an additional H90 measurement is working-only"
        );
        Ok(())
    }

    fn draft_source(&self, changes: &[(&Target, f32)]) -> Result<Value> {
        self.require_savable_points(changes)?;
        measured::require_single(changes)?;
        let mut source = self.source.clone();
        for &(target, value) in changes {
            if target.standalone() && !target.stutter_trigger() {
                ensure!(
                    changes.len() == 1
                        && self.tested_standalone.contains(&target.address)
                        && target.probe() == Some(value),
                    "test this H90 control on this selection and save its change alone"
                );
            }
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
            source[bank][section][label] = if target.measured_key().is_some() {
                measured::definition(target)?
            } else if target.mode == "bypass" {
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
        let settings = self.changed_settings()?;
        self.require_savable_points(&settings)?;
        let depth = settings
            .iter()
            .find(|(t, _)| t.tremolo_depth())
            .and_then(|(t, _)| t.points.as_deref());
        let edits = if let Some(points) = measured::require_single(&settings)? {
            let pair = wire_live::position_change(
                &self.baseline,
                &current.working_data,
                points[0].row.address,
            )?;
            ensure!(
                points[0].matches(&pair.0) && points[1].matches(&pair.1),
                "H90 edit differs from the measured pair"
            );
            vec![pair]
        } else {
            wire_live::save_changes(&self.baseline, &current.working_data, depth)?
        };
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
            if t.measured_time() {
                ensure!(
                    live_targets::independent(&observed.row, control),
                    "unexpected or assigned H90 timing control"
                );
            } else {
                t.validate_observation(&observed.row, control)?;
            }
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
                    if t.standalone() && !t.stutter_trigger() {
                        let mode = current
                            .working
                            .controls
                            .iter()
                            .find(|row| row.address == [bank, 4, 4]);
                        let original_mode = before.properties.get(&4).map(|p| p.scalar);
                        ensure!(
                            settings.len() == 1
                                && self.tested_standalone.contains(&t.address)
                                && t.probe() == Some(value)
                                && live_targets::mode_agrees(original_mode, mode)
                                && effect.properties.get(&4).map(|p| p.scalar) == original_mode,
                            "H90 exercise or sync mode disagrees with its native reference"
                        );
                    }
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
                    if t.measured_time() {
                        ensure!(
                            timing::matches_link(t, row)
                                && timing::matches_object(t, &before, key, t.current)
                                && timing::matches_object(t, effect, key, value),
                            "unverified H90 timing scalar or subdivision"
                        );
                    }
                    if let Some(expected) = t.measured_key() {
                        let points = t.points.as_deref().context("missing H90 measured pair")?;
                        let profile = current.inventory.device_profile()?;
                        ensure!(
                            key == expected
                                && rows.iter().filter(|r| r["key"] == key).count() == 1
                                && measured::matches_field(t, &before, profile, &points[0])
                                && measured::matches_field(t, effect, profile, &points[1])
                                && measured::matches_link(t, row, Some(&check)),
                            "unverified measured H90 field or link"
                        );
                        if let Some([prior, next]) = measured::positions(t) {
                            let object = effect
                                .objects
                                .iter_mut()
                                .find(|o| o.name == key)
                                .context("missing measured H90 position")?;
                            mask_position(&mut object.properties, prior, next)?;
                        }
                    } else if let Some(points) = Effect::save_points(&t.algorithm, key) {
                        let original = &row["linked"]["position"];
                        let paired = |v: f32| points.iter().find(|p| p.0 == v).map(|p| p.1);
                        let prior =
                            paired(t.current).context("unverified original H90 position")?;
                        let next = paired(value).context("unverified H90 position pair")?;
                        ensure!(
                            t.position.map(f32::to_bits) == Some(prior.to_bits())
                                && original["saved"].as_f64().map(f64::to_bits)
                                    == Some(f64::from(prior).to_bits())
                                && (matches!(check, Check::Proposed)
                                    || original["working"].as_f64().map(f64::to_bits)
                                        == Some(f64::from(next).to_bits())),
                            "H90 saved, working or original position disagrees"
                        );
                        let object = effect
                            .objects
                            .iter_mut()
                            .find(|o| o.name == key)
                            .context("missing saved H90 position")?;
                        mask_position(&mut object.properties, prior, next)?;
                    }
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

fn mask_position(properties: &mut [(u32, u8, u32)], prior: f32, next: f32) -> Result<()> {
    let [(0, 1, _), (1, 1, position)] = properties else {
        anyhow::bail!("unexpected H90 position layout")
    };
    ensure!(
        *position == next.to_bits(),
        "H90 saved position differs from the accepted point"
    );
    *position = prior.to_bits();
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
fn guarded_selector_projection_requires_this_sessions_exact_standalone_pair() -> Result<()> {
    let rig = super::tests::Rig::new()?;
    let mut session = rig.session()?;
    let ordinary = session.targets[0].clone();
    let mut selector = ordinary.clone();
    selector.algorithm = "Aggravate".into();
    selector.address = [0, 6, 11];
    selector.control = "Pump Control".into();
    selector.draft_control = Some("Pump Control");
    selector.mode = "choice".into();
    selector.current = 0.;
    selector.min = 0.;
    selector.max = 1.;
    selector.step = Some(1.);
    assert!(selector.guarded_choice());
    let change = [(&selector, 1.)];
    assert!(session.draft_source(&change).is_err());
    session.tested_standalone.insert([1, 6, 11]);
    assert!(session.draft_source(&change).is_err());
    session.tested_standalone.insert(selector.address);
    assert_eq!(
        session.draft_source(&change)?["a"]["controls"]["Pump Control"],
        1.
    );
    for invalid in [0., 0.5, 2.] {
        assert!(session.draft_source(&[(&selector, invalid)]).is_err());
    }
    assert!(session.draft_source(&[change[0], (&ordinary, 1.)]).is_err());
    assert!(rig.session()?.draft_source(&change).is_err());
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

/// A selected program and matching notifications are prerequisites for
/// either a Rigzen save comparison or an independent reference audit.
fn checked_library_selection(
    slot: u8,
    plan: &Selection<'_>,
    log: &RecallObservation,
    read: &WorkingObservation,
    snapshot: &[u8],
    events: &[u8],
) -> Result<Value> {
    let mut report = plan.verify(log)?;
    let feedback = log.after.check_library_events(slot, snapshot, events)?;
    ensure!(
        feedback["working_body_match"] == true
            && feedback["property_value_match"] == true
            && read.matches_clean(&log.after, slot)?
            && read.inventory.edit_marker.is_none(),
        "missing independent clean H90 recall or matching notifications"
    );
    report["feedback"] = feedback;
    Ok(report)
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
        let mut report = checked_library_selection(self.slot, plan, log, read, snapshot, events)?;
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
                if differences.iter().any(|d| d["address"] == json!(t.address)) {
                    return Ok(false);
                }
                if t.mode == "measured_position" {
                    // A fresh selection must not inherit edit permission
                    // from an old exercise. Verify the exact measured
                    // sample and the new saved field independently.
                    let Some(points) = &t.points else {
                        return Ok(false);
                    };
                    let [bank, group, _] = t.address;
                    let program = parse_native(&read.inventory.entries[&read.slot].raw)?;
                    let comparison = comparison::native_controls(
                        &program,
                        &read.working,
                        self.names.each_ref().map(String::as_str),
                    )?;
                    if let Some(key) = t.measured_key() {
                        let effect = Effect::read(&program, bank as usize)?;
                        if entry["saved_field"] != key
                            || !measured::matches_field(
                                t,
                                &effect,
                                read.inventory.device_profile()?,
                                &points[1],
                            )
                            || !read
                                .working
                                .controls
                                .iter()
                                .any(|c| live_targets::independent(&points[1].row, c))
                        {
                            return Ok(false);
                        }
                    }
                    let layout = match points[1].row.widget {
                        31 => true,
                        42 => {
                            let effect = Effect::read(&program, bank as usize)?;
                            entry["saved_field"].as_str().is_some_and(|key| {
                                t.measured_time()
                                    && read
                                        .working
                                        .controls
                                        .iter()
                                        .any(|c| live_targets::independent(&points[1].row, c))
                                    && timing::matches_object(t, &effect, key, *value)
                            })
                        }
                        _ => false,
                    };
                    return Ok(group == 6
                        && layout
                        && points[1].row.address == t.address
                        && points[1].row.value.to_bits() == value.to_bits()
                        && points[1].matches_original(&read.working_data)?
                        && self.names[bank as usize] == t.algorithm
                        && comparison["sides"][t.side.to_string()]["controls"]
                            .as_array()
                            .is_some_and(|rows| {
                                rows.iter().any(|r| {
                                    r["address"] == json!(t.address)
                                        && r["status"] == "exact"
                                        && r["key"] == entry["saved_field"]
                                        && r["saved"].as_f64().map(f64::to_bits)
                                            == Some(f64::from(*value).to_bits())
                                        && if t.measured_key().is_some() {
                                            measured::matches_link(t, r, None)
                                        } else if t.measured_time() {
                                            timing::matches_link(t, r)
                                        } else {
                                            r["linked"].as_object().is_some_and(|m| m.is_empty())
                                        }
                                })
                            }));
                }
                Ok(targets.iter().any(|now| {
                    now.address == t.address
                        && now.side == t.side
                        && now.algorithm == t.algorithm
                        && now.control == t.control
                        && now.current.to_bits() == value.to_bits()
                }))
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
        for ((t, _), matched) in self
            .session
            .changed_settings()?
            .into_iter()
            .zip(self.matches_by_change(read, &[])?)
        {
            ensure!(
                matched,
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
