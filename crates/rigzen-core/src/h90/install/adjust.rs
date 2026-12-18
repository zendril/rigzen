//! Incremental updates for a single, already selected H90 program.
//! Compile no fallback import. One unsupported change blocks the whole update.
use super::*;
use crate::h90::{models::BOOK, source::Definition, tone::Tone};

pub struct ToneUpdate<'a> {
    review: Value,
    trial: Option<ParameterTrial<'a>>,
}

impl<'a> ToneUpdate<'a> {
    pub fn review(&self) -> &Value {
        &self.review
    }

    /// Call against the freshly observed state. The resulting one-shot
    /// trial still requires the exact observation at dispatch.
    pub fn approved(self, preview_id: &str) -> Result<Option<ParameterTrial<'a>>> {
        ensure!(
            self.review["can_apply"] == true && self.review["preview_id"] == preview_id,
            "blocked or stale H90 tone preview"
        );
        Ok(self.trial)
    }
}

impl WorkingObservation {
    pub(super) fn verify_active_effects(&self) -> Result<()> {
        let entry = &self.inventory.entries[&self.slot];
        let profile = self
            .inventory
            .profile
            .as_ref()
            .context("H90 target observation required")?;
        let b = crate::h90::Buffer(&self.working_data);
        let meta = b.required(b.required(b.payload(sysex::WORKING)?, 0)?, 0)?;
        for (index, code) in entry.codes.iter().enumerate() {
            let preset = b.required(meta, 3 + index)?;
            let name = BOOK.code(*code).map_or(BOOK.thru.name, |m| m.name);
            let reference = b.text(preset, 3)?;
            ensure!(
                b.uint(preset, 2)? == *code
                    && reference == entry.ids.references[index]
                    && profile.effect_name(&reference) == Some(name),
                "unverified active H90 effect"
            );
        }
        Ok(())
    }

    pub(super) fn checked_differences(
        &self,
        program: &crate::h90::Program,
    ) -> Result<&[comparison::Difference]> {
        self.verify_active_effects()?;
        let Comparison::Controls {
            differences,
            unresolved,
            performance,
            ..
        } = &self.against_saved
        else {
            anyhow::bail!("unrecognized H90 working program");
        };
        ensure!(
            unresolved.is_empty()
                && performance.supported_fields_match
                && matches!(self.working.edit_marker, None | Some(1))
                && (differences.is_empty() || self.working.edit_marker == Some(1)),
            "unresolved H90 controls, routing, assignments or edit marker"
        );
        // Every registered key must still resolve uniquely on the same
        // side and native row, even for read-only eligibility reporting.
        for (side, model) in BOOK
            .program(program)
            .context("unresolved H90 layout")?
            .sides()
        {
            for (i, field) in model.controls.iter().enumerate() {
                comparison::checked_control(program, &self.working, side, i, field)
                    .map_err(|e| anyhow::anyhow!("unresolved H90 working row: {e}"))?;
            }
        }
        Ok(differences)
    }

    /// Compare the accepted definition with this recorded observation.
    /// Changes are proposed as YAML only when rechecking the entire program
    /// produces zero messages and no remaining manual differences.
    pub fn manual_changes(&self, accepted: &Tone) -> Result<Value> {
        let last = Some((self, accepted));
        let plan = self.tone_update(accepted, last)?;
        ensure!(
            plan.trial.is_none() && plan.review["can_apply"] == true,
            "cannot reconcile this H90 observation"
        );
        let changes = plan.review["preserved"]
            .as_array()
            .context("missing manual H90 controls")?;
        let mut report = json!({"pending_manual_changes":changes});
        if !changes.is_empty() {
            let propose = || -> Result<String> {
                let mut next = accepted.clone();
                for item in changes {
                    let side = serde_json::from_value(item["side"].clone())?;
                    let key = item["key"]
                        .as_str()
                        .context("unknown manual H90 parameter")?;
                    next = next.revise(side, key, item["working"].clone())?;
                }
                let yaml = next.yaml()?;
                let proof = self.tone_update(&Tone::parse(yaml.as_bytes())?, last)?;
                ensure!(
                    proof.review["can_apply"] == true
                        && proof.trial.is_none()
                        && proof.review["working_edits"] == 0
                        && proof.review["preserved"] == json!([]),
                    "manual revision would change other H90 settings"
                );
                Ok(yaml)
            };
            report["manual_revision"] = crate::source::manual_proposal(propose());
        }
        Ok(report)
    }

    /// Bind the operator approval to the currently reversible controls for
    /// this program. Older approvals must never inherit newly added inputs.
    pub fn tone_start(&self, tone: &Tone) -> Result<Value> {
        let mut review = self.tone_update(tone, None)?.review;
        if review["can_apply"] == true {
            let program = parse_native(&self.inventory.entries[&self.slot].raw)?;
            let mut controls = BTreeMap::new();
            for (side, model) in BOOK
                .program(&program)
                .context("unresolved H90 layout")?
                .sides()
            {
                for (index, field) in model.controls.iter().enumerate() {
                    let Some(input) = model.working_input(side, index) else {
                        continue;
                    };
                    let (row, _, _) =
                        comparison::checked_control(&program, &self.working, side, index, field)
                            .map_err(|e| anyhow::anyhow!("unresolved H90 control: {e}"))?;
                    if self.input_status(input, row, &program).is_ok() {
                        controls.insert(format!("{side}.{}", field.name), input.bounds());
                    }
                }
            }
            review["session_scope"] = json!({"working_only":true,"whole_numbers":controls,
                "multiple_controls":true,"saves":false,"imports":false,"selections":false});
            review["start_id"] = digest(&serde_json::to_vec(&review)?).into();
        }
        Ok(review)
    }

    pub fn tone_update(&self, tone: &Tone, last: Option<(&Self, &Tone)>) -> Result<ToneUpdate<'_>> {
        let entry = &self.inventory.entries[&self.slot];
        let saved = Definition::read(&entry.raw)?;
        let program = parse_native(&entry.raw)?;
        let differences = self.checked_differences(&program)?;
        let prior = if let Some((previous, definition)) = last {
            previous.same_target(self)?;
            definition.requests(&saved)?
        } else {
            Vec::new()
        };
        use crate::h90::tone::Delta;
        let mut delta = Delta::default();
        let wanted = tone.requests(&saved)?;
        for diff in differences {
            if !wanted
                .iter()
                .any(|k| k.side == diff.side && k.model.controls[k.index].key == diff.key)
            {
                delta
                    .preserved
                    .push(json!({"side":diff.side,"key":diff.key,"working":diff.working}));
            }
        }
        for knob in &wanted {
            let side = knob.side;
            let field = &knob.model.controls[knob.index];
            let actual = |obs: &Self| {
                comparison::checked_control(&program, &obs.working, side, knob.index, field)
                    .map(|(r, _, v)| (r.address, v))
                    .map_err(|e| anyhow::anyhow!("unresolved working field: {e}"))
            };
            let (address, current) = actual(self)?;
            let previous = prior
                .iter()
                .find(|k| k.side == side && k.index == knob.index)
                .map(|k| k.requested as f32);
            let baseline = match last {
                Some((obs, _)) => actual(obs)?.1,
                None => knob.base,
            };
            delta.consider(knob, current, baseline, previous, |entry| {
                let Some(row) = self.working.controls.iter().find(|r| r.address == address) else {
                    return Some("missing_working_row");
                };
                self.input_status(entry, row, &program).err()
            });
        }
        let Delta {
            edits,
            blockers,
            pending,
            preserved,
        } = delta;
        let source = digest(&serde_json::to_vec(tone)?);
        let trial = if blockers.is_empty() && !pending.is_empty() {
            Some(self.control_trial(&saved, &pending, &source)?)
        } else {
            None
        };
        let mut review = json!({"format":"rigzen.h90.update","version":1,"slot":self.slot,
            "edit_marker":self.working.edit_marker,"definition_id":source,
            "can_apply":blockers.is_empty(),"blockers":blockers,"changes":edits,
            "working_edits":if trial.is_some(){pending.len()}else{0},"preserved":preserved,
            "imports":0,"selections":0,"saves":0,"yaml":tone.yaml()?});
        if let Some(t) = &trial {
            review["edit_id"] = t.review()["edit_id"].clone();
        }
        if blockers.is_empty() {
            let previous = last.map(|(obs, doc)| (&obs.working_body, doc));
            review["preview_id"] = digest(&serde_json::to_vec(&(
                &review,
                &self.inventory.manifest,
                &self.working_body,
                &self.list_body,
                previous,
            ))?)
            .into();
        }
        Ok(ToneUpdate { review, trial })
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::mix_sample;
    use super::*;
    use crate::h90::tone::WORKING;

    fn request(controls: &str) -> Result<Tone> {
        Tone::parse(WORKING.replace("Mix: 24", controls).as_bytes())
    }

    #[test]
    fn an_unrelated_blocker_never_sends_the_supported_subset() -> Result<()> {
        let obs = mix_sample(None, None)?;
        let t = request("Mix: 21, Decay: 3.125")?;
        let update = obs.tone_update(&t, None)?;
        assert_eq!(
            update.review()["blockers"][0]["reason"],
            "unsupported_working_control"
        );
        assert_eq!(update.review()["working_edits"], 0);
        assert!(update.approved("").is_err());
        assert!(
            obs.tone_update(&Tone::parse(EXAMPLE.as_bytes())?, None)
                .is_err()
        );
        Ok(())
    }
    use crate::h90::tone::EXAMPLE;
    #[test]
    fn plan_repeated_revisions_against_observed_values_and_keep_manual_changes() -> Result<()> {
        let before = mix_sample(None, None)?;
        let first = request("Mix: 27")?;
        let next = mix_sample(Some(1), Some(27.))?;
        let update = before.tone_update(&first, None)?;
        let key = update.review()["preview_id"].as_str().unwrap().to_owned();
        let trial = update.approved(&key)?.unwrap();
        trial.verify(
            &next,
            &crate::h90::builder::mix_events(&before.working.id, before.slot, 27),
        )?;
        let last = Some((&next, &first));
        let repeat = next.tone_update(&first, last)?;
        assert_eq!(repeat.review()["working_edits"], 0);
        let second = request("mmix: 9")?;
        let proposed = next.tone_update(&second, last)?;
        assert_eq!(proposed.review()["changes"][0]["from"], 27.);
        assert!(proposed.approved(&key).is_err());
        let manual = mix_sample(Some(1), Some(32.))?;
        let keep = manual.tone_update(&first, last)?;
        assert_eq!(keep.review()["preserved"][0]["working"], 32.);
        assert_eq!(keep.review()["working_edits"], 0);
        let conflict = manual.tone_update(&second, last)?;
        assert_eq!(
            conflict.review()["blockers"][0]["reason"],
            "manual_conflict"
        );
        assert!(conflict.approved(&key).is_err());
        let adopt = request("Mix: 32")?;
        let suggestion = manual.manual_changes(&first)?;
        let yaml = suggestion["manual_revision"]["yaml"]
            .as_str()
            .context("missing proposal")?;
        assert!(Tone::parse(yaml.as_bytes())? == adopt);
        assert_eq!(
            manual.tone_update(&adopt, last)?.review()["working_edits"],
            0
        );
        assert_eq!(
            manual
                .tone_update(&second, Some((&manual, &adopt)))?
                .review()["working_edits"],
            1
        );
        Ok(())
    }
}
