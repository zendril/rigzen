//! An empty, isolated QC receiver. It accepts complete sources only. The
//! receiver label scopes a simulation and is never looked up as a device.
use super::*;
use crate::{firmware, qc::source::install::Setlist};

#[derive(Default)]
struct Receiver {
    setlist: Option<Setlist>,
}

impl Receiver {
    // One reserved simulation slot. Read the receiver on every invocation.
    // A different sound at this position is a conflict, never an overwrite.
    fn apply(&mut self, d: &qc::source::Definition, expected: &[u8]) -> Result<Value> {
        if let Some(setlist) = &mut self.setlist {
            ensure!(
                setlist.recall(0)? == expected,
                "replacement QC position has different content"
            );
            return Ok(json!({"configuration_operations":0,"creates":0,"recall_matches":true}));
        }
        let mut setlist = Setlist::default();
        let product = setlist.install(0, d)?;
        let recalled = setlist.recall(0)?;
        ensure!(
            recalled == expected
                && product.bytes == recalled
                && qc::source::Definition::read(&recalled)?.encode()? == expected,
            "replacement QC did not independently reconstruct the complete grid"
        );
        self.setlist = Some(setlist);
        Ok(json!({
            "configuration_operations":product.review["total"],"creates":1,
            "recall_matches":true,"scene_values":product.review["scene_parameter_values"],
            "scene_bypasses":product.review["scene_bypass_values"],
            "protected_native_values":product.review["protected_native_values"],
            "routes":product.review["routes"]
        }))
    }
}

/// Rebuild from an accepted H90 program with no historical examples.
pub fn rehearse_h90(source: &[u8], receiver: &str) -> Result<Value> {
    ensure!(
        !receiver.trim().is_empty()
            && receiver.len() <= 128
            && !receiver.chars().any(char::is_control),
        "use a short synthetic receiver label"
    );
    let sound = SoundDefinition::parse("rehearsal", source)?;
    let Configuration::H90Program(program) = &sound.configuration else {
        anyhow::bail!("resolve a complete H90 program first");
    };
    let binding = fingerprint(
        "h90-replacement-simulation",
        &(receiver, crate::firmware::H90, &sound.revision),
    )?;
    let mut report = program.rehearse(receiver, &binding)?;
    report["binding_id"] = binding.into();
    report["revision"] = json!(sound.revision);
    report["h90_sha256"] = json!(sound.reconstruction.native_sha256["h90"]);
    Ok(report)
}

/// Rebuild the accepted QC sound with no session, inventory, authorization
/// or source device identity. An optional placement is a comparison input,
/// never an ingredient of the sound or evidence about a physical device.
pub fn rehearse_qc(
    source: &[u8],
    receiver: &str,
    coros: Option<&str>,
    placement: Option<&[u8]>,
) -> Result<Value> {
    ensure!(
        !receiver.trim().is_empty()
            && receiver.len() <= 128
            && !receiver.chars().any(char::is_control),
        "use a short synthetic receiver label"
    );
    let sound = SoundDefinition::parse("rehearsal", source)?;
    ensure!(
        sound.target == Target::Qc && sound.reconstruction.status == Status::Portable,
        "use an independently reconstructable QC-only rig"
    );
    let Configuration::Resolved(config) = &sound.configuration else {
        anyhow::bail!("resolve the QC overrides first")
    };
    let definition = config.qc.as_ref().context("expected a QC definition")?;
    let expected = definition.encode()?;
    let hash = digest(&expected);
    ensure!(
        sound.reconstruction.native_sha256["qc"] == hash,
        "QC source changed during compilation"
    );

    let firmware = coros.unwrap_or(firmware::COROS);
    ensure!(
        firmware == firmware::COROS,
        "unreviewed CorOS profile. Recheck target controls and insertion defaults before reconstruction"
    );
    firmware::check_qc_tags(&serde_json::to_value(&definition.firmware)?)?;
    let comparison = placement
        .map(|bytes| {
            source::Source::parse(source)?
                .session(false)?
                .compare_defaults([Ok(bytes.to_vec())])
        })
        .transpose()?;
    let binding = fingerprint(
        "qc-replacement-simulation",
        &(
            receiver,
            firmware,
            &sound.revision,
            comparison.as_ref().map(|c| &c["template_sha256"]),
        ),
    )?;
    let mut target = Receiver::default();
    let first = target.apply(definition, &expected)?;
    let repeated = target.apply(definition, &expected)?;
    Ok(json!({
        "format":"rigzen.tone.replacement","version":1,"mode":"simulation",
        "revision":sound.revision,"binding_id":binding,"coros":firmware,
        "qc_sha256":hash,"first":first,"repeat":repeated,
        "defaults_comparison":comparison,"deployment_blockers":sound.reconstruction.deployment_blockers,
        "device_access":false,"device_writes":0,"device_write_allowed":false,
        "saved_on_device":false,"hardware_ready":false,"audio_verified":false
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacement_uses_only_accepted_yaml_and_fresh_receiver_state() -> Result<()> {
        let (yaml, observed) = {
            let mut qc = tone::Simulation::default();
            let tone = tone::Tone::parse(tone::example()?.as_bytes())?;
            qc.apply(&tone, None)?;
            let mut doc = serde_json::to_value(&tone)?;
            doc["blocks"]["R1C2"]["controls"]["GAIN"] = json!(4.1);
            let edited = tone::Tone::parse(&serde_json::to_vec(&doc)?)?;
            let applied = qc.apply(&edited, None)?;
            assert!(qc.resolve_sound(&tone.id()?).is_err());
            let result = qc.resolve_sound(&edited.id()?)?;
            (
                result.yaml.context("expected complete QC YAML")?,
                applied["working_sha256"].clone(),
            )
        };
        let apply = |name| rehearse_qc(yaml.as_bytes(), name, None, None);
        let first = apply("original")?;
        let other = apply("replacement")?;
        assert_ne!(first["binding_id"], other["binding_id"]);
        assert_eq!(first["revision"], other["revision"]);
        assert_eq!(other["qc_sha256"], observed);
        assert!(other["first"]["configuration_operations"].as_u64().unwrap() > 0);
        assert_eq!(other["repeat"]["configuration_operations"], 0);
        assert_eq!(other["repeat"]["creates"], 0);
        assert!(rehearse_qc(yaml.as_bytes(), "new", Some("0.0.0"), None).is_err());
        assert!(rehearse_qc(tone::example()?.as_bytes(), "new", None, None).is_err());
        let mut d = source::Source::parse(yaml.as_bytes())?
            .into_sound()?
            .configuration
            .qc
            .unwrap();
        let mut target = Receiver::default();
        target.apply(&d, &d.encode()?)?;
        let original = d.name.clone();
        d.name = "Different".into();
        assert!(target.apply(&d, &d.encode()?).is_err());
        d.name = original;
        assert_eq!(target.apply(&d, &d.encode()?)?["creates"], 0);
        Ok(())
    }
}
