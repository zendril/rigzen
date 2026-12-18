//! Operator-only unsaved trial. Bind the same named variation used by the
//! offline planner to a fresh, complete working and saved observation.
use super::*;
use crate::h90::sysex::mix;
use crate::source::Source;

pub struct ParameterWrite(Vec<u8>);
impl ParameterWrite {
    pub fn into_bytes(self) -> Vec<u8> {
        self.0
    }
}

pub struct ParameterTrial<'a> {
    before: &'a WorkingObservation,
    review: Value,
    current: u8,
    desired: u8,
    initial: mix::Evidence,
    write: Option<ParameterWrite>,
}

impl WorkingObservation {
    fn mix_entry(&self, source: &Definition, knob: &Knob) -> Result<(u8, u8, mix::Evidence)> {
        self.verify_active_effects()?;

        let entry = knob
            .model
            .working_mix_trial
            .as_ref()
            .context("no registered H90 Mix input")?;
        ensure!(
            knob.side == entry.side
                && knob.index == 0
                && knob.model.controls[0].key == entry.control
                && BOOK.working_mix(knob.requested),
            "H90 A Mix requires an exact supported whole percentage"
        );
        let projection = self.project(source, knob)?;
        let row = projection.row;
        ensure!(
            row.address == mix::ROW
                && row.key.as_deref() == Some(entry.control)
                && row.object == "tjknobs-knob10"
                && row.label.as_deref() == Some("Mix")
                && row.value.is_f64(),
            "missing or inconsistent H90 A Mix control"
        );
        let current = row.value.as_f64().context("expected Mix percentage")?;
        ensure!(
            BOOK.working_mix(current) && BOOK.working_mix(f64::from(knob.base)),
            "H90 A Mix must have an exactly reversible value before editing"
        );
        ensure!(
            matches!(self.working.edit_marker, None | Some(1))
                && (projection.differences.is_empty() || self.working.edit_marker == Some(1)),
            "inconsistent H90 edit marker"
        );
        let current = current as u8;
        let evidence = mix::evidence(&self.working_data, current)?;
        Ok((current, knob.requested as u8, evidence))
    }

    pub fn parameter_trial(&self, bytes: &[u8]) -> Result<ParameterTrial<'_>> {
        let change = Source::working_h90_change(bytes)?;
        let entry = &self.inventory.entries[&self.slot];
        let source = Definition::read(&entry.raw)?;
        let knob = change
            .single(&source)?
            .context("expected exactly one H90 control")?;
        ensure!(
            knob.model.name == "Room",
            "h90-edit is scoped to Room. Use tone preview for other profiles"
        );
        self.control_trial(&source, &knob, &digest(bytes))
    }

    pub(in crate::h90::install::working) fn control_trial(
        &self,
        source: &Definition,
        knob: &Knob,
        binding: &str,
    ) -> Result<ParameterTrial<'_>> {
        let (current, desired, initial) = self.mix_entry(source, knob)?;
        let mut review = json!({"format":"rigzen.h90.mix-trial","version":1,"slot":self.slot,
            "control":format!("Mix (%) [{}]",knob.model.controls[knob.index].key),"algorithm":knob.model.name,"side":"A",
            "from":current,"to":desired,"edit_marker":self.working.edit_marker,
            "working_only":true,"edit_count":usize::from(current!=desired),
            "saves":0,"imports":0,"selections":0,"retry":false});
        let write = if current == desired {
            None
        } else {
            let (frame, hash) = mix::encode(desired)?;
            review["property_sha256"] = hash.into();
            // Bind the reverse operation to the same two checked encodings.
            review["reverse_property_sha256"] = mix::encode(current)?.1.into();
            Some(ParameterWrite(frame))
        };
        let id = digest(&serde_json::to_vec(&(
            &review,
            &self.inventory.manifest,
            &self.list_body,
            &self.working_body,
            binding,
        ))?);
        review["edit_id"] = id.into();
        Ok(ParameterTrial {
            before: self,
            review,
            current,
            desired,
            initial,
            write,
        })
    }
    pub(in crate::h90::install::working) fn same_target(&self, other: &Self) -> Result<()> {
        ensure!(
            self.slot == other.slot
                && self.inventory.profile == other.inventory.profile
                && self.list_body == other.list_body
                && self.inventory.entries == other.inventory.entries
                && self.working.preset_ids == other.working.preset_ids
                && self.working.id == other.working.id,
            "H90 identity, playlist, selection or saved programs changed"
        );
        Ok(())
    }
}

impl ParameterTrial<'_> {
    pub fn review(&self) -> &Value {
        &self.review
    }

    /// Claim one typed edit. No retry, generic sender, import or save fallback.
    pub fn authorize(&mut self, id: &str, fresh: &WorkingObservation) -> Result<ParameterWrite> {
        ensure!(self.review["edit_id"] == id, "stale H90 edit approval");
        self.before.same_target(fresh)?;
        ensure!(
            self.before.working_body == fresh.working_body,
            "H90 changed since review"
        );
        self.write
            .take()
            .context("H90 edit already claimed or no change needed")
    }

    pub(in crate::h90::install::working) fn check(
        &self,
        after: &WorkingObservation,
    ) -> Result<mix::Evidence> {
        ensure!(
            self.current != self.desired,
            "unchanged trials have no delivery"
        );
        self.before.same_target(after)?;
        let observed = mix::evidence(&after.working_data, self.desired)?;
        ensure!(
            self.initial.rest == observed.rest
                && (self.desired > self.current && observed.position > self.initial.position
                    || self.desired < self.current && observed.position < self.initial.position),
            "H90 unrelated properties changed or knob did not follow Mix"
        );
        // Also compare the independent typed model, including CC assignments.
        let mut expected = self.before.working.controls.clone();
        let target = expected
            .iter_mut()
            .find(|r| r.address == mix::ROW)
            .context("missing Mix")?;
        target.value = json!(f32::from(self.desired));
        target.display = Some(self.desired.to_string());
        ensure!(
            expected == after.working.controls
                && self.before.working.tables.mappings == after.working.tables.mappings,
            "unexpected H90 working control or controller change"
        );
        let Comparison::Controls {
            differences,
            unresolved,
            performance,
            ..
        } = &after.against_saved
        else {
            anyhow::bail!("unresolved H90 readback");
        };
        ensure!(
            unresolved.is_empty()
                && performance.supported_fields_match
                && (differences.is_empty() && after.working.edit_marker.is_none()
                    || after.working.edit_marker == Some(1)),
            "unexpected edit marker, routing, assignment or saved difference"
        );
        Ok(observed)
    }

    pub fn verify(&self, after: &WorkingObservation, events: &[u8]) -> Result<Value> {
        let observed = self.check(after)?;
        mix::feedback(events, &after.working, self.desired, observed.position)?;
        let mut result = self.review.clone();
        result["verification"] = json!({"working_mix":self.desired,
           "edit_marker":after.working.edit_marker,"events_matched":true,
           "working_rows_checked":after.working.controls.len(),
           "other_properties_unchanged":true,"assignments_unchanged":true,
           "saved_programs_unchanged":after.inventory.entries.len(),
           "matches_supported_saved_settings":after.inventory.working_controls.is_some()});
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::tests::mix_sample;
    use super::*;
    const CHANGE: &[u8] = br#"format: rigzen.variation
version: 1
h90:
  a:
    algorithm: Room
    controls:
      "Mix (%) [mmix]": 15
"#;
    const REVERSE:&[u8]=br#"{"format":"rigzen.variation","version":1,"h90":{"a":{"algorithm":"Room","controls":{"Mix (%) [mmix]":14}}}}"#;
    #[test]
    fn trial_bound_to_the_full_saved_and_working_state() -> Result<()> {
        let a = mix_sample(None, None)?;
        let mut b = mix_sample(Some(1), Some(15.))?;
        let mut edit = a.parameter_trial(CHANGE)?;
        let id = edit.review()["edit_id"].as_str().unwrap().to_string();
        assert!(edit.authorize("wrong", &a).is_err());
        assert!(edit.authorize(&id, &b).is_err());
        let msg = edit.authorize(&id, &a)?.into_bytes();
        assert_eq!(wire::decode(&msg, &mut 1024)?.0, 0x18);
        assert!(edit.authorize(&id, &a).is_err());
        assert!(edit.check(&a).is_err());
        edit.check(&b)?;
        assert!(edit.verify(&b, &[]).is_err());
        use crate::h90::builder::mix_events;
        let events = mix_events(&b.working.id, b.slot, 15);
        let proof = edit.verify(&b, &events)?;
        assert_eq!(
            proof["verification"]["matches_supported_saved_settings"],
            false
        );
        assert!(
            edit.verify(&b, &mix_events(&b.working.id, b.slot, 14))
                .is_err()
        );
        assert!(
            edit.verify(&b, &mix_events(&b.working.id, b.slot - 1, 15))
                .is_err()
        );
        assert!(edit.verify(&b, &mix_events("other", b.slot, 15)).is_err());
        assert!(edit.verify(&a, &events).is_err());
        let mut repeat = b.parameter_trial(CHANGE)?;
        assert_eq!(repeat.review()["edit_count"], 0);
        let key = repeat.review()["edit_id"].as_str().unwrap().to_string();
        assert!(repeat.authorize(&key, &b).is_err());
        let undo = b.parameter_trial(REVERSE)?;
        let restored = mix_sample(Some(1), Some(14.))?;
        let r = undo.verify(&restored, &mix_events(&a.working.id, a.slot, 14))?;
        assert_eq!(r["verification"]["matches_supported_saved_settings"], true);
        assert_eq!(r["verification"]["edit_marker"], 1);
        assert_eq!(r["verification"]["saved_programs_unchanged"], 99);
        undo.check(&a)?;
        let other = b.inventory.entries[&99].clone();
        b.inventory.entries.insert(3, other);
        assert!(edit.check(&b).is_err());
        Ok(())
    }
    #[test]
    fn repeated_changes_use_actual_working_values_and_exact_readback() -> Result<()> {
        let mut current = mix_sample(None, None)?;
        let mut previous = 14;
        for n in [38, 1, 100, 14] {
            let change = std::str::from_utf8(CHANGE)?.replace(": 15", &format!(": {n}"));
            let mut planned = current.parameter_trial(change.as_bytes())?;
            assert_eq!(planned.review()["from"], previous);
            let id = planned.review()["edit_id"].as_str().unwrap().to_owned();
            planned.authorize(&id, &current)?;
            let next = mix_sample(Some(1), Some(f32::from(n)))?;
            let events = crate::h90::builder::mix_events(&current.working.id, current.slot, n);
            planned.verify(&next, &events)?;
            assert_eq!(
                next.parameter_trial(change.as_bytes())?.review()["edit_count"],
                0
            );
            current = next;
            previous = n;
        }
        Ok(())
    }
    #[test]
    fn reject_rounded_mix_unknown_controls_and_collateral_changes() -> Result<()> {
        let mut a = mix_sample(None, None)?;
        let mut b = mix_sample(Some(1), Some(15.))?;
        let edit = a.parameter_trial(CHANGE)?;
        *b.working_data.last_mut().unwrap() ^= 1;
        assert!(edit.check(&b).is_err());
        assert!(
            mix_sample(Some(1), Some(14.9))?
                .parameter_trial(CHANGE)
                .is_err()
        );
        for v in ["14.1", "0", "-1", "101", "true"] {
            let arg = std::str::from_utf8(CHANGE)?.replace(": 15", &format!(": {v}"));
            assert!(a.parameter_trial(arg.as_bytes()).is_err());
        }
        a.inventory.profile = None;
        assert!(a.parameter_trial(CHANGE).is_err());
        Ok(())
    }
}
