use super::*;
use crate::source::{Source, resolve_collection};

mod workflow;

fn projection(sound: &SoundDefinition) -> Result<Value> {
    Ok(serde_json::to_value(sound)?)
}

#[test]
fn registry_tone_revision_ignores_syntax_and_labels_but_not_intent() -> Result<()> {
    let yaml = tone::example()?;
    let a = SoundDefinition::parse("clean", yaml.as_bytes())?;
    let mut doc: Value = source::change_document(yaml.as_bytes())?;
    doc["blocks"]["R1C2"]["controls"]["MASTER"] = json!(4.0);
    doc["blocks"]["R1C2"]
        .as_object_mut()
        .unwrap()
        .remove("model");
    let b = SoundDefinition::parse("clean", &serde_json::to_vec_pretty(&doc)?)?;
    assert_eq!(projection(&a)?, projection(&b)?);
    assert_eq!(a.target(), &Target::Qc);
    assert_eq!(a.reconstruction().status, Status::RequiresReference);
    assert!(
        a.reconstruction()
            .requirements
            .iter()
            .any(|r| r.path == "/blocks/R1C2")
    );
    assert!(
        a.reconstruction()
            .requirements
            .iter()
            .any(|r| r.path == "/blocks/R1C2/bypass")
    );
    assert!(
        !a.reconstruction()
            .requirements
            .iter()
            .any(|r| r.path == "/blocks/R1C2/controls/GAIN")
    );
    assert_eq!(a.inherited()["/default_scene"], "A");
    assert!(a.reconstruction().native_sha256.is_empty());
    let copy = SoundDefinition::parse("other", yaml.as_bytes())?;
    assert_ne!(copy.logical_id(), a.logical_id());
    assert_eq!(copy.revision(), a.revision());
    doc["blocks"]["R1C2"]["controls"]["MASTER"] = json!(4.0000001);
    let edit = SoundDefinition::parse("clean", &serde_json::to_vec(&doc)?)?;
    assert_ne!(a.revision(), edit.revision());
    assert!(SoundDefinition::parse(" ", yaml.as_bytes()).is_err());
    Ok(())
}

#[test]
fn required_qc_assets_and_catalog_are_independent_blockers() -> Result<()> {
    let catalog = qc::Catalog::from_target(&qc::source::repository::tests::loader_catalog())?;
    let draft = br#"format: rigzen.tone
version: 1
name: Example
blocks: {R1C6: {id: 14000, assets: [First]}}
"#;
    let inputs = || Inputs {
        qc_catalog: Some(&catalog),
        ..Inputs::default()
    };
    let a = SoundDefinition::parse_with("lead", draft, inputs())?;
    let report = a.reconstruction();
    assert_eq!(report.status, Status::RequiresAssets);
    assert!(
        report
            .requirements
            .iter()
            .any(|r| r.path == "/blocks/R1C6/assets/0" && r.reason.contains("First"))
    );
    assert!(
        report
            .requirements
            .iter()
            .any(|r| r.path == "/catalog_sha256")
    );
    let mut doc = projection(&a)?["configuration"]["settings"].take();
    let pinned = serde_json::to_vec(&doc)?;
    assert_eq!(
        Reconstruction::assess(&pinned, Inputs::default()).status,
        Status::RequiresReference
    );
    assert!(SoundDefinition::parse("lead", &pinned).is_err());
    assert_eq!(
        a.revision(),
        SoundDefinition::parse_with("lead", &pinned, inputs())?.revision()
    );
    doc["catalog_sha256"] = json!("0".repeat(64));
    assert_eq!(
        Reconstruction::assess(&serde_json::to_vec(&doc)?, inputs()).status,
        Status::Unsupported
    );
    Ok(())
}

#[test]
fn h90_program_resolves_aliases_defaults_and_performance_before_hashing() -> Result<()> {
    let yaml = h90::tone::EXAMPLE
        .replace("Mix:", "mmix:")
        .replace("routing: series\n", "");
    let sound = SoundDefinition::parse("room", yaml.as_bytes())?;
    assert_eq!(sound.target(), &Target::H90);
    assert_eq!(sound.reconstruction().status, Status::Portable);
    assert_eq!(sound.inherited()["/routing"], "series");
    assert!(!sound.inherited().contains_key("/a/controls/Mix"));
    assert!(
        sound
            .inherited()
            .keys()
            .any(|k| k.starts_with("/a/controls/"))
    );
    let json = Source::parse(yaml.as_bytes())?.json()?;
    let expanded = SoundDefinition::parse("room", &json)?;
    assert_eq!(sound.revision(), expanded.revision());
    assert_eq!(
        sound.reconstruction().native_sha256,
        expanded.reconstruction().native_sha256
    );
    assert_eq!(
        projection(&sound)?["configuration"]["settings"]["h90"]["a"]["algorithm"]["assignments"][0]
            ["control"],
        "diff"
    );
    let edited = yaml.replace("expression: [0, 1]", "expression: [1, 0]");
    assert_ne!(
        sound.revision(),
        SoundDefinition::parse("room", edited.as_bytes())?.revision()
    );
    Ok(())
}

#[test]
fn sparse_h90_and_display_drafts_cannot_imply_standalone_programs() -> Result<()> {
    let patch = SoundDefinition::parse("room", h90::tone::WORKING.as_bytes())?;
    assert_eq!(patch.name(), None);
    assert!(patch.rebuild().is_err());
    assert_eq!(patch.reconstruction().status, Status::RequiresSession);
    assert_eq!(
        patch.reconstruction().requirements[0].path,
        "/a/controls/Mix"
    );
    let draft = br#"format: rigzen.h90.draft
version: 1
name: Pair
routing: parallel
a: {algorithm: Room, controls: {Mix: 24}}
b: {algorithm: Spring}
"#;
    let sound = SoundDefinition::parse("pair", draft)?;
    assert_eq!(sound.reconstruction().status, Status::Partial);
    assert!(sound.reconstruction().native_sha256.is_empty());
    assert!(!sound.reconstruction().requirements.is_empty());
    assert!(Source::parse(draft).is_err());
    Ok(())
}

#[test]
fn native_h90_adapters_recheck_pins_without_copying_the_private_library() -> Result<()> {
    let (_, archive) = h90::install::Playlist::scene_test_samples()?;
    let library = h90::factory::Library::from_playlist(archive)?;
    let native = h90::tone::NativeLibrary::new(&library)?;
    let inputs = || Inputs {
        h90_library: Some(&native),
        ..Inputs::default()
    };
    let text = b"format: rigzen.h90.draft\nversion: 1\nname: Example\na: {algorithm: Hall, reference: 42}\n";
    let sound = SoundDefinition::parse_with("hall", text, inputs())?;
    assert_eq!(sound.reconstruction().status, Status::RequiresReference);
    let doc = projection(&sound)?;
    let mut pinned = doc["configuration"]["settings"]["program"].clone();
    assert_eq!(pinned["a"]["reference"]["program"], 42);
    assert_eq!(
        sound.revision(),
        SoundDefinition::parse_with("hall", &serde_json::to_vec(&pinned)?, inputs())?.revision()
    );
    let live = json!({"format":"rigzen.h90.live-tone","version":1,"program":pinned,
        "settings":[{"side":"A","control":"Mix","value":22.0}]});
    let override_sound =
        SoundDefinition::parse_with("hall", &serde_json::to_vec(&live)?, inputs())?;
    assert_eq!(
        override_sound.reconstruction().status,
        Status::RequiresSession
    );
    pinned["a"]["reference"]["sha256"] = json!("0".repeat(64));
    assert!(SoundDefinition::parse_with("hall", &serde_json::to_vec(&pinned)?, inputs()).is_err());
    Ok(())
}

#[test]
fn live_settings_preserve_pins_and_require_session_validation() -> Result<()> {
    let mut doc = json!({"format":"rigzen.h90.live-tone","version":1,
        "program":{"format":"rigzen.h90.draft","version":1,"mode":"program","name":"Test","routing":"series",
            "a":{"algorithm":"Room","reference":{"program":1,"side":"A","sha256":"a".repeat(64)}}},
        "settings":[{"side":"A","control":"Mix","value":24},{"side":"A","control":"Size","value":13.5}]});
    let parse = |doc: &Value| SoundDefinition::parse("live", &serde_json::to_vec(doc)?);
    let sound = parse(&doc)?;
    assert_eq!(sound.reconstruction().status, Status::RequiresSession);
    assert!(
        sound
            .reconstruction()
            .requirements
            .iter()
            .any(|r| r.path == "/program/a/reference")
    );
    assert_eq!(
        Reconstruction::assess(&serde_json::to_vec(&doc["program"])?, Inputs::default()).status,
        Status::RequiresReference
    );
    doc["settings"].as_array_mut().unwrap().reverse();
    assert_eq!(sound.revision(), parse(&doc)?.revision());
    doc["program"]["a"]["reference"]["sha256"] = json!("b".repeat(64));
    assert_ne!(sound.revision(), parse(&doc)?.revision());
    doc["settings"][1]["control"] = json!("Size");
    assert!(parse(&doc).is_err());
    Ok(())
}

#[test]
fn paired_sources_have_separate_mapping_native_and_revision_identities() -> Result<()> {
    let yaml = source::example_yaml()?;
    let json = Source::parse(yaml.as_bytes())?.json()?;
    let rig = SoundDefinition::parse("split", yaml.as_bytes())?;
    assert_eq!(rig.target(), &Target::Paired);
    assert_eq!(rig.rebuild()?.files, Source::parse(&json)?.build()?.files);
    assert_eq!(
        projection(&rig)?,
        projection(&SoundDefinition::parse("split", &json)?)?
    );
    let mut doc: Value = serde_saphyr::from_str(&yaml)?;
    doc["on_load"]["slot"] = json!(23);
    let moved = SoundDefinition::parse("split", serde_saphyr::to_string(&doc)?.as_bytes())?;
    assert_eq!(rig.logical_id(), moved.logical_id());
    assert_eq!(rig.revision(), moved.revision());
    assert_ne!(
        rig.destination().unwrap().id,
        moved.destination().unwrap().id
    );
    assert_ne!(
        rig.reconstruction().native_sha256["qc"],
        moved.reconstruction().native_sha256["qc"]
    );
    assert_eq!(
        rig.reconstruction().native_sha256["h90"],
        moved.reconstruction().native_sha256["h90"]
    );
    let mut damaged: Value = serde_json::from_slice(&json)?;
    damaged["protected_sha256"] = json!("0".repeat(64));
    assert!(SoundDefinition::parse("split", &serde_json::to_vec(&damaged)?).is_err());
    Ok(())
}

#[test]
fn collection_accepts_the_same_standalone_h90_in_both_syntaxes_only() -> Result<()> {
    let load = |name: &str, bytes: &[u8]| {
        let index = json!({"format":"rigzen.collection","version":1,"channel":6,"first_pc":0,
            "programs":[{"slot":1,"file":name}],"presets":{}});
        resolve_collection(&serde_json::to_vec(&index)?, None, |_| Ok(bytes.to_vec()))
    };
    let yaml = h90::tone::EXAMPLE.as_bytes();
    let json = serde_json::to_vec(&source::change_document::<Value>(yaml)?)?;
    assert_eq!(
        load("one.yaml", yaml)?.files,
        load("one.json", &json)?.files
    );
    assert!(load("one.yaml", &json).is_err());
    assert!(load("one.json", yaml).is_err());
    for invalid in [h90::tone::WORKING.as_bytes(), tone::EXAMPLE.as_bytes()] {
        assert!(load("one.yaml", invalid).is_err());
        let json = serde_json::to_vec(&source::change_document::<Value>(invalid)?)?;
        assert!(load("one.json", &json).is_err());
    }
    Ok(())
}

#[test]
fn ambiguous_or_unknown_intent_never_gets_a_revision() {
    for doc in [
        "format: rigzen.tone\nversion: 1\nversion: 1\n",
        "format: rigzen.h90\nversion: 4\n",
        "format: other\nversion: 1\n",
        &format!("{}extra: true\n", h90::tone::EXAMPLE),
        &format!("{}assignments: null\n", h90::tone::EXAMPLE),
    ] {
        assert!(SoundDefinition::parse("test", doc.as_bytes()).is_err());
        let report = Reconstruction::assess(doc.as_bytes(), Inputs::default());
        assert_eq!(report.status, Status::Unsupported);
        assert!(!report.requirements[0].reason.is_empty());
        assert!(!report.device_write_allowed);
    }
}
