//! Shared working-property projection. Operator trials are a separate,
//! tightly bounded subset. The source planner stays entirely offline.
#[path = "mix.rs"]
mod mix;
use super::*;
use crate::h90::{
    models::BOOK,
    source::{
        Definition,
        variation::{Changes, Knob},
    },
    sysex::{Control, WORKING_VALUE},
};
pub use mix::{ParameterTrial, ParameterWrite};

/// Borrow the entire checked model. A proposal owns at most one different
/// scalar. All other properties and the inventory remain immutable.
struct Projection<'a> {
    row: &'a Control,
    status: &'static str,
    value: Option<Value>,
    differences: &'a [comparison::Difference],
}

impl WorkingObservation {
    fn project<'a>(&'a self, source: &Definition, request: &Knob) -> Result<Projection<'a>> {
        let Comparison::Controls {
            differences,
            unresolved,
            performance,
            ..
        } = &self.against_saved
        else {
            anyhow::bail!("unresolved H90 working identity or effect layout");
        };
        ensure!(
            unresolved.is_empty() && performance.supported_fields_match,
            "H90 working controls, routing or assignments differ or are unresolved"
        );
        let w = &self.working;
        let slot = self.slot;
        ensure!(
            self.inventory.working == Some(slot)
                && w.slot == u32::from(slot)
                && self.inventory.entries.len() == 99,
            "inconsistent H90 selection or saved inventory"
        );
        let entry = &self.inventory.entries[&slot];
        let active = parse_native(&entry.raw)?;
        ensure!(
            active.id.as_ref() == Some(&w.id)
                && active.name == w.name
                && active.preset_ids == w.preset_ids
                && active.preset_labels == w.preset_labels,
            "H90 program or side identity changed"
        );
        ensure!(
            BOOK.program(&active).is_some_and(|s| s
                .sides()
                .any(|(side, m)| side == request.side && m.code == request.model.code)),
            "selected H90 algorithm differs from the source"
        );
        source.check_working_base(&Definition::read(&entry.raw)?, differences)?;
        let field = &request.model.controls[request.index];
        let (row, _, working) =
            comparison::checked_control(&active, w, request.side, request.index, field)
                .map_err(|reason| anyhow::anyhow!("unresolved H90 target: {reason}"))?;
        ensure!(
            !row.object.is_empty()
                && row.has_mapping == w.tables.mappings.contains_key(&row.address),
            "inconsistent H90 parameter or assignment"
        );
        let desired = request.requested as f32;
        let (status, value) = if working == desired {
            ("unchanged", None)
        } else if request.base == desired {
            ("manual_change_preserved", None)
        } else if request.base != working {
            ("conflict", None)
        } else {
            let value = if field.working_switch.is_some() {
                ensure!(
                    row.value.is_i64() && matches!(desired, 0. | 1.),
                    "unsupported integer projection"
                );
                json!(desired as i32)
            } else {
                ensure!(
                    row.value.is_f64() && desired.is_finite(),
                    "unsupported H90 value type"
                );
                json!(desired)
            };
            ("offline_candidate", Some(value))
        };
        Ok(Projection {
            row,
            status,
            value,
            differences,
        })
    }
}

impl Definition {
    pub(crate) fn parameter_preview(
        &self,
        change: &Changes,
        observation: Option<&WorkingObservation>,
    ) -> Result<Option<Value>> {
        let Some(knob) = change.single(self)? else {
            return Ok(None);
        };
        let mut result = json!({"format":"rigzen.h90.parameter","version":1,
            "intent":knob.describe(),"status":"working_observation_required",
            "offline_only":true,"hardware_verified":false,"device_write_allowed":false,
            "write_address_verified":false,"wire_value_verified":false,"device_access":false,
            "program_imports":0,"saves":0,"device_messages":0});
        if let Some(t) = &knob.model.working_mix_trial
            && knob.model.name == "Room"
            && knob.side == t.side
            && knob.model.controls[knob.index].key == t.control
        {
            result["working_mix_trial"] = json!({"command":"h90-edit",
             "whole_percent":t.whole_percent,"verified_percent":t.verified_percent,"requires_exact_working_and_saved_values":true,
             "requested_value_supported":BOOK.working_mix(knob.requested),"persistence_verified":false});
        }
        if let Some(obs) = observation {
            let p = obs.project(self, &knob)?;
            let row = p.row;
            result["status"] = p.status.into();
            result["readback"] = json!({"slot":obs.slot, "address":row.address,
                "property":WORKING_VALUE,"kind":if row.value.is_f64(){"float32"}else{"int32"},
                "value":row.value,"has_mapping":row.has_mapping,"edit_marker":obs.working.edit_marker,
                "source":"archived_working_reply","firmware_profile_checked":obs.inventory.profile.is_some()});
            result["working_differences_from_saved"] = json!(p.differences);
            result["saved_programs_checked"] = obs.inventory.entries.len().into();
            // This is deliberately a logical property change, in the read
            // model's units. Do not present a transport tuple to callers.
            result["changes"] = json!(
                p.value
                    .map(|value| json!({"property":"value","from":row.value,"to":value}))
                    .into_iter()
                    .collect::<Vec<_>>()
            );
            result["mapping_changes"] = json!([]);
        }
        Ok(Some(result))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::sample;
    use super::*;
    use crate::source::{Session, Source};

    const CHANGE: &str = r#"format: rigzen.variation
version: 1
h90:
  a:
    algorithm: Room
    controls:
      "Mix (%) [mmix]": 32.25
"#;

    fn session(obs: &WorkingObservation) -> Result<Session> {
        let original = Source::draft(
            None,
            Some(&obs.inventory.entries[&obs.slot].raw),
            None,
            None,
            None,
        )?;
        Source::from_yaml(original.yaml()?.as_bytes())?.session(false)
    }

    fn request(db: &Definition) -> Result<Knob> {
        let c: Changes = serde_json::from_value(
            json!({"a":{"algorithm":"Room","controls":{"Mix (%) [mmix]":32.25}}}),
        )?;
        c.single(db)?.context("expected one knob")
    }

    #[test]
    fn one_room_mix_projection_matches_an_independent_working_model() -> Result<()> {
        let before = sample(None, None)?;
        let after = sample(Some(1), Some(32.25))?;
        let saved = Definition::read(&before.inventory.entries[&before.slot].raw)?;
        let proposed = before.project(&saved, &request(&saved)?)?;
        let mut model = before.working.controls.clone();
        let row = model
            .iter_mut()
            .find(|c| c.address == proposed.row.address)
            .unwrap();
        assert_eq!(row.key.as_deref(), Some("mmix"));
        assert_eq!(row.midi_cc.as_ref().map(|m| m.number), Some(0));
        assert_eq!(proposed.value, Some(json!(32.25)));
        row.value = proposed.value.unwrap();
        row.display = Some("32".into());
        assert!(model == after.working.controls);
        assert_eq!(before.working.id, after.working.id);
        assert_eq!(before.working.preset_ids, after.working.preset_ids);
        assert_eq!(
            before.working.tables.mappings,
            after.working.tables.mappings
        );
        assert_eq!(before.inventory.entries.len(), 99);
        assert!(before.inventory.entries == after.inventory.entries);

        let base = session(&before)?;
        assert_eq!(
            base.capabilities(true)?["h90_parameter_preview"]["archive_bound"],
            false
        );
        let regular = base.preview_variation(CHANGE.as_bytes())?;
        assert_eq!(
            regular["h90_parameter"]["status"],
            "working_observation_required"
        );
        assert!(regular["h90_parameter"].get("readback").is_none());
        let with = base.with_h90_working(before)?;
        assert_eq!(with.info()["h90_parameter_preview"]["archive_bound"], true);
        let plan = with.preview_variation(CHANGE.as_bytes())?;
        assert_eq!(plan["status"], "offline_candidate");
        assert_eq!(plan["intent"]["side"], "A");
        assert_eq!(plan["intent"]["algorithm"], "Room");
        assert_eq!(
            plan["working_mix_trial"]["requested_value_supported"],
            false
        );
        assert_eq!(
            plan["working_mix_trial"]["verified_percent"],
            json!([14, 15])
        );
        assert_eq!(plan["intent"]["requested_f32"], 32.25);
        assert_eq!(plan["readback"]["address"], json!([0, 6, 0]));
        assert_eq!(plan["readback"]["kind"], "float32");
        assert_eq!(plan["readback"]["property"], 0);
        assert_eq!(
            plan["changes"],
            json!([{"property":"value","from":24.0,"to":32.25}])
        );
        assert_eq!(plan["mapping_changes"], json!([]));
        for k in [
            "device_write_allowed",
            "hardware_verified",
            "candidate_rebuilt",
            "write_address_verified",
            "wire_value_verified",
        ] {
            assert_eq!(plan[k], false);
        }
        for k in ["device_messages", "saves", "program_imports"] {
            assert_eq!(plan[k], 0);
        }
        let json=br#"{"version":1,"format":"rigzen.variation","h90":{"a":{"algorithm":"Room","controls":{"Decay (s) [dcay]":2.25}}}}"#;
        let decay = with.preview_variation(json)?;
        assert_eq!(decay["readback"]["address"], json!([0, 6, 1]));
        assert_eq!(decay["readback"]["property"], 0);
        assert_eq!(decay["changes"][0]["to"], 2.25);

        let again = session(&after)?.with_h90_working(after)?;
        let same = again.preview_variation(CHANGE.as_bytes())?;
        assert_eq!(same["status"], "unchanged");
        assert_eq!(same["changes"], json!([]));
        Ok(())
    }

    #[test]
    fn preserve_manual_edits_reject_collisions_and_unresolved_rows() -> Result<()> {
        let obs = sample(Some(1), Some(17.25))?;
        let base = session(&obs)?;
        let edited_yaml = base.variation_yaml(CHANGE.replace("32.25", "17.25").as_bytes())?;
        let with = base.with_h90_working(obs)?;
        let conflict = with.preview_variation(CHANGE.as_bytes())?;
        assert_eq!(conflict["status"], "conflict");
        assert_eq!(conflict["changes"], json!([]));
        let unchanged = with.preview_variation(CHANGE.replace("32.25", "24").as_bytes())?;
        assert_eq!(unchanged["status"], "manual_change_preserved");
        assert_eq!(unchanged["changes"], json!([]));
        let other = with.preview_variation(
            CHANGE
                .replace("Mix (%) [mmix]", "Decay (s) [dcay]")
                .as_bytes(),
        )?;
        assert_eq!(other["changes"].as_array().unwrap().len(), 1);
        assert_eq!(other["working_differences_from_saved"][0]["key"], "mmix");
        let adopted = Source::from_yaml(edited_yaml.as_bytes())?
            .session(false)?
            .with_h90_working(sample(Some(1), Some(17.25))?)?;
        let plan = adopted.preview_variation(CHANGE.as_bytes())?;
        assert_eq!(plan["changes"][0]["from"], 17.25);
        for bad in [
            CHANGE.replace("Room", "Spring"),
            CHANGE.replace("  a:", "  b:"),
            CHANGE.replace("32.25", "101"),
            CHANGE.replace("32.25", "true"),
            CHANGE.replace("h90:", "manual_h90:"),
            CHANGE.replace("h90:", "base_sha256: wrong\nh90:"),
            CHANGE.replace("h90:", "h90:\n  name: Other"),
            CHANGE.replace("h90:", "h90:\n  performance: {A.mmix.midi_cc: {cc: 21}}"),
            CHANGE.replace("32.25", "32.25\n      \"Decay (s) [dcay]\": 1"),
            CHANGE.replace("32.25", "32.25\n      address: 2"),
        ] {
            assert!(with.preview_variation(bad.as_bytes()).is_err(), "{bad}");
        }
        let mut obs = sample(None, None)?;
        let mut source = Definition::read(&obs.inventory.entries[&obs.slot].raw)?;
        let k = request(&source)?;
        source.name = "Another program".into();
        assert!(obs.project(&source, &k).is_err());
        let source = Definition::read(&obs.inventory.entries[&obs.slot].raw)?;
        let i = obs
            .working
            .controls
            .iter()
            .position(|c| c.key.as_deref() == Some("mmix"))
            .unwrap();
        let row = obs.working.controls[i].clone();
        obs.working.controls.push(row.clone());
        assert!(obs.project(&source, &k).is_err());
        obs.working.controls.pop();
        obs.working.controls[i].address[2] = 4;
        assert!(obs.project(&source, &k).is_err());
        obs.working.controls[i] = row.clone();
        obs.working.controls[i].value = json!("32.25");
        assert!(obs.project(&source, &k).is_err());
        obs.working.controls[i] = row;
        obs.working.tables.mappings.clear();
        assert!(obs.project(&source, &k).is_err());
        Ok(())
    }
}
