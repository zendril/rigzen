//! A revision preflights every display entry together. Dispatch is serial,
//! with an independent working read after each one and a full inventory at
//! both ends. The first ambiguous response terminates the revision.
use super::*;
use crate::h90::{
    models::WorkingInput,
    sysex::{Working, mix},
};
use crate::source::Source;

#[path = "library_edit.rs"]
mod library_edit;

pub struct ParameterWrite(pub(in crate::h90::install::working) Vec<u8>);
impl ParameterWrite {
    pub fn into_bytes(self) -> Vec<u8> {
        self.0
    }
}

struct Step {
    input: WorkingInput,
    current: u8,
    desired: u8,
    write: Option<ParameterWrite>,
}

pub struct ParameterTrial<'a> {
    before: &'a WorkingObservation,
    review: Value,
    steps: Vec<Step>,
    initial: mix::Observed,
    // Positions actually observed after each completed delivery. Never
    // calculate a position using a guessed taper, even for Mix.
    completed: Vec<f32>,
    stopped: bool,
    library: Option<library_edit::Trial>,
}

impl WorkingObservation {
    pub(in crate::h90::install::working) fn input_status(
        &self,
        input: WorkingInput,
        row: &Control,
        program: &crate::h90::Program,
    ) -> Result<u8, &'static str> {
        // A fractional saved value can round to a whole number at working
        // precision. Never admit it based only on the f32 projection.
        let saved = program
            .algorithm_data
            .get(&input.side)
            .and_then(|a| a.get(input.field.key))
            .and_then(Value::as_f64)
            .ok_or("unresolved_parameter")?;
        if self.tempo_mode(input.address()[0]) != Some(0) {
            return Err("unverified_tempo_mode");
        }
        if !input.matches(row)
            || row.has_mapping != self.working.tables.mappings.contains_key(&row.address)
        {
            return Err("unresolved_working_state");
        }
        let number = row.value.as_f64().ok_or("missing_numeric_value")?;
        if !input.accepts(saved) || !input.accepts(number) {
            return Err(input.limit());
        }
        let n = number as u8;
        if row.display.as_deref() != Some(input.display(n).trim()) {
            return Err("unverified_working_properties");
        }
        mix::observe(&self.working_data, &[(input, n)])
            .map_err(|_| "unverified_working_properties")?;
        Ok(n)
    }

    pub fn parameter_trial(&self, bytes: &[u8]) -> Result<ParameterTrial<'_>> {
        let change = Source::working_h90_change(bytes)?;
        let entry = &self.inventory.entries[&self.slot];
        let source = Definition::read(&entry.raw)?;
        let knob = change
            .single(&source)?
            .context("expected exactly one H90 control")?;
        ensure!(
            knob.model.name == "Room" && knob.side == 'A' && knob.index == 0,
            "h90-edit is scoped to Room A Mix. Use tone preview for other controls"
        );
        self.control_trial(&source, &[&knob], &digest(bytes))
    }

    pub(in crate::h90::install::working) fn control_trial(
        &self,
        source: &Definition,
        knobs: &[&Knob],
        binding: &str,
    ) -> Result<ParameterTrial<'_>> {
        ensure!(!knobs.is_empty(), "expected an H90 working change");
        let program = parse_native(&self.inventory.entries[&self.slot].raw)?;
        self.checked_differences(&program)?;
        let mut steps = Vec::new();
        let mut reviews = Vec::new();
        for knob in knobs {
            let input = knob
                .model
                .working_input(knob.side, knob.index)
                .context("unsupported H90 working control")?;
            ensure!(
                input.accepts(knob.requested),
                "unsupported H90 working value"
            );
            let projection = self.project(source, knob)?;
            ensure!(
                matches!(self.working.edit_marker, None | Some(1))
                    && (projection.differences.is_empty() || self.working.edit_marker == Some(1)),
                "inconsistent H90 edit marker"
            );
            let current = self
                .input_status(input, projection.row, &program)
                .map_err(|e| {
                    anyhow::anyhow!("cannot edit H90 {}.{}: {e}", input.side, input.field.name)
                })?;
            let desired = knob.requested as u8;
            ensure!(
                knobs.len() == 1 || current != desired,
                "unchanged entry in H90 revision"
            );
            let f = input.field;
            let mut review = json!({"format":if input.address()==mix::ROW {"rigzen.h90.mix-trial"}else{"rigzen.h90.knob-trial"},
                "version":1,"slot":self.slot,
                "control":format!("{} ({}) [{}]",f.name,f.unit,f.key),"algorithm":knob.model.name,"side":input.side,
                "from":current,"to":desired,"edit_marker":self.working.edit_marker,
                "working_only":true,"edit_count":usize::from(current!=desired),
                "saves":0,"imports":0,"selections":0,"retry":false});
            let write = if current == desired {
                None
            } else {
                let (frame, hash) = mix::encode(input, desired)?;
                review["property_sha256"] = hash.into();
                review["reverse_property_sha256"] = mix::encode(input, current)?.1.into();
                Some(ParameterWrite(frame))
            };
            steps.push(Step {
                input,
                current,
                desired,
                write,
            });
            reviews.push(review);
        }
        let initial = mix::observe(
            &self.working_data,
            &steps
                .iter()
                .map(|s| (s.input, s.current))
                .collect::<Vec<_>>(),
        )?;
        let mut review = if reviews.len() == 1 {
            reviews.remove(0)
        } else {
            json!({"format":"rigzen.h90.knob-revision","version":1,"slot":self.slot,
                "working_only":true,"edit_count":steps.len(),"edits":reviews,
                "saves":0,"imports":0,"selections":0,"retry":false})
        };
        review["edit_id"] = digest(&serde_json::to_vec(&(
            &review,
            &self.inventory.manifest,
            &self.list_body,
            &self.working_body,
            binding,
        ))?)
        .into();
        Ok(ParameterTrial {
            before: self,
            review,
            steps,
            initial,
            completed: Vec::new(),
            stopped: false,
            library: None,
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

    pub fn authorize(&mut self, id: &str, fresh: &WorkingObservation) -> Result<ParameterWrite> {
        ensure!(self.review["edit_id"] == id, "stale H90 edit approval");
        self.before.same_target(fresh)?;
        ensure!(
            self.before.working_body == fresh.working_body,
            "H90 changed since review"
        );
        self.steps[0]
            .write
            .take()
            .context("H90 edit already claimed or no change needed")
    }

    /// Number of intermediate snapshots required before the final inventory.
    pub fn intermediate_count(&self) -> usize {
        self.steps.len() - 1
    }

    /// Verify and consume one intermediate response before releasing the
    /// next entry. Replaying archives follows this path without a transport.
    pub fn advance(&mut self, snapshot: &[u8], events: &[u8]) -> Result<ParameterWrite> {
        let next = self.completed.len() + 1;
        ensure!(
            !self.stopped && next < self.steps.len() && self.steps[next - 1].write.is_none(),
            "unexpected H90 revision step"
        );
        self.stopped = true;
        let (list, bytes) = super::super::working_bodies(snapshot)?;
        ensure!(
            list == self.before.list_body,
            "H90 playlist changed during revision"
        );
        let report = sysex::inspect(snapshot)?;
        let saved = parse_native(&self.before.inventory.entries[&self.before.slot].raw)?;
        let comparison = comparison::from_inputs(Some(&saved), Some(&report))
            .context("missing intermediate H90 state")?;
        let work = report.working.context("missing H90 working read")?;
        let position = self.delivery(&bytes, &work, &comparison, events)?;
        let outbound = self.steps[next]
            .write
            .take()
            .context("H90 entry already claimed")?;
        self.completed.push(position);
        self.stopped = false;
        Ok(outbound)
    }

    fn checked_positions(
        &self,
        bytes: &[u8],
        working: &Working,
        against: &Comparison,
        count: usize,
    ) -> Result<Vec<f32>> {
        let before = &self.before.working;
        ensure!(
            before.slot == working.slot
                && before.id == working.id
                && before.preset_ids == working.preset_ids,
            "wrong H90 working program"
        );
        let mut expected = before.controls.clone();
        let mut observed_inputs = Vec::new();
        for (i, step) in self.steps.iter().enumerate() {
            let active = i < count;
            let number = if active { step.desired } else { step.current };
            observed_inputs.push((step.input, number));
            if active {
                let row = expected
                    .iter_mut()
                    .find(|r| r.address == step.input.address())
                    .context("missing H90 working knob")?;
                row.value = json!(f32::from(number));
                row.display = Some(number.to_string());
            }
        }
        let observed = mix::observe(bytes, &observed_inputs)?;
        ensure!(
            self.initial.rest == observed.rest
                && expected == working.controls
                && before.tables.mappings == working.tables.mappings,
            "unexpected H90 property, control or controller change"
        );
        for (i, step) in self.steps.iter().enumerate() {
            let first = self.initial.positions[i];
            let now = observed.positions[i];
            ensure!(
                if i < count {
                    step.input.follows(step.current, step.desired, first, now)
                } else {
                    first == now
                },
                "unexpected H90 knob position"
            );
        }
        if let Some(trial) = &self.library {
            trial.readback(self, working, &observed)?;
            return Ok(observed.positions);
        }
        let Comparison::Controls {
            differences,
            unresolved,
            performance,
            ..
        } = against
        else {
            anyhow::bail!("unresolved H90 readback");
        };
        ensure!(
            unresolved.is_empty()
                && performance.supported_fields_match
                && (differences.is_empty() && working.edit_marker.is_none()
                    || working.edit_marker == Some(1)),
            "unexpected edit marker, routing, assignment or saved difference"
        );
        Ok(observed.positions)
    }

    fn delivery(
        &self,
        bytes: &[u8],
        working: &Working,
        against: &Comparison,
        events: &[u8],
    ) -> Result<f32> {
        let i = self.completed.len();
        let positions = self.checked_positions(bytes, working, against, i + 1)?;
        ensure!(
            positions.starts_with(&self.completed),
            "earlier H90 position changed"
        );
        let step = &self.steps[i];
        mix::feedback(events, working, step.input, step.desired, positions[i])?;
        Ok(positions[i])
    }

    // Verify the complete net difference between the clean session start and
    // a candidate for an explicit save. This never authorizes a delivery.
    pub(in crate::h90::install::working) fn check(&self, after: &WorkingObservation) -> Result<()> {
        self.before.same_target(after)?;
        self.checked_positions(
            &after.working_data,
            &after.working,
            &after.against_saved,
            self.steps.len(),
        )?;
        Ok(())
    }

    pub fn verify(&self, after: &WorkingObservation, events: &[u8]) -> Result<Value> {
        ensure!(
            !self.stopped && self.completed.len() == self.intermediate_count(),
            "H90 revision incomplete"
        );
        self.before.same_target(after)?;
        self.delivery(
            &after.working_data,
            &after.working,
            &after.against_saved,
            events,
        )?;
        let mut result = self.review.clone();
        result["verification"] = json!({
           "edit_marker":after.working.edit_marker,"events_matched":true,
           "working_rows_checked":after.working.controls.len(),
           "other_properties_unchanged":true,"assignments_unchanged":true,
           "saved_programs_unchanged":after.inventory.entries.len(),
           "matches_supported_saved_settings":after.inventory.working_controls.is_some()});
        if let Some(trial) = &self.library {
            trial.verification(&mut result["verification"]);
        }
        if self.steps.len() == 1 && self.steps[0].input.address() == mix::ROW {
            result["verification"]["working_mix"] = self.steps[0].desired.into();
        } else {
            result["verification"]["working_controls"]=json!(self.steps.iter().map(|s|
                json!({"side":s.input.side,"control":s.input.field.name,"value":s.desired})).collect::<Vec<_>>());
            result["verification"]["independent_readbacks"] = self.steps.len().into();
        }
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
