//! Inspect a single independently saved legacy knob. No token from an
//! observed companion can enter a native writer or the live editor.
use super::*;
use crate::h90::{builder::NativeProgram, install::RecordedRecall, tone::NativeLibrary};

fn binding(t: &Target) -> Option<(usize, u32)> {
    let [bank @ 0..=1, 6, index] = t.address else {
        return None;
    };
    let (_, _, label, 31, min, max, unit) =
        crate::h90::install::numeric_domain(&t.algorithm, index)?
    else {
        return None;
    };
    (t.mode == "display"
        && t.draft_control.is_none()
        && ['A', 'B'][bank as usize] == t.side
        && (t.control.as_str(), t.min, t.max, t.unit.as_str()) == (label, min, max, unit))
        .then_some((bank as usize, index))
}

/// Identify a checked saved companion without trying an edit or guessing a
/// conversion. Only the active profile and this exact source can do so.
pub(super) fn requirement(program: &NativeProgram, t: &Target) -> Option<Value> {
    let (bank, index) = binding(t)?;
    let (key, value, _) = program.effects[bank].taper_point(&t.algorithm, t.side, index)?;
    (value.to_bits() == f64::from(t.current).to_bits()).then(|| {
        json!({
            "scalar_field":key, "companion_field":format!("{key}_denormalized_pretaper"),
            "requires_single_edit":true,"requires_saved_reference":true,
            "requires_separate_recall":true,"save_allowed":false
        })
    })
}

/// Only a new, separately named program on one previously inactive INIT.
/// Neither endpoint proves which save operation produced the new file.
fn reference_slot(before: &Playlist, after: &Playlist, home: u8) -> Result<u8> {
    ensure!(
        before.manifest.is_some()
            && after.manifest.is_some()
            && before.device_profile()? == after.device_profile()?
            && before.list == after.list
            && before.name == after.name
            && before.entries.len() == 99
            && before.entries.keys().eq(after.entries.keys())
            && before.edit_marker == Some(1)
            && after.working == Some(home)
            && after.edit_marker.is_none(),
        "expected the original H90 target and a clean return to the original position"
    );
    after.require_known_start()?;
    let mut different = before
        .entries
        .keys()
        .filter(|s| before.entries[s] != after.entries[s]);
    let slot = *different.next().context("no newly saved H90 reference")?;
    ensure!(
        different.next().is_none(),
        "more than one H90 position changed"
    );
    before.init_digest(slot)?;
    let init = &before.entries[&slot];
    let entry = &after.entries[&slot];
    ensure!(
        !entry.blank
            && before.available_name(&entry.name)
            && before
                .aliases(slot)
                .iter()
                .all(|s| before.entries[s] == *init && before.working != Some(*s))
            && after.aliases(slot) == [slot]
            && entry.ids.scope == init.ids.scope,
        "expected one new unique H90 reference at an inactive INIT"
    );
    entry.ids.ensure_fresh(&before.reserved())?;
    Ok(slot)
}

/// Undo precisely two decimal tokens in a copy, using the literal original
/// spelling. Everything else, including unknown bytes, must be identical.
fn observed_pair(original: &Effect, saved: &Effect, t: &Target, next: f32) -> Result<Value> {
    let (_, index) = binding(t).context("unknown H90 taper control or active range")?;
    let point = |effect: &Effect| {
        effect
            .taper_point(&t.algorithm, t.side, index)
            .context("unverified H90 taper or controller layout")
    };
    let (key, start, from) = point(original)?;
    let (other, end, to) = point(saved)?;
    ensure!(
        key == other
            && start.to_bits() == f64::from(t.current).to_bits()
            && end.to_bits() == f64::from(next).to_bits()
            && t.current != next
            && next.fract() == 0.,
        "H90 taper scalar differs from the selected or auditioned knob"
    );
    let mut masked = saved.clone();
    let old = original
        .payload
        .as_deref()
        .context("missing initial H90 payload")?;
    let raw = masked
        .payload
        .as_mut()
        .context("missing saved H90 payload")?;
    let companion = format!("{key}_denormalized_pretaper");
    for field in [key, &companion] {
        let original_number = number_token(std::str::from_utf8(old)?, field)?;
        let saved_number = number_token(std::str::from_utf8(raw)?, field)?;
        raw.splice(saved_number, old[original_number].iter().copied());
    }
    ensure!(
        &masked == original,
        "unrelated H90 taper settings or assignments changed"
    );
    Ok(json!({
        "side":t.side, "algorithm":t.algorithm, "address":t.address, "control":t.control,
        "unit":t.unit, "scalar_field":key, "companion_field":companion,
        "original":{"value":start,"companion":from,"position":t.position},
        "saved_reference":{"value":end,"companion":to},
        "companion_value_changed":from.to_bits() != to.to_bits()
    }))
}

impl LiveSession {
    /// Compare one verified working edit to a separate complete, saved
    /// playlist. An optional ordinary library selection verifies the recall
    /// of that *existing* file. No generated candidate or approval.
    pub fn inspect_taper(
        &self,
        library: &Library,
        tone: &LiveTone,
        reference: &Playlist,
        recall: Option<&RecordedRecall>,
    ) -> Result<Value> {
        let current = &self.current;
        let prior = &current.inventory;
        ensure!(
            !self.restore_only
                && self.manual.is_empty()
                && self.chain != self.selection
                && current.working.edit_marker == Some(1)
                && prior.working == Some(current.slot)
                && self.home != current.slot
                && tone.settings().len() == 1
                && self.plan(&self.tone_request(tone)?)?.is_empty(),
            "expected one accepted, unprotected H90 working edit with zero repeat writes"
        );
        let settings = self.changed_settings()?;
        let &[(t, next)] = settings.as_slice() else {
            anyhow::bail!("inspect exactly one H90 working knob");
        };
        let (bank, _) = binding(t).context("expected a working-only H90 display control")?;
        let edits = wire_live::save_changes(&self.baseline, &current.working_data, None)?;
        let [(_, end)] = edits.as_slice() else {
            anyhow::bail!("expected an isolated H90 knob change");
        };
        let control = current
            .working
            .controls
            .iter()
            .find(|c| c.address == t.address)
            .context("missing H90 taper knob")?;
        t.validate_observation(&end.row, control)?;
        ensure!(
            end.row.value.to_bits() == next.to_bits()
                && end.row.position.is_some()
                && end.row.display.is_some(),
            "missing exact H90 working point"
        );

        let slot = reference_slot(prior, reference, self.home)?;
        let writer = self.writer(library)?;
        let original = writer.compile(&serde_json::to_vec(&self.source)?, None)?;
        let candidate = &reference.entries[&slot];
        let seed = &prior.entries[&current.slot];
        ensure!(
            seed.ids.references == candidate.ids.references && seed.codes == candidate.codes,
            "H90 effects differ from the original"
        );
        let mut compared = NativeProgram::decode(&candidate.raw)?;
        compared.verify_readback(&candidate.raw, &candidate.ids)?;
        let pair = observed_pair(
            &original.program.effects[bank],
            &compared.effects[bank],
            t,
            next,
        )?;
        compared.effects[bank] = original.program.effects[bank].clone();
        compared.name.clone_from(&original.program.name);
        compared
            .verify_readback(&seed.raw, &seed.ids)
            .context("unrelated H90 program properties, effects or routing changed")?;

        let library = Library::from_playlist(reference.clone())?;
        let saved = NativeLibrary::new(&library)?.saved_reference(slot)?;
        ensure!(
            saved.names == original.names,
            "H90 reference labels changed"
        );
        let plan = saved.library_selection(reference, slot)?;
        let mut result = json!({
            "format":"rigzen.h90.taper-observation","version":1,
            "slot":slot,"pair":pair,"auditioned_position":end.row.position,
            "auditioned_display":end.row.display,"reference_yaml":saved.report["yaml"],
            "saved_reference_checked":true,"other_saved_positions_unchanged":98,
            "save_operation_verified":false,"reference_recall_verified":false,
            "save_allowed":false,"device_access":false,"device_writes":0,
            "automatic_retry":false,"conversion_verified":false
        });
        if let Some(RecordedRecall {
            log,
            read,
            snapshot,
            events,
        }) = recall
        {
            let receipt = checked_library_selection(slot, &plan, log, read, snapshot, events)?;
            ensure!(
                log.before.fingerprint()? == reference.fingerprint()?
                    && receipt["saved_playlist_unchanged"] == true
                    && receipt["routing_match"] == true,
                "missing exact H90 reference selection, notifications or clean read"
            );
            let differences = wire_live::recall_changes(&current.working_data, &read.working_data)?;
            let exact = differences.is_empty()
                && discover(read, saved.names.each_ref().map(String::as_str))?
                    .iter()
                    .any(|r| {
                        r.address == t.address
                            && r.algorithm == t.algorithm
                            && r.control == t.control
                            && r.current.to_bits() == next.to_bits()
                    });
            if exact {
                wire_live::same_controls(&current.working_data, &read.working_data)?;
            }
            result["reference_recall_verified"] = exact.into();
            result["recall_differences"] = differences.into();
            result["saved_positions_unchanged_on_recall"] = json!(99);
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::h90::{
        builder,
        install::{Entry, device::tests::guarded_mix, numeric_domain},
    };

    fn token(effect: &mut Effect, field: &str, literal: &[u8]) -> Result<()> {
        let raw = effect.payload.as_mut().unwrap();
        let range = number_token(std::str::from_utf8(raw)?, field)?;
        raw.splice(range, literal.iter().copied());
        Ok(())
    }

    #[test]
    fn every_profiled_companion_accepts_only_an_isolated_saved_pair() -> Result<()> {
        let mut checked = 0;
        let mut program = NativeProgram::decode(&guarded_mix(None)?.entries[&99].raw)?;
        for (name, side, indices) in [
            ("HotSawz", 'A', &[6][..]),
            ("Harmadillo", 'B', &[3, 5]),
            ("Reverse Reverb", 'B', &[0, 3, 5, 6, 7, 8, 9]),
        ] {
            let original = Effect::synthetic_taper(name)?;
            for &index in indices {
                let (_, _, control, _, min, max, unit) = numeric_domain(name, index).unwrap();
                let t = Target {
                    side,
                    address: [u32::from(side == 'B'), 6, index],
                    algorithm: name.into(),
                    control: control.into(),
                    draft_control: None,
                    current: min,
                    min,
                    max,
                    step: Some(1.),
                    mode: "display".into(),
                    position: Some(0.),
                    default: None,
                    unit: unit.into(),
                    points: None,
                };
                program.effects[t.address[0] as usize] = original.clone();
                let info = requirement(&program, &t).unwrap();
                assert_eq!(info["save_allowed"], false);
                let mut mismatched = t.clone();
                mismatched.max += 1.;
                assert!(requirement(&program, &mismatched).is_none());
                let mut saved = original.clone();
                let key = saved.preserved_taper_test(name, side, index, max).unwrap();
                let companion = format!("{key}_denormalized_pretaper");
                assert_eq!(info["scalar_field"], key);
                assert_eq!(info["companion_field"], companion);
                let unchanged = observed_pair(&original, &saved, &t, max)?;
                assert_eq!(unchanged["companion_value_changed"], false);
                token(&mut saved, &companion, b"0.750000")?;
                let pair = observed_pair(&original, &saved, &t, max)?;
                assert_eq!(pair["original"]["companion"], 0.25);
                assert_eq!(pair["saved_reference"]["companion"], 0.75);
                assert_eq!(pair["companion_value_changed"], true);
                assert_eq!(pair["companion_field"], companion);
                assert!(observed_pair(&original, &saved, &t, max.next_down()).is_err());
                let mut other_side = t.clone();
                other_side.side = if side == 'A' { 'B' } else { 'A' };
                assert!(observed_pair(&original, &saved, &other_side, max).is_err());
                for fault in 0..5 {
                    let mut bad = saved.clone();
                    match fault {
                        0 => token(&mut bad, &companion, b"1")?,
                        1 => {
                            bad.assignments.pop();
                        }
                        2 => bad.label.push('!'),
                        3 => token(&mut bad, key, format!("{max}.0000001").as_bytes())?,
                        _ => token(&mut bad, &companion, b"0.75,\"extra\":1")?,
                    }
                    assert!(observed_pair(&original, &bad, &t, max).is_err());
                }
                checked += 1;
            }
        }
        assert_eq!(checked, 10);
        Ok(())
    }

    #[test]
    fn compare_only_one_new_named_reference_on_the_same_clean_playlist() -> Result<()> {
        let mut after = guarded_mix(None)?;
        let original = &after.entries[&99];
        // guarded_mix exercises arbitrary general property values and
        // controller targets. Only a normal native draft can be adopted.
        let base = NativeLibrary::new(&Library::from_playlist(after.clone())?)?;
        assert!(base.saved_reference(99).is_err());
        let copy = base
            .compile(
                br#"format: rigzen.h90.draft
version: 1
name: Test copy
routing: parallel
a: {algorithm: Room, reference: 99}
"#,
                None,
            )?
            .program;
        let mut ids = builder::offline_ids("synthetic taper");
        ids.scope.clone_from(&original.ids.scope);
        ids.references.clone_from(&original.ids.references);
        let entry = Entry::decode_target(copy.build_with(&ids)?.into(), after.device_profile()?)?;
        let mut prior = after.clone();
        prior.edit_marker = Some(1);
        after.entries.insert(23, entry);
        assert_eq!(reference_slot(&prior, &after, 99)?, 23);
        assert!(reference_slot(&prior, &prior, 99).is_err());
        let library = NativeLibrary::new(&Library::from_playlist(after.clone())?)?;
        let draft = library.saved_reference(23)?;
        draft.library_selection(&after, 23)?;
        for fault in 0..8 {
            let mut bad = after.clone();
            match fault {
                0 => bad.working = Some(23),
                1 => bad.edit_marker = Some(1),
                2 => bad.entries.get_mut(&23).unwrap().name = prior.entries[&99].name.clone(),
                3 => {
                    bad.entries.get_mut(&23).unwrap().ids.program =
                        prior.entries[&99].ids.program.clone()
                }
                4 => bad.entries.get_mut(&22).unwrap().blank = false,
                5 => {
                    bad.entries.remove(&21);
                }
                6 => bad.manifest = None,
                _ => bad.list.push('!'),
            }
            assert!(reference_slot(&prior, &bad, 99).is_err(), "fault {fault}");
        }
        prior.entries.get_mut(&23).unwrap().blank = false;
        assert!(reference_slot(&prior, &after, 99).is_err());
        Ok(())
    }
}
