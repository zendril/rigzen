//! Interpret the active effect's controls for discovery only. A matching
//! text format is advisory and cannot create or authorize a working edit.
use super::*;
use crate::h90::{Program, models::Model, sysex::Control};

impl WorkingObservation {
    pub(in crate::h90::install::working) fn tempo_mode(&self, bank: u32) -> Option<u32> {
        let row = self
            .working
            .controls
            .iter()
            .find(|r| r.address == [bank, 4, 4] && r.object == "alg-tempo-mode-obj")?;
        row.value.as_u64()?.try_into().ok()
    }

    pub(super) fn direct_text(
        &self,
        side: char,
        model: Option<&'static Model>,
        row: &Control,
        registered: bool,
        ready: Option<&Program>,
    ) -> Value {
        let blocked = |reason: &str| json!({"eligible_for_preview":false,"reason":reason});
        let Some(model) = model else {
            return blocked("unresolved_effect");
        };
        let Some(input) = model.working_input(side, row.address[2] as usize) else {
            return blocked("unverified_input_format");
        };
        if !registered {
            return blocked("unresolved_parameter");
        }
        let Some(program) = ready else {
            return blocked("unresolved_working_state");
        };
        if let Err(reason) = self.input_status(input, row, program) {
            return blocked(reason);
        }
        let mut info = json!({"eligible_for_preview":true,"format":"whole_number",
            "whole_numbers":input.bounds(),"hardware_readback":input.verified});
        if input.field.unit == "%" {
            info["format"] = "whole_percent".into();
            info["whole_percent"] = json!(input.bounds());
            info["verified_percent"] = json!(input.verified);
        }
        info
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::tests::mix_sample;
    use super::*;

    fn mix(obs: &WorkingObservation) -> Result<Value> {
        let data = obs.models(Some("Room"))?;
        let controls = data["current"]["sides"]["A"]["controls"]
            .as_array()
            .unwrap();
        Ok(controls
            .iter()
            .find(|v| v["tag"] == "mmix")
            .unwrap()
            .clone())
    }

    fn mix_table(obs: &WorkingObservation) -> Result<usize> {
        let b = Buffer(&obs.working_data);
        let program = b.required(b.payload(sysex::WORKING)?, 0)?;
        Ok(b.working_tables(program)?[&sysex::mix::ROW])
    }

    fn mix_property(obs: &WorkingObservation, key: i32) -> Result<usize> {
        let b = Buffer(&obs.working_data);
        b.tables(mix_table(obs)?, 3, 128)?
            .into_iter()
            .find(|p| b.uint(*p, 0).ok() == Some(key as u32))
            .context("missing synthetic control property")
    }

    #[test]
    fn disabled_widgets_and_unmarked_changes_are_ineligible() -> Result<()> {
        for obs in [mix_sample(None, Some(15.))?, mix_sample(Some(0), None)?] {
            assert_eq!(
                mix(&obs)?["direct_text"]["reason"],
                "unresolved_working_state"
            );
        }
        let mut obs = mix_sample(Some(1), Some(15.))?;
        assert_eq!(mix(&obs)?["direct_text"]["eligible_for_preview"], true);

        // Repurpose the synthetic optional default as a disabled flag.
        let prop = mix_property(&obs, -65532)?;
        let b = Buffer(&obs.working_data);
        let key = b.field_pos(prop, 0, 4)?.unwrap();
        let kind = b.field_pos(prop, 1, 1)?.unwrap();
        let value = b.field_pos(b.required(prop, 2)?, 0, 4)?.unwrap();
        obs.working_data[key..key + 4].copy_from_slice(&(-65519i32).to_le_bytes());
        obs.working_data[kind] = 3;
        obs.working_data[value..value + 4].fill(0);
        let row = mix(&obs)?;
        assert_eq!(row["declaration"]["enabled"], 0);
        assert_eq!(
            row["direct_text"]["reason"],
            "unverified_working_properties"
        );
        Ok(())
    }

    #[test]
    fn order_and_numeric_looking_displays_cannot_select_a_text_format() -> Result<()> {
        for invalid in [r#""15""#, r#""15%""#, r#""0.15""#] {
            let yaml = tone::WORKING.replace("Mix: 24", &format!("Mix: {invalid}"));
            assert!(tone::Tone::parse(yaml.as_bytes()).is_err());
        }
        let mut obs = mix_sample(Some(1), Some(14.125))?;
        obs.working.controls.reverse();
        let mix = mix(&obs)?;
        assert_eq!(mix["address"], json!([0, 6, 0]));
        assert_eq!(mix["value"], 14.125);
        assert_eq!(mix["display"], "14");
        assert_eq!(mix["normalized_knob"], 14.125 / 128.);
        assert_eq!(
            mix["direct_text"]["reason"],
            "requires_reversible_whole_percent"
        );

        let row = obs
            .working
            .controls
            .iter_mut()
            .find(|r| r.address == [0, 6, 1])
            .unwrap();
        row.display = Some("15".to_owned());
        let data = obs.models(None)?;
        let controls = data["current"]["sides"]["A"]["controls"]
            .as_array()
            .unwrap();
        let decay = controls.iter().find(|r| r["tag"] == "dcay").unwrap();
        assert!(decay["normalized_knob"].is_null());
        assert_eq!(decay["direct_text"]["reason"], "unverified_input_format");
        Ok(())
    }

    #[test]
    fn unknown_or_missing_mode_on_the_selected_side_blocks_entry() -> Result<()> {
        let mut obs = mix_sample(None, None)?;
        let mode = |bank| {
            obs.working
                .controls
                .iter()
                .position(|r| r.address == [bank, 4, 4])
                .unwrap()
        };
        let (a, b) = (mode(0), mode(1));
        obs.working.controls[b].value = json!(1);
        assert_eq!(mix(&obs)?["direct_text"]["eligible_for_preview"], true);
        obs.working.controls[a].value = json!(1);
        assert_eq!(mix(&obs)?["direct_text"]["reason"], "unverified_tempo_mode");
        obs.working.controls[a].value = json!(0);
        obs.working.controls[a].object.clear();
        assert_eq!(mix(&obs)?["direct_text"]["reason"], "unverified_tempo_mode");
        obs.inventory.profile = None;
        assert!(obs.models(None).is_err());
        Ok(())
    }

    #[test]
    fn invalid_positions_cannot_be_inferred_from_a_valid_percentage() -> Result<()> {
        let mut obs = mix_sample(None, None)?;
        let b = Buffer(&obs.working_data);
        let prop = mix_property(&obs, 1)?;
        let offset = b.field_pos(b.required(prop, 2)?, 0, 4)?.unwrap();
        for invalid in [-0.1f32, 1.1, f32::NAN] {
            obs.working_data[offset..offset + 4].copy_from_slice(&invalid.to_le_bytes());
            let row = mix(&obs)?;
            assert_eq!(row["status"], "unresolved");
            assert_eq!(row["value"], 14.);
            assert!(row["normalized_knob"].is_null());
            assert_eq!(row["direct_text"]["eligible_for_preview"], false);
        }
        Ok(())
    }

    #[test]
    fn readback_must_match_the_numeric_property_at_the_reviewed_address() -> Result<()> {
        let before = mix_sample(None, None)?;
        let request = tone::Tone::parse(tone::WORKING.replace("Mix: 24", "Mix: 15").as_bytes())?;
        let planned = before.tone_update(&request, None)?;
        let id = planned.review()["preview_id"].as_str().unwrap().to_owned();
        let trial = planned.approved(&id)?.unwrap();
        let mut after = mix_sample(Some(1), Some(15.))?;
        trial.check(&after)?;
        let rounded = mix_sample(Some(1), Some(15f32.next_up()))?;
        assert_eq!(mix(&rounded)?["display"], "15");
        assert!(trial.check(&rounded).is_err());

        // Leave the value and the display intact and move the observation
        // to a different bank, group or native parameter index.
        let row = mix_table(&after)?;
        let control = after
            .working
            .controls
            .iter()
            .position(|r| r.address == sysex::mix::ROW)
            .unwrap();
        for (index, wrong) in [(0, 1), (1, 5), (2, 31)] {
            let offset = Buffer(&after.working_data)
                .field_pos(row, index, 1)?
                .unwrap();
            let original = after.working_data[offset];
            after.working_data[offset] = wrong;
            after.working.controls[control].address[index] = wrong.into();
            assert!(trial.check(&after).is_err());
            let data = after.models(None)?;
            for side in ["A", "B"] {
                let controls = data["current"]["sides"][side]["controls"]
                    .as_array()
                    .unwrap();
                assert!(
                    controls
                        .iter()
                        .all(|r| r["direct_text"]["eligible_for_preview"] == false)
                );
            }
            after.working_data[offset] = original;
            after.working.controls[control].address = sysex::mix::ROW;
        }
        Ok(())
    }
}
