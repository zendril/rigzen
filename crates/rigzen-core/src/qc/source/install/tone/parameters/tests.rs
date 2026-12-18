use super::*;
use crate::qc::{catalog::Range, source::repository::tests::example_for};

const TIME: &str = "DELAY TIME L (ms)";
const LEVEL: &str = "LEVEL (dB)";
const BASE: &[u8] = br#"format: rigzen.tone
version: 1
name: Chime
blocks:
  R1C2: {id: 6012, controls: {"DELAY TIME L (ms)": 300}}
  R1C6: {id: 16005, controls: {"LEVEL (dB)": {A: -2, B: -4}}}
lanes:
  R1.output: {"VOLUME (dB)": -6}
"#;

#[test]
fn scope_and_target_declarations_are_independent_of_authorization() -> Result<()> {
    let t = Tone::parse(BASE)?;
    let catalog = example_for(&simulation::placement(&t)?.encode()?, "abc", false);
    // The generic synthetic catalog omits the polarity switch's named
    // labels. Its model must block the whole request, even on a level edit.
    let rejected = discover(Some(16005), Some(&catalog))?;
    let gain = &rejected["models"][0];
    assert_eq!(gain["target_conflict"], "param[2].switch_layout");
    assert_eq!(gain["controls"][2]["catalog_conflict"], "switch_layout");
    assert_eq!(
        gain["controls"][0]["access"]["tone_session"],
        "blocked_by_catalog"
    );
    assert!(t.check_against(Some(&catalog)).is_err());
    let mut valid = serde_json::to_value(&t)?;
    valid["blocks"].as_object_mut().unwrap().remove("R1C6");
    let checked = Tone::parse(&serde_json::to_vec(&valid)?)?.check_against(Some(&catalog))?;
    assert_eq!(checked["target_catalog"]["status"], "checked_declarations");
    assert_eq!(checked["target_catalog"]["licenses_confirmed"], false);
    assert_eq!(
        checked["target_catalog"]["limits"]["point_tables_verified"],
        false
    );
    let info = discover(Some(6012), Some(&catalog))?;
    let controls = &info["models"][0]["controls"];
    assert_eq!(info["device_write_allowed"], false);
    assert_eq!(controls[1]["access"]["author"], "boolean");
    assert_eq!(controls[2]["access"]["author"], Value::Null);
    assert_eq!(controls[2]["catalog_default_value"], "1/64T");
    assert_eq!(controls[2]["access"]["tone_session"], "unsupported");
    assert_eq!(controls[3]["key"], TIME);
    assert_eq!(controls[3]["access"]["author"], "number");
    assert_eq!(
        controls[3]["access"]["tone_session"],
        "requires_session_checks"
    );
    assert_eq!(controls[3]["catalog_default_status"], "missing");
    assert_eq!(controls[3]["requires"]["control"], "SYNC L");
    assert_eq!(controls[3]["scenes"], false);
    let output = discover(Some(23000), Some(&catalog))?;
    assert_eq!(
        output["models"][0]["controls"][0]["catalog_resolved_constants"],
        json!({"min":-40.,"max":12.})
    );
    let missing = discover(Some(1139), Some(&catalog))?;
    let absent = &missing["models"][0];
    assert_eq!(absent["target_conflict"], "missing");
    assert_eq!(
        absent["controls"][0]["catalog_default_status"],
        "unavailable"
    );
    assert_eq!(
        absent["controls"][0]["access"]["tone_session"],
        "blocked_by_catalog"
    );
    let absent = Tone::parse(EXAMPLE.as_bytes())?;
    assert!(absent.check_against(Some(&catalog)).is_err());
    Ok(())
}

#[test]
fn numeric_step_validation_precedes_encoding_and_preserves_off_step_readback() {
    let range = Range {
        name: "LEVEL",
        unit: "dB",
        min: -12.,
        max: 12.,
        skew: 1.,
        step_size: Some(0.5),
        linear_points: Some(&[[-12., 0.], [0., 0.25], [12., 1.]]),
    };
    for invalid in [json!("-6"), json!(true), json!(-6.125), json!(-12.01)] {
        assert!(validate_number("R1C1", LEVEL, range, &invalid).is_err());
    }
    assert!(validate_number("R1C1", LEVEL, range, &json!(-6)).is_ok());
    let raw = 0.1234567_f32;
    let display = range.display(raw.into()).unwrap();
    assert_eq!(short_number(range, display), json!(display));
    assert_eq!(range.normalize(display).unwrap() as f32, raw);
}

#[test]
fn equivalent_numbers_share_plans_without_rewriting_historical_ids() -> Result<()> {
    let base = Tone::parse(BASE)?;
    let mut legacy = base.clone();
    legacy
        .0
        .blocks
        .get_mut("R1C2")
        .unwrap()
        .controls
        .insert(TIME.into(), json!(300.0));
    legacy
        .0
        .blocks
        .get_mut("R1C6")
        .unwrap()
        .controls
        .get_mut(LEVEL)
        .unwrap()["A"] = json!(-2.0);
    legacy
        .0
        .lanes
        .get_mut("R1.output")
        .unwrap()
        .insert("VOLUME (dB)".into(), json!(-6.0));
    let bytes = serde_json::to_vec(&legacy.checkpoint()?)?;
    let parsed = Tone::parse(&bytes)?;
    assert_eq!(base.id()?, parsed.id()?);
    assert_eq!(base.yaml()?, parsed.yaml()?);
    assert_ne!(base.id()?, legacy.id()?);
    let restored = Tone::from_checkpoint(&bytes)?;
    assert_eq!(restored.id()?, legacy.id()?);
    let mut sim = Simulation::default();
    assert_eq!(sim.preview(&parsed)?, sim.preview(&base)?);
    sim.apply(&base, None)?;
    let before = sim.snapshot()?;
    assert_eq!(sim.apply(&parsed, None)?["request_count"], 0);
    assert_eq!(sim.snapshot()?, before);
    Ok(())
}

#[test]
fn reentering_display_time_leaves_manual_sync_alone_but_a_new_time_conflicts() -> Result<()> {
    let rounded = Tone::parse(BASE)?;
    let original = rounded.revise("R1C2", TIME, None, json!(300.000001))?;
    let defaults = simulation::placement(&original)?;
    let mut manual = original.resolve(&defaults)?;
    assert_eq!(rounded.resolve(&defaults)?.encode()?, manual.encode()?);
    assert_ne!(original.id()?, rounded.id()?);
    assert_eq!(original.values(&manual)["R1C2"]["controls"][TIME], 300.);
    manual.rows[0].cells[1].as_mut().unwrap().model.parameters[1].values =
        States::Shared(json!(true));
    let delta = rounded.diff(Some(&original), &defaults, &manual)?;
    delta.ready()?;
    assert!(delta.steps.is_empty());
    assert_eq!(delta.goal.encode()?, manual.encode()?);
    assert!(delta.save_ready().is_err());
    let requested = rounded.revise("R1C2", TIME, None, json!(301))?.revise(
        "R1C6",
        LEVEL,
        Some('A'),
        json!(-7),
    )?;
    let conflict = requested.diff(Some(&original), &defaults, &manual)?;
    assert_eq!(
        conflict.report["conflicts"][0]["reason"],
        "required_mode_changed"
    );
    assert!(conflict.ready().is_err());
    assert!(conflict.steps.is_empty());
    Ok(())
}

#[test]
fn unrelated_scene_keeps_exact_native_precision_until_adopted() -> Result<()> {
    let base = Tone::parse(BASE)?;
    let defaults = simulation::placement(&base)?;
    let mut working = base.resolve(&defaults)?;
    // Change a different scene independently of the tone compiler.
    let raw = 0.53123456_f32;
    let mut preset = preset::Preset::decode(working.encode()?.as_slice())?;
    let edit = Operation::Value {
        at: Address::Cell { row: 0, column: 5 },
        model: 16005,
        index: 0,
        scene: Some('B'),
        value: ParamValue::from_float(raw),
    };
    assert!(checkpoint::apply(&mut preset, &edit)?);
    working = Definition::read(&preset.encode_to_vec())?;
    let revision = base.revise("R1C6", LEVEL, Some('A'), json!(-3))?;
    let changed = revision.diff(Some(&base), &defaults, &working)?;
    changed.ready()?;
    assert_eq!(changed.steps.len(), 1);
    assert_eq!(changed.report["changes"][0]["scene"], "A");
    let manual = &changed.report["pending_manual_changes"][0];
    assert_eq!(manual["control"], "R1C6.LEVEL (dB).B");
    let mut expected = preset::Preset::decode(revision.resolve(&defaults)?.encode()?.as_slice())?;
    assert!(checkpoint::apply(&mut expected, &edit)?);
    assert_eq!(changed.goal.encode()?, expected.encode_to_vec());
    let held = revision.diff(Some(&revision), &defaults, &changed.goal)?;
    assert!(held.steps.is_empty() && held.save_ready().is_err());
    let proposal = held.manual_revision(&revision, &defaults, &changed.goal)?;
    let emitted = Tone::parse(proposal.yaml()?.as_bytes())?;
    assert_eq!(
        emitted.resolve(&defaults)?.encode()?,
        expected.encode_to_vec()
    );
    emitted
        .diff(Some(&revision), &defaults, &changed.goal)?
        .save_ready()?;
    let conflict = revision
        .revise("R1C6", LEVEL, Some('B'), json!(-7))?
        .revise("R1C2", TIME, None, json!(360))?
        .diff(Some(&revision), &defaults, &changed.goal)?;
    assert!(conflict.ready().is_err());
    assert!(conflict.steps.is_empty());
    assert_eq!(
        conflict.report["conflicts"][0]["control"],
        manual["control"]
    );
    let adopted = revision
        .revise("R1C6", LEVEL, Some('B'), manual["working"].clone())?
        .diff(Some(&revision), &defaults, &changed.goal)?;
    adopted.save_ready()?;
    assert!(adopted.steps.is_empty());
    assert_eq!(adopted.goal.encode()?, expected.encode_to_vec());
    Ok(())
}
