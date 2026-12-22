//! Synthetic acceptance cases. An offline recall is never a hardware result.
use super::*;
use crate::{
    source,
    tone::{self, Simulation, Tone},
};

#[test]
fn conversation_survives_restart_and_requires_separate_manual_adoption_and_save() -> Result<()> {
    let mut grid = Simulation::default();
    let mut tone = Tone::parse(tone::example()?.as_bytes())?;
    let initial = SoundDefinition::parse("clean", tone.yaml()?.as_bytes())?;
    assert_eq!(initial.reconstruction().status, Status::RequiresReference);
    assert_eq!(grid.apply(&tone, None)?["insertions"], 4);
    grid.simulate_turn("R1C2", "BASS", None, json!(6.25))?;
    let conflict = tone.revise("R1C2", "BASS", None, json!(2))?;
    let before = grid.snapshot()?;
    assert_eq!(grid.preview(&conflict)?["can_apply"], false);
    assert!(grid.apply(&conflict, None).is_err());
    assert_eq!(grid.snapshot()?, before);

    for (at, key, value) in [
        ("R1C2", "GAIN", 4.1),
        ("R1C2", "TREBLE", 4.5),
        ("R1C5", "MIX (%)", 18.0),
    ] {
        tone = tone.revise(at, key, None, json!(value))?;
        let plan = grid.preview(&tone)?;
        assert_eq!(plan["insertions"], 0);
        assert_eq!(plan["request_count"], 1);
        let change = grid.apply(&tone, plan["preview_id"].as_str())?;
        assert_eq!(change["pending_manual_changes"][0]["control"], "R1C2.BASS");
        grid = Simulation::restore(&grid.snapshot()?)?;
    }
    assert!(grid.save(&tone).is_err());
    let state = grid.status()?;
    let accepted = Tone::parse(
        state["manual_revision"]["yaml"]
            .as_str()
            .unwrap()
            .as_bytes(),
    )?;
    let final_sound = SoundDefinition::parse("clean", &serde_json::to_vec(&accepted)?)?;
    assert_eq!(initial.logical_id(), final_sound.logical_id());
    assert_ne!(initial.revision(), final_sound.revision());
    for _ in 0..2 {
        let applied = grid.apply(&accepted, None)?;
        assert_eq!(applied["request_count"], 0);
        assert_eq!(applied["working_sha256"], state["working_sha256"]);
        assert_eq!(applied["saved"], false);
    }
    let saved = grid.save(&accepted)?;
    assert_eq!(saved["simulated_recall_matches"], true);
    assert_eq!(saved["saved_on_device"], false);
    let mut restarted = Simulation::restore(&grid.snapshot()?)?;
    assert!(restarted.save(&accepted).is_err());
    // A closed simulator checkpoint cannot attest or reopen a physical preset.
    assert!(restarted.preview(&accepted).is_err());
    Ok(())
}

#[test]
fn both_replacement_targets_rebuild_from_the_definition_alone() -> Result<()> {
    let yaml = source::example_yaml()?;
    let original = source::Source::parse(yaml.as_bytes())?;
    let built = original.build()?;
    let json = original.json()?;
    drop(original);
    let restart = SoundDefinition::parse("split", &json)?;
    let rebuilt = restart.rebuild()?;
    let report = restart.reconstruction();
    for (role, file) in [
        ("qc", "qc-offline.pb"),
        ("h90", "h90-offline.pgm90"),
        ("manual_h90", "manual-h90-offline.pgm90"),
    ] {
        assert_eq!(rebuilt.files[file], built.files[file]);
        assert_eq!(
            report.native_sha256[role],
            crate::digest(&built.files[file])
        );
    }
    assert!(
        report
            .deployment_blockers
            .iter()
            .any(|r| r == "qc.stomp_creation_unsupported")
    );
    assert!(
        report
            .deployment_blockers
            .iter()
            .any(|r| r == "manual_h90.unsupported_h90_creation_layout_or_routing")
    );
    assert!(!report.hardware_ready);
    assert!(!report.device_write_allowed);
    Ok(())
}
