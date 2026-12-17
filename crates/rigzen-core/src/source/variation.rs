//! Bounded, path-free YAML changes for a validated startup source. Only the
//! device-specific typed editing APIs can mutate the new definition.
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Variation {
    format: String,
    version: u8,
    base_sha256: Option<String>,
    qc: Option<qc::source::variation::Changes>,
    h90: Option<h90::source::variation::Changes>,
    manual_h90: Option<h90::source::variation::Changes>,
}

impl Source {
    pub(super) fn vary(&self, bytes: &[u8]) -> Result<Self> {
        let v: Variation = author::change_document(bytes)?;
        ensure!(
            v.format == "rigzen.variation" && v.version == 1,
            "expected rigzen.variation version 1"
        );
        let base = self.build()?;
        if let Some(hash) = v.base_sha256 {
            ensure!(
                base.report["definition_sha256"] == hash,
                "variation requires a different source"
            );
        }
        if v.qc.as_ref().is_some_and(|q| q.extract_scene.is_some()) {
            ensure!(
                self.manual_h90.is_none() && v.h90.is_none() && v.manual_h90.is_none(),
                "scene extraction cannot reinterpret a manual H90 pairing or edit H90 programs"
            );
        }
        let mut q = self.qc.clone();
        let mut primary = self.h90.clone();
        let mut secondary = self.manual_h90.clone();
        if let Some(items) = v.qc {
            q.as_mut()
                .context("variation requires a QC member")?
                .vary(items)?;
        }
        if let Some(items) = v.h90 {
            primary
                .as_mut()
                .context("variation requires a primary H90 member")?
                .vary(items)?;
        }
        if let Some(items) = v.manual_h90 {
            secondary
                .as_mut()
                .context("variation requires a manual H90 member")?
                .vary(items)?;
        }
        let changed = Self::assemble(
            q,
            primary,
            secondary,
            self.pairings.as_ref().map(|p| p.on_preset_load),
            self.pairings.as_ref().and_then(|p| p.manual),
        )?;
        let rebuilt = changed.build()?;
        ensure!(
            rebuilt.files != base.files,
            "variation made no change to generated settings"
        );
        ensure!(
            rebuilt.report["pairings"] == base.report["pairings"]
                && rebuilt.report["dependencies"] == base.report["dependencies"],
            "variation affected a pairing or dependency"
        );
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = r#"format: rigzen.variation
version: 1
qc:
  name: Late set
  scenes:
    E: Lead
  blocks:
    R1C2:
      id: 46
      controls:
        GAIN: {E: 4.5}
      bypass: {A: false}
    R3C3:
      id: 1181
      controls:
        BRIGHT: {E: true}
h90:
  a:
    algorithm: Room
    controls:
      "Decay (s) [dcay]": 2.5
  performance:
    A.dcay.hot_switch: {normalized_end: 0.5}
manual_h90:
  a:
    algorithm: Room
    controls:
      "Mix (%) [mmix]": 22.0
"#;

    #[test]
    fn extract_scene_keeps_pc_zero_but_does_not_orphan_a_manual_pairing() -> Result<()> {
        let both = Source::from_yaml(example_yaml()?.as_bytes())?;
        let changes =
            b"format: rigzen.variation\nversion: 1\nqc: {name: Extract, extract_scene: C}\n";
        assert!(both.vary(changes).is_err());
        let one = Source::assemble(
            both.qc.clone(),
            both.h90.clone(),
            None,
            both.pairings.as_ref().map(|p| p.on_preset_load),
            None,
        )?;
        let base = one.build()?;
        let changed = one.vary(changes)?;
        let rebuilt = Source::from_yaml(changed.yaml()?.as_bytes())?.build()?;
        assert_eq!(rebuilt.report["pairings"], base.report["pairings"]);
        assert_eq!(
            rebuilt.files["h90-offline.pgm90"],
            base.files["h90-offline.pgm90"]
        );
        assert_eq!(changed.qc.as_ref().unwrap().midi.on_load[&0].param3, 0);
        let extra = [changes.as_slice(), b"h90: {name: Changed}\n"].concat();
        assert!(one.vary(&extra).is_err());
        let preview = one.session(false)?.preview_variation(changes)?;
        assert_eq!(
            preview["result_sha256"],
            rebuilt.report["definition_sha256"]
        );
        assert_eq!(preview["diff"]["mapping_match"], true);
        assert_eq!(preview["diff"]["candidate_contents_match"], false);
        Ok(())
    }

    #[test]
    fn sparse_variation_carries_every_unmentioned_field_and_all_seven_other_scenes() -> Result<()> {
        let base = Source::from_yaml(example_yaml()?.as_bytes())?;
        let mut expected = serde_json::to_value(&base)?;
        let changed = base.vary(EXAMPLE.as_bytes())?;
        let compiled = Source::from_yaml(changed.yaml()?.as_bytes())?;
        let actual = serde_json::to_value(&compiled)?;
        let before =
            &expected["qc"]["rows"][0]["cells"][1]["model"]["parameters"][0]["values"]["shared"];
        assert!(before.is_number());
        let mut values: BTreeMap<_, _> = ('A'..='H').map(|ch| (ch, before.clone())).collect();
        values.insert('E', json!(4.5));
        expected["qc"]["name"] = json!("Late set");
        expected["qc"]["scenes"]["E"]["label"] = json!("Lead");
        expected["qc"]["rows"][0]["cells"][1]["model"]["parameters"][0]["values"] =
            json!({"scenes":values});
        expected["qc"]["rows"][0]["cells"][1]["bypass"]["scenes"]["A"] = json!(false);
        expected["qc"]["rows"][2]["cells"][2]["model"]["parameters"][1]["values"]["scenes"]["E"] =
            json!(true);
        expected["h90"]["a"]["algorithm"]["controls"]["dcay"] = json!(2.5);
        expected["h90"]["a"]["algorithm"]["assignments"][0]["end"] = json!(0.5);
        expected["manual_h90"]["a"]["algorithm"]["controls"]["mmix"] = json!(22.0);
        expected["protected_sha256"] = actual["protected_sha256"].clone();
        assert_eq!(actual, expected);
        let preview = base.session(false)?.preview_variation(EXAMPLE.as_bytes())?;
        assert_eq!(preview["diff"]["mapping_match"], true);
        assert_eq!(preview["diff"]["candidate_contents_match"], false);
        assert_eq!(
            preview["result_sha256"],
            compiled.build()?.report["definition_sha256"]
        );
        Ok(())
    }

    #[test]
    fn stale_incompatible_unknown_or_ambiguous_variations_fail_as_a_whole() -> Result<()> {
        let base = Source::from_yaml(example_yaml()?.as_bytes())?;
        for (a, b) in [
            ("id: 46", "id: 45"),
            ("id: 46", "id: 46, extra: false"),
            ("GAIN:", "native [4]:"),
            ("GAIN:", "gain:"),
            ("E: 4.5", "E: 11"),
            ("E: 4.5", "X: 4.5"),
            ("E: 4.5", "E: 4.5, E: 8"),
            ("E: true", "E: 1"),
            ("BRIGHT: {E: true}", "BRIGHT: true"),
            ("bypass: {A: false}", "bypass: false"),
            ("R1C2:", "R4C9:"),
            ("algorithm: Room", "algorithm: Spring"),
            ("2.5", "100.0"),
            ("2.5", "null"),
            ("22.0", "101.0"),
            ("22.0", "true"),
            ("A.dcay.hot_switch", "A.diff.expression"),
            ("version: 1", "version: 1\nbase_sha256: stale"),
            ("name: Late set", "file: tone.yaml"),
            ("name: Late set", "name: &n hi"),
            ("name: Late set", "midi: {}"),
            ("version: 1", "version: 2"),
            ("normalized_end: 0.5", "normalized_end: 2"),
        ] {
            assert!(
                base.vary(EXAMPLE.replace(a, b).as_bytes()).is_err(),
                "accepted {b}"
            );
        }
        let hash = base.build()?.report["definition_sha256"].clone();
        let scoped = EXAMPLE.replace("version: 1", &format!("version: 1\nbase_sha256: {hash}"));
        let next = base.vary(scoped.as_bytes())?;
        assert!(next.vary(scoped.as_bytes()).is_err());
        assert!(next.vary(EXAMPLE.as_bytes()).is_err());
        assert!(
            base.vary(format!("{EXAMPLE}---\nother: true").as_bytes())
                .is_err()
        );
        assert!(base.vary(&vec![b' '; 128 * 1024 + 1]).is_err());
        Ok(())
    }

    #[test]
    fn assignment_domain_and_editor_agree_without_enabling_an_unreviewed_cc() -> Result<()> {
        for original in [Some(20), Some(31), None] {
            let base = Source::assemble(
                None,
                Some(h90::source::example_room(false, original)),
                None,
                None,
                None,
            )?;
            let info = base.h90.as_ref().unwrap().capabilities(true)?;
            let choices = &info["assignment_edit_domains"]["A.mmix.midi_cc"]["cc"]["choices"];
            let can_edit = original == Some(20);
            assert_eq!(
                *choices,
                if can_edit {
                    json!([20, 21])
                } else {
                    Value::Null
                }
            );
            for value in [21, 22, 128] {
                let edit = json!({"format":"rigzen.variation","version":1,"h90":{"performance":{"A.mmix.midi_cc":{"cc":value}}}});
                assert_eq!(
                    base.vary(serde_saphyr::to_string(&edit)?.as_bytes())
                        .is_ok(),
                    can_edit && value == 21
                );
            }
        }
        Ok(())
    }

    #[test]
    fn variant_maps_both_room_endpoint_copies_and_round_trips_mix_presence() -> Result<()> {
        let source = |cc| {
            Source::assemble(
                None,
                Some(h90::source::example_room(false, cc)),
                None,
                None,
                None,
            )
        };
        let apply = |s: &Source, settings: Value| -> Result<Source> {
            let doc =
                json!({"format":"rigzen.variation","version":1,"h90":{"performance":settings}});
            s.vary(serde_saphyr::to_string(&doc)?.as_bytes())
        };
        let base = source(None)?;
        let existing = base.build()?;
        let control = "A.mmix.midi_cc";
        let range = "A.diff.expression";
        let h = base.h90.as_ref().unwrap().capabilities(true)?;
        assert!(h["assignment_edit_domains"].get(range).is_none());
        let options = &h["variation_assignment_forms"];
        assert_eq!(options[range][0]["start"], json!({"min":0,"max":1}));
        assert_eq!(options[control][0]["cc"]["choices"], json!([20, 21]));
        assert_eq!(options[control].as_array().unwrap().len(), 1);
        let with = apply(&base, json!({(control):{"cc":21,"start":0.375,"end":0.25}}))?;
        let h = with.h90.as_ref().unwrap().capabilities(true)?;
        assert_eq!(
            h["variation_assignment_forms"][control][2],
            json!({"remove_cc":{"choices":[21]}})
        );
        let rebuilt = with.build()?;
        let assignments = &rebuilt.report["h90"]["assignments"];
        assert_eq!(assignments[control]["cc"], 21);
        assert_eq!(assignments[control]["raw_endpoints"], json!([0.375, 0.25]));
        assert_eq!(
            assignments[range],
            existing.report["h90"]["assignments"][range]
        );
        let revised = apply(
            &with,
            json!({(range):{"start":0.75,"end":0.125},(control):{"cc":20,"start":0.25,"end":0.5}}),
        )?;
        let again = Source::from_yaml(revised.yaml()?.as_bytes())?.build()?;
        let program = crate::h90::parse(&again.files["h90-offline.pgm90"])?;
        assert_eq!(program.algorithm_data[&'A']["diff_start_exp"], 0.75);
        assert_eq!(program.algorithm_data[&'A']["diff_end_exp"], 0.125);
        let assignments = &again.report["h90"]["assignments"];
        assert_eq!(assignments[range]["raw_endpoints"], json!([0.75, 0.125]));
        assert_eq!(
            assignments[range]["source_code"],
            existing.report["h90"]["assignments"][range]["source_code"]
        );
        assert_eq!(assignments[control]["raw_endpoints"], json!([0.25, 0.5]));
        assert_eq!(assignments[control]["cc"], 20);
        let original = apply(&with, json!({(control):{"remove_cc":21}}))?;
        assert_eq!(original.json()?, base.json()?);
        assert_eq!(original.build()?.files, existing.files);
        assert!(apply(&original, json!({(control):{"remove_cc":21}})).is_err());
        for attempted in [
            json!({(control):{"remove_cc":20}}),
            json!({(control):{"remove_cc":21,"cc":21}}),
            json!({(control):{"cc":21,"end":1}}),
            json!({(control):{"cc":22,"start":0,"end":1}}),
            json!({(range):{"start":0.2,"end":1.1}}),
            json!({(range):{"start":0.2,"end":0.3,"source_code":1}}),
            json!({(range):{"remove_cc":21}}),
            json!({"B.diff.expression":{"start":0,"end":1}}),
        ] {
            assert!(apply(&with, attempted).is_err());
        }
        for number in [0, 31] {
            let protected = source(Some(number))?;
            let info = protected.h90.as_ref().unwrap().capabilities(true)?;
            assert!(info["variation_assignment_forms"].get(control).is_none());
            assert!(apply(&protected, json!({(control):{"remove_cc":number}})).is_err());
            assert!(apply(&protected, json!({(control):{"cc":20,"start":0,"end":1}})).is_err());
        }
        Ok(())
    }

    #[test]
    fn validates_both_native_sides_before_quantizing() -> Result<()> {
        let program = h90::source::Definition::read(&h90::source::tests::effects(true))?;
        let base = Source::assemble(None, Some(program), None, None, None)?;
        let variation = r#"format: rigzen.variation
version: 1
h90:
  a:
    algorithm: Rotary
    controls: {"Mod Rate [mrat]": 0.25}
  b:
    algorithm: Spring
    controls: {"Spring Type [styp]": 1}
  performance:
    B.tspd.expression: {start: 0.75, end: 0.25}
"#;
        let next = base.vary(variation.as_bytes())?;
        let y = serde_json::to_value(Source::from_yaml(next.yaml()?.as_bytes())?)?;
        assert_eq!(y["h90"]["a"]["algorithm"]["controls"]["mrat"], 0.25);
        assert_eq!(y["h90"]["b"]["algorithm"]["controls"]["styp"], 1.0);
        assert_eq!(y["h90"]["b"]["algorithm"]["assignments"][1]["start"], 0.75);
        for (a, b) in [
            ("0.25", "0.2"),
            ("styp]\": 1", "styp]\": 0.5"),
            ("B.tspd", "A.tspd"),
        ] {
            assert!(base.vary(variation.replace(a, b).as_bytes()).is_err());
        }
        Ok(())
    }
}
