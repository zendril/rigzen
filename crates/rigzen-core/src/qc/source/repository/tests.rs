use super::*;
use flate2::{Compression, GzBuilder};
use std::io::Write;

mod authoring;

const A: &str =
    r#"<Model blob="abc" id="1" name="Voice"><Parameter name="Level" type="float"/></Model>"#;
const B: &str = r#"<Model blob="de" clones="1" id="2" name="Alt"><Parameter defaultValue="Default" name="Select" replaces="0" type="string"/></Model>"#;

fn xml(body: &str) -> String {
    format!(
        r#"<?xml version="1.0" ?><Models><Category id="1" name="Test">{body}</Category></Models>"#
    )
}

fn member(body: &str) -> Vec<u8> {
    let mut b = vec![0u8; 1536 + body.len().next_multiple_of(512)];
    b[..13].copy_from_slice(b"ModelRepo.xml");
    b[124..135].copy_from_slice(format!("{:011o}", body.len()).as_bytes());
    b[156] = b'0';
    b[257..265].copy_from_slice(b"ustar\x0000");
    b[148..156].fill(b' ');
    let sum: usize = b[..512].iter().map(|v| usize::from(*v)).sum();
    b[148..154].copy_from_slice(format!("{sum:06o}").as_bytes());
    b[512..512 + body.len()].copy_from_slice(body.as_bytes());
    b
}

fn zip(raw: &[u8], time: u32) -> Vec<u8> {
    let mut w = GzBuilder::new()
        .operating_system(3)
        .mtime(time)
        .write(Vec::new(), Compression::default());
    w.write_all(raw).unwrap();
    w.finish().unwrap()
}

fn sample(body: &str, t: u32) -> Repository {
    Repository::read(&zip(&member(&xml(body)), t))
}

pub(crate) fn synthetic_repo(xml: &str) -> Vec<u8> {
    zip(&member(xml), 0)
}

pub(crate) fn parametric_xml(id: u32, bands: usize) -> String {
    // Keep only the gain and output declarations active in this synthetic layout.
    let mut xml = format!(
        r#"<?xml version="1.0" ?><Models><Category id="4" name="Test"><Model id="{id}" name="Parametric-{bands}">"#
    );
    for n in 1..=bands {
        xml.push_str(&format!(
            r#"<Parameter defaultValue="0.0" max="MAX_EQ_DB" min="MIN_EQ_DB" name="{n} GAIN" steps="241" type="float" units="dB"/>"#
        ));
        for i in 1..5 {
            xml.push_str(&format!(
                r#"<Parameter hidden="true" name="Unused{n}_{i}" type="string"/>"#
            ));
        }
    }
    xml.push_str(
        r#"<Parameter defaultValue="0" max="6" min="-6" name="OUTPUT" type="float" units="dB"/></Model></Category></Models>"#
    );
    xml
}

pub(crate) fn loader_catalog() -> Vec<u8> {
    let mut params = String::new();
    for n in 0..5 {
        params.push_str(&format!(r#"<Parameter defaultValue="0" max="12" min="-12" name="Level{n}" type="float" units="dB"/>"#));
    }
    zip(
        &member(&format!(
            r#"<?xml version="1.0" ?><Models><Category id="14" name="Test"><Model id="14000" name="Test loader">{params}<Parameter hidden="true" name="file_name" type="string"/></Model></Category></Models>"#
        )),
        0,
    )
}
#[test]
fn a_coupled_selector_is_discoverable_but_never_an_independent_write() -> Result<()> {
    let hidden = (0..48)
        .map(|i| format!(r#"<Parameter hidden="true" name="Unused{i}" type="string"/>"#))
        .collect::<String>();
    let body = format!(
        r#"<Model id="18012" name="Synthetic">{hidden}
        <Parameter defaultValue="1" max="1" min="0" name="View" stepNames="Off,On" steps="2" type="switch"/>
        <Parameter defaultValue="1" max="2" min="0" name="Linked" stepNames="X,Y,Z" steps="3" type="rotarySwitch" units=""/>
        <Parameter defaultValue="0" max="2" min="0" name="Linked Input" stepNames="First,Second,Third" steps="3" type="rotarySwitch" units=""/>
        </Model>"#
    );
    let body = body.lines().map(str::trim).collect::<String>();
    let cat = Catalog::from_target(&zip(&member(&xml(&body)), 0))?;
    let detail = cat.tone_models(Some(18012))?;
    let m = &detail["models"][0];
    let linked = m["controls"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["index"] == 49)
        .unwrap();
    assert_eq!(
        linked["working_edit_blocked"]["observed_indices"],
        json!([7, 13, 19, 25])
    );
    let input = m["controls"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["index"] == 50)
        .unwrap();
    assert_eq!(
        input["working_edit_blocked"]["observed_indices"],
        json!([5, 11, 17, 23])
    );
    assert_eq!(m["catalog_session"]["extended_candidates"], 1);
    for version in [5, 6] {
        let trial = cat.trial_for_schema(18012, version)?;
        assert_eq!(
            trial.probes.iter().map(|p| p.index).collect::<Vec<_>>(),
            vec![48]
        );
    }
    Ok(())
}

pub(crate) fn independent_switch_catalog() -> Vec<u8> {
    zip(
        &member(&xml(
            r#"<Model id="37" name="Test"><Parameter defaultValue="0" max="1" min="0" name="Warm" stepNames="Off,On" steps="2" type="switch"/></Model>"#,
        )),
        0,
    )
}

pub(crate) const SYNC_XML: &str = concat!(
    r#"<?xml version="1.0" ?><Models><Category id="6" name="Test"><Model id="6001" name="Synthetic">"#,
    r#"<Parameter defaultValue="0" max="1" min="0" name="SYNC" stepNames="Off,On" steps="2" type="switch"/>"#,
    r#"<Parameter defaultValue="8" max="9" min="7" name="SYNC NOTE" stepNames="1/8,1/4,1/2" steps="3" toggleOn="0" type="rotarySwitch" units=""/>"#,
    r#"<Parameter defaultValue="500" max="1000" min="0" name="DELAY TIME" toggleOff="0" type="float" units="ms"/>"#,
    r#"<Parameter defaultValue="0" hidden="true" max="1" min="0" name="Unused" steps="2" type="switch"/></Model></Category></Models>"#
);

pub(crate) fn extended_catalog() -> Vec<u8> {
    zip(
        &member(&xml(concat!(
            r#"<Model id="37" name="Test"><Parameter defaultValue="0" max="1" min="0" name="Sync" stepNames="Off,On" steps="2" type="switch"/>"#,
            r#"<Parameter defaultValue="8" max="9" min="7" name="Note" stepNames="1/8,1/4,1/2" steps="3" toggleOn="0" type="rotarySwitch" units=""/>"#,
            r#"<Parameter defaultValue="500" max="1000" min="0" name="Time" toggleOff="0" type="float" units="ms"/>"#,
            r#"<Parameter defaultValue="0" hidden="true" max="1" min="0" name="Secret" steps="2" type="switch"/></Model>"#
        ))),
        0,
    )
}

pub(crate) fn paired_scene_catalog() -> Vec<u8> {
    zip(
        &member(&xml(concat!(
            r#"<Model id="37" name="Test"><Parameter defaultValue="0" max="1" min="0" name="Sync" stepNames="Off,On" steps="2" type="switch"/>"#,
            r#"<Parameter defaultValue="50" max="100" min="0" name="Speed" toggleOff="0" type="float" units=""/>"#,
            r#"<Parameter defaultValue="50" max="100" min="0" name="Depth" toggleOff="0" type="float" units=""/>"#,
            r#"<Parameter defaultValue="50" max="100" min="0" name="Level" type="float" units=""/>"#,
            r#"<Parameter defaultValue="50" max="100" min="0" name="Mix" type="float" units=""/></Model>"#
        ))),
        0,
    )
}

pub(crate) fn synced_catalog() -> Vec<u8> {
    zip(
        &member(&xml(concat!(
            r#"<Model id="37" name="Test"><Parameter defaultValue="1" max="1" min="0" name="Sync" stepNames="Off,On" steps="2" type="switch"/>"#,
            r#"<Parameter defaultValue="8" max="9" min="7" name="Note" stepNames="1/8,1/4,1/2" steps="3" toggleOn="0" type="rotarySwitch" units=""/></Model>"#
        ))),
        0,
    )
}

pub(crate) fn verification_catalog() -> Vec<u8> {
    zip(
        &member(&xml(concat!(
            r#"<Model id="37" name="Test"><Parameter defaultValue="0" max="12" min="-12" name="Level" skew="2" type="float" units="dB"/>"#,
            r#"<Parameter defaultValue="5" hidden="true" max="10" min="0" name="Hidden" type="float" units=""/></Model>"#,
            r#"<Model id="38" name="Bypass Only"><Parameter defaultValue="5" max="10" min="0" name="Threshold" type="float"/></Model>"#
        ))),
        0,
    )
}

pub(crate) fn structure_catalog() -> Vec<u8> {
    let body = format!(
        r#"{DRIVE}
        <Model id="16005" name="Gain">
          <Parameter max="12" min="-60" name="LEVEL" skew="3.8018" steps="500" type="float" units="dB"/>
          <Parameter max="1" min="-1" name="PAN" type="float" units=""/>
          <Parameter max="1" min="0" name="PHASE INVERT" stepNames="Normal,Inverted" steps="2" type="switch"/>
        </Model>
        <Model id="4003" name="Low-High Cut">
          <Parameter defaultValue="2" max="8" min="0" name="HPF SLOPE" stepNames="Flat,-6,-12,-18,-24,-30,-36,-42,-48" steps="9" type="rotarySwitch" units="dB/oct"/>
          <Parameter max="20000" min="20" name="HPF FREQ" skew="0.3" type="float" units="Hz"/>
          <Parameter defaultValue="2" max="8" min="0" name="LPF SLOPE" stepNames="Flat,-6,-12,-18,-24,-30,-36,-42,-48" steps="9" type="rotarySwitch" units="dB/oct"/>
          <Parameter max="20000" min="20" name="LPF FREQ" skew="0.3" type="float" units="Hz"/>
          <Parameter max="20" min="-20" name="OUTPUT" steps="241" type="float" units="dB"/>
        </Model>"#
    );
    let compact = body.lines().map(str::trim).collect::<String>();
    zip(&member(&xml(&compact)), 0)
}

const DRIVE: &str = concat!(
    r#"<Model id="10" name="Chief DS1">"#,
    r#"<Parameter defaultValue="5" max="10" min="0" name="DISTORTION" type="float" units=""/>"#,
    r#"<Parameter defaultValue="5" max="10" min="0" name="TONE" type="float" units=""/>"#,
    r#"<Parameter defaultValue="5" max="10" min="0" name="LEVEL" type="float" units=""/></Model>"#
);
pub(crate) fn sidechain_catalog() -> Vec<u8> {
    let mut body = DRIVE.to_owned();
    for (id, source, count) in [
        (5018, 6, 8),
        (5019, 6, 8),
        (5020, 6, 8),
        (5021, 6, 8),
        (16007, 1, 2),
        (16008, 6, 8),
        (16013, 6, 8),
        (24004, 10, 11),
        (24007, 10, 11),
        (16011, 4, 6),
        (16012, 6, 8),
    ] {
        body.push_str(&format!(
            r#"<Model id="{id}" name="Key Test {id}" sidechain="{source}">"#
        ));
        for index in 0..count {
            if index == source {
                let name = if id == 16012 { "TRIGGER" } else { "SOURCE" };
                body.push_str(&format!(r#"<Parameter defaultValue="0" dynamic="true" max="5" min="0" name="{name}" stepNames="Off,Follow Input,In 1,R1C1,R1C2,R1C3" steps="6" type="comboBox"/>"#));
            } else {
                body.push_str(&format!(r#"<Parameter defaultValue="0" hidden="true" max="1" min="0" name="Unused {index}" type="float"/>"#));
            }
        }
        body.push_str("</Model>");
    }
    zip(&member(&xml(&body)), 0)
}

pub(crate) fn sidechain_trial_catalog(drift: Option<(&str, &str)>) -> Vec<u8> {
    let mut body = DRIVE.to_owned();
    let mut steps="Off,Follow Input,In 1,In 2,In 1/2,Ret 1,Ret 2,Ret 1/2,USB 5,USB 6,USB 7,USB 8,USB 5/6,USB 7/8".to_owned();
    for row in 1..=4 {
        for col in 1..=if row == 4 { 7 } else { 8 } {
            steps.push_str(&format!(",R{row}C{col}"));
        }
    }
    for (id, name, index, count, pos) in [
        (16011, "TRIGGER", 4, 6, 0),
        (16012, "TRIGGER", 4, 6, 0),
        (18012, "SOURCE", 51, 56, 51),
        (30001, "S/C SOURCE", 37, 55, 4),
    ] {
        let companion = if index == 4 {
            r#" sidechain_in="5""#
        } else {
            ""
        };
        body.push_str(&format!(
            r#"<Model id="{id}" name="Trial {id}" sidechain="{index}"{companion}>"#
        ));
        for n in 0..count {
            if n == index {
                let dynamic = if pos != 0 {
                    format!(r#"displayPos="{pos}" dynamic="true" expAssignable="false""#)
                } else {
                    r#"dynamic="true""#.to_owned()
                };
                body.push_str(&format!(r#"<Parameter defaultValue="0" {dynamic} max="44" min="0" name="{name}" stepNames="{steps}" steps="45" type="comboBox"/>"#));
            } else if n == 5 && index == 4 {
                body.push_str(r#"<Parameter defaultValue="1" max="2" min="0" name="INPUT" stepNames="Left,Mono,Right" steps="3" type="switch"/>"#);
            } else {
                body.push_str(&format!(r#"<Parameter defaultValue="0" hidden="true" max="1" min="0" name="Unused {n}" type="float"/>"#));
            }
        }
        body.push_str("</Model>");
    }
    if let Some((before, after)) = drift {
        body = body.replace(before, after);
    }
    zip(&member(&xml(&body)), 0)
}

pub(crate) fn scene_catalog() -> Vec<u8> {
    zip(&member(&xml(DRIVE)), 0)
}

pub(crate) fn scene_switch_catalog() -> Vec<u8> {
    // Independent declarations for a verified FAT switch, two BRIGHT
    // switches with different readback coverage, and protected neighbors.
    let mut body = String::new();
    for (id, model, controls) in [
        (
            1028,
            "Freeman 100 Rhythm",
            "FAT C45 GAIN VOICE SAT BASS MID TREBLE MASTER PRESENCE",
        ),
        (
            1181,
            "John Mayer Smooth Operator",
            "VOLUME BRIGHT BASS TREBLE",
        ),
        (
            1183,
            "John Mayer Headroom Hero",
            "INPUT BRIGHT MID GAIN BASS MIDDLE TREBLE MASTER",
        ),
    ] {
        body.push_str(&format!(r#"<Model id="{id}" name="{model}">"#));
        for name in controls.split_whitespace() {
            if name == "INPUT" {
                body.push_str(r#"<Parameter defaultValue="0" max="1" min="0" name="INPUT" stepNames="NORMAL,FET" steps="2" type="rotarySwitch"/>"#);
            } else if matches!(name, "FAT" | "C45" | "VOICE" | "SAT" | "BRIGHT")
                || (id == 1183 && name == "MID")
            {
                let default = u8::from(name == "BRIGHT");
                body.push_str(&format!(r#"<Parameter defaultValue="{default}" max="1" min="0" name="{name}" steps="2" type="switch"/>"#));
            } else {
                let min = u8::from(id == 1181);
                body.push_str(&format!(r#"<Parameter defaultValue="5" max="10" min="{min}" name="{name}" type="float" units=""/>"#));
            }
        }
        body.push_str(r#"<Parameter defaultValue="0" max="12" min="-60" name="OUTPUT" skew="3.8018" type="float" units="dB"/></Model>"#);
    }
    zip(&member(&xml(&body)), 0)
}

#[test]
fn private_catalog_roundtrip_inheritance_scope_and_drift() -> Result<()> {
    let data = |name: &str, level: &str, token: &str, time| {
        let model = format!(
            r#"<Model blob="{token}" id="1" name="{name}" plugin_id="7" sku="2"><Parameter defaultValue="{level}" linkedSceneMode="2" max="MAX_GAIN" min="0" name="Level" type="float" units="dB"/></Model><Model clones="1" id="2" name="Derived"/><Model clones="1" id="3" name="Other"><Parameter name="Other" replaces="0" type="switch"/></Model>"#
        );
        zip(&member(&xml(&model)), time)
    };
    let bytes = data("Voice", "5", "secret", 1);
    let first = Catalog::import(&bytes, "4.1.0")?;
    let encoded = first.encode()?;
    let out = std::str::from_utf8(&encoded)?;
    for field in ["secret", "blob", "tokens", "model_encodings", "payload"] {
        assert!(!out.contains(field));
    }
    let file = Catalog::load(&encoded)?;
    assert_eq!(file.summary()["coverage"]["declared_parameters"], 2);
    assert_eq!(file.summary()["coverage"]["resolved_parameters"], 3);
    assert_eq!(file.summary()["coverage"]["symbolic_bounds"], 2);
    let row = &file.query(Some(2), None, None)?["model"];
    assert_eq!(row["plugin_dependencies"], json!([[7, 2]]));
    assert_eq!(row["controls"][0]["default"], "5");
    assert_eq!(row["controls"][0]["declaration"]["linkedSceneMode"], "2");
    assert_eq!(row["controls"][0]["symbolic_tokens"]["max"], "MAX_GAIN");
    assert_eq!(row["controls"][0]["status"], "unreviewed");
    assert_eq!(file.query(None, Some("dErI"), None)?["models"][0]["id"], 2);
    assert_eq!(
        file.query(None, Some("Test"), Some(2))?["models"][0]["id"],
        3
    );
    assert!(file.query(None, None, Some(3)).is_err());
    assert!(file.query(Some(1), Some("Voice"), None).is_err());
    assert!(file.query(Some(99), None, None).is_err());
    let second = Catalog::import(&data("Voice", "5", "another", 2), "4.1.0")?;
    assert_eq!(encoded, second.encode()?);
    let edited = Catalog::import(&data("Voice", "6", "another", 3), "4.2.0")?;
    let diff = first.diff(&edited)?;
    assert_eq!(
        diff["changed"]["2"]["parameters"][0]["fields"],
        json!(["defaultValue"])
    );
    assert_eq!(diff["changed"]["2"]["declaration_changed"], false);
    assert!(diff["changed"].get("3").is_none());
    assert_eq!(diff["firmware_changed"], true);
    assert_eq!(diff["device_write_allowed"], false);
    assert!(!edited.summary()["license_confirmed"].as_bool().unwrap());
    for fw in ["4.1", "4.01.0", "v4.1.0", "", "4.1.0.1"] {
        assert!(Catalog::import(&bytes, fw).is_err());
    }
    assert!(Catalog::load(out.replace("Voice", "Vowel").as_bytes()).is_err());
    assert!(Catalog::load(out.replace("4.1.0", "4.2.0").as_bytes()).is_err());
    assert!(Catalog::import(&bytes[..bytes.len() - 1], "4.1.0").is_err());
    Ok(())
}

#[test]
fn catalog_keeps_unresolved_clones_and_firmware_boundaries_explicit() -> Result<()> {
    let rows = r#"<Model clones="2" id="1" name="A"/><Model clones="1" id="2" name="B"/><Model clones="777" id="3" name="C"/><Model id="4" name="D"><Parameter name="P" replaces="Name" type="switch"/></Model><Model id="16005" name="Gain"><Parameter name="LEVEL" type="float"/></Model>"#;
    let bytes = zip(&member(&xml(rows)), 1);
    let now = Catalog::import(&bytes, "4.1.0")?;
    let later = Catalog::import(&bytes, "4.2.0")?;
    assert_eq!(
        now.summary()["coverage"]["unresolved_layouts"]
            .as_object()
            .unwrap()
            .len(),
        4
    );
    let blocked = &now.query(Some(1), None, None)?["model"];
    assert_eq!(blocked["status"], "unresolved_inheritance");
    assert!(blocked["has_plugin_dependency"].is_null());
    assert!(blocked.get("controls").is_none());
    assert_eq!(
        now.summary()["coverage"]["registry_mismatches"]["16005"],
        "conflict"
    );
    assert_eq!(later.summary()["coverage"]["registered_ids"], 0);
    assert_eq!(
        now.query(Some(16005), None, None)?["model"]["status"],
        "conflict"
    );
    let other = later.query(Some(16005), None, None)?;
    assert_eq!(other["model"]["controls"][0]["status"], "unreviewed");
    assert!(other["model"].get("tone").is_none());
    assert_eq!(now.diff(&later)?["declarations_equal"], true);
    Ok(())
}

#[test]
fn discovery_resolves_clones_without_promoting_or_exposing_opaque_data() -> Result<()> {
    let ancestor = A.replace("name=\"Voice\"", "name=\"Voice\" plugin_id=\"1\" sku=\"2\"");
    let repo = sample(&format!("{ancestor}{B}"), 42);
    let list = repo.discover(None)?;
    assert_eq!(list["listed"], 2);
    assert!(list["models"][0].get("controls").is_none());
    let result = repo.discover(Some(2))?;
    let row = &result["models"][0];
    assert_eq!(row["inherits"], json!([1]));
    assert_eq!(row["has_plugin_dependency"], true);
    assert_eq!(row["controls"][0]["label"], "Select");
    assert_eq!(row["controls"][0]["status"], "unreviewed");
    assert_eq!(result["grants_write_access"], false);
    assert!(!result.to_string().contains("blob"));
    assert_eq!(repo.discover(Some(99))?["listed"], 0);
    Ok(())
}

#[test]
fn distinguish_recompression_from_complete_rotation_and_partial_or_real_drift() {
    let original = format!("{A}{B}");
    let first = sample(&original, 1);
    let second = sample(&original, 2);
    let same = first.compare(&second);
    assert!(same.compatible && !same.bytes_match);
    assert_eq!(same.report["comparison"], "compression_only");
    let partial = original.replace("abc", "xyz");
    assert!(!first.compare(&sample(&partial, 3)).compatible);
    let rotated = partial.replace("\"de\"", "\"gh\"");
    let ok = first.compare(&sample(&rotated, 3));
    assert!(ok.compatible && !ok.bytes_match);
    assert_eq!(ok.report["changed_blob_count"], 2);
    assert_eq!(ok.report["opaque_semantics_verified"], false);
    assert_ne!(ok.report["before_sha256"], ok.report["check_sha256"]);
    for changed in [
        rotated.replace("xyz", "xy"),
        rotated.replace("float", "int"),
        rotated.replace("Level", "LEVEL"),
        rotated.replace("Default", "Other"),
        rotated.replace("clones=\"1\"", "clones=\"2\""),
        rotated.replace("name=\"Alt\"", "name=\"Alt\" plugin_id=\"1\" sku=\"2\""),
        rotated.replace("Alt", "Alt2"),
        rotated.replace("replaces=\"0\"", "replaces=\"1\""),
    ] {
        assert!(!first.compare(&sample(&changed, 3)).compatible);
    }
}

#[test]
fn reject_malformed_or_ambiguous_archive_inputs() {
    let good = member(&xml(A));
    let gz = zip(&good, 0);
    let mut bad = gz.clone();
    *bad.last_mut().unwrap() ^= 1;
    let mut extra = good.clone();
    *extra.last_mut().unwrap() = 1;
    let mut path = good.clone();
    path[0] = b'/';
    let mut checksum = good.clone();
    checksum[100] = 1;
    for input in [
        bad,
        [&gz[..], &gz[..]].concat(),
        zip(&extra, 0),
        zip(&path, 0),
        zip(&checksum, 0),
        zip(&[&good[..], &good[..]].concat(), 0),
        gz[..gz.len() - 1].to_vec(),
        zip(&vec![0; crate::MAX_INPUT_BYTES + 1], 0),
    ] {
        let c = Repository::read(&input);
        assert!(!c.compare(&c).compatible);
    }
    for elem in [
        format!("{A}{A}"),
        A.replace("abc", "X9"),
        A.replace("abc", "abc\" blob=\"def"),
        A.replace("Level", "&custom;"),
        A.replace("Model", "Other"),
        A.replace("/Model", "/Category"),
        A.replace("<Parameter ", r#"<Parameter blob="bad" "#),
        format!("<!DOCTYPE x>{A}"),
    ] {
        assert!(sample(&elem, 1).index.is_none());
    }
}

#[test]
fn resolve_only_unambiguous_inheritance() {
    let text = format!("{A}{B}");
    let index = sample(&text, 0).index.unwrap();
    let values = index.layout(2, &mut vec![]).unwrap();
    assert_eq!(values.len(), 1);
    assert_eq!(values[0].default.as_deref(), Some("Default"));
    for bad in [
        text.replace("clones=\"1\"", "clones=\"2\""),
        text.replace("clones=\"1\"", "clones=\"3\""),
        text.replace("replaces=\"0\"", "replaces=\"1\""),
        text.replace("replaces=\"0\"", "replaces=\"LABEL\""),
        text.replace(
            r#"replaces="0" type="string"/>"#,
            r#"replaces="0" type="string"/><Parameter name="Second" replaces="0" type="string"/>"#,
        ),
    ] {
        let entry = sample(&bad, 0).index.unwrap();
        assert!(entry.layout(2, &mut vec![]).is_err());
    }
}

pub(crate) fn example(blob: &str, omit_tempo: bool) -> Vec<u8> {
    example_for(
        &crate::qc::source::tests::install_grid("Voice"),
        blob,
        omit_tempo,
    )
}
pub(crate) fn example_for(grid: &[u8], blob: &str, omit_tempo: bool) -> Vec<u8> {
    example_with_models(grid, blob, omit_tempo, "")
}

pub(crate) fn routing_catalog(grid: &[u8]) -> Vec<u8> {
    routing_catalog_with_plugin(grid, false)
}

pub(crate) fn routing_catalog_with_plugin(grid: &[u8], plugin: bool) -> Vec<u8> {
    let extra = format!(
        r#"{DRIVE}<Model id="37" name="Test"><Parameter defaultValue="0" max="12" min="-12" name="Level" skew="2" type="float" units="dB"/></Model>"#
    );
    let extra = if plugin {
        extra.replace(
            r#"name="Chief DS1""#,
            r#"name="Chief DS1" plugin_id="9" sku="7""#,
        )
    } else {
        extra
    };
    example_with_models(grid, "abc", false, &extra)
}

fn example_with_models(grid: &[u8], blob: &str, omit_tempo: bool, extra: &str) -> Vec<u8> {
    zip(
        &member(&example_xml(grid, blob, omit_tempo, extra, false)),
        1,
    )
}

pub(crate) fn cabinet_switches(grid: &[u8]) -> Vec<u8> {
    synthetic_repo(&example_xml(grid, "token", false, "", true))
}

pub(crate) fn example_xml(
    grid: &[u8],
    blob: &str,
    omit_tempo: bool,
    extra: &str,
    mic_switches: bool,
) -> String {
    let d = Definition::read(grid).unwrap();
    let mut body = extra.to_owned();
    let mut seen = BTreeSet::new();
    d.visit_layout(|_, m, _| {
        if (omit_tempo && m.id == 25000) || !seen.insert(m.id) {
            return;
        }
        let name = m.name.as_deref().unwrap_or("Other");
        body.push_str(&format!(
            r#"<Model blob="{blob}" id="{}" name="{name}">"#,
            m.id
        ));
        for c in &m.parameters[..m.parameters.len() - 1] {
            let label = c.name.as_deref().unwrap_or("Native");
            let kind = match c.unit.as_str() {
                "selector" => "comboBox",
                "switch" => "switch",
                "mic_selector" => "string",
                _ => "float",
            };
            let mut attrs = BTreeMap::from([("name", label.to_owned()), ("type", kind.to_owned())]);
            let i = c.index;
            if mic_switches && label == "MIC BYPASS" {
                attrs.insert("name", "bypass".into());
                attrs.insert("defaultValue", "0".into());
                attrs.insert("units", String::new());
            }
            if c.unit == "mic_selector" {
                attrs.insert("defaultValue", "Series_Example_A".into());
            }
            if matches!(
                crate::qc::models::control(m.id, i).map(|c| &c.domain),
                Some(crate::qc::models::Domain::Native {
                    empty_string: true,
                    ..
                })
            ) {
                attrs.insert("type", "string".into());
            }
            if let Some(r) = crate::qc::catalog::range(m.id, i) {
                if matches!((m.id, i), (11000, 0 | 2 | 5) | (23000, 0)) {
                    attrs.insert("min", "MIN_MIXER_DB".into());
                    attrs.insert("max", "MAX_MIXER_DB".into());
                } else {
                    attrs.insert("min", r.min.to_string());
                    attrs.insert("max", r.max.to_string());
                }
                attrs.insert("units", controls::unit(r.unit).into());
                attrs.insert("skew", r.skew.to_string());
                if let Some(n) = controls::steps(m.id, i) {
                    attrs.insert("steps", n.to_string());
                }
            } else if matches!(c.unit.as_str(), "switch" | "selector") {
                attrs.insert("min", "0".into());
                attrs.insert("max", "1".into());
                attrs.insert("steps", "2".into());
                if c.unit == "selector" {
                    let crate::qc::models::Domain::Selector {
                        choices,
                        base,
                        unit,
                    } = &crate::qc::models::control(m.id, i).unwrap().domain
                    else {
                        panic!("missing selector choices")
                    };
                    attrs.insert("stepNames", choices.join(","));
                    if let Some(label) = unit {
                        attrs.insert("units", (*label).into());
                    }
                    attrs.insert("min", base.to_string());
                    attrs.insert("max", (base + choices.len() - 1).to_string());
                    attrs.insert("steps", choices.len().to_string());
                    attrs.insert("defaultValue", base.to_string());
                }
            }
            if let Some(cond) =
                crate::qc::models::control(m.id, i).and_then(|c| c.condition.as_ref())
            {
                attrs.insert(cond.key, cond.control.to_string());
                if let Some(step) = cond.step {
                    attrs.insert("toggleStep", step.to_string());
                }
            }
            body.push_str("<Parameter");
            for (k, v) in attrs {
                body.push_str(&format!(r#" {k}="{v}""#));
            }
            body.push_str("/>");
        }
        body.push_str("</Model>");
    });
    xml(&body)
}

#[test]
fn catalog_impact_follows_inherited_parameters_and_does_not_relax_global_checks() -> Result<()> {
    use crate::source::{Installer, Source};
    let source = crate::qc::source::tests::install_grid("Voice");
    let voice = Source::draft(Some(&source), None, None, None, None)?;
    let review = Installer::source(&voice, &Default::default(), None)?;
    let original = example("abc", false);
    let rotated = example("xyz", false);
    let stable = review.qc_catalog_diff(&original, &rotated)?;
    assert_eq!(stable["stable_for_source_review"], true);
    assert_eq!(stable["changed_model_definitions"], json!([]));
    assert_eq!(stable["migration_approved"], false);
    // An unrelated change is a global compatibility failure even when
    // every required control and dependency still matches.
    let mut decoded = Vec::new();
    std::io::Read::read_to_end(
        &mut flate2::read::GzDecoder::new(original.as_slice()),
        &mut decoded,
    )?;
    let body = std::str::from_utf8(&decoded[512..])?.trim_end_matches('\0');
    let extra = body.replace("</Category>", r#"<Model id="90" name="Extra"/></Category>"#);
    let unrelated = review.qc_catalog_diff(&original, &zip(&member(&extra), 1))?;
    assert_eq!(unrelated["added_models"], json!([90]));
    assert_eq!(unrelated["required_model_issues"], json!({}));
    assert_eq!(unrelated["presets_with_profile_issues"], json!([]));
    assert_eq!(unrelated["stable_for_source_review"], false);
    let missing = review.qc_catalog_diff(&original, &example("abc", true))?;
    assert_eq!(missing["removed_models"], json!([25000]));
    assert_eq!(
        missing["required_model_issues"]["25000"]["parameters_after"],
        Value::Null
    );
    assert_eq!(missing["stable_for_source_review"], false);
    assert!(
        review
            .qc_catalog_diff(&original, b"invalid opaque")
            .is_err()
    );

    let d = Definition::read(&source)?;
    let uses = BTreeMap::from([("left".into(), d.clone()), ("right".into(), d)]);
    let sample = |base: &str, over: &str, extra: &str| {
        let xml = xml(&format!(
            r#"<Model blob="original" id="80" name="Base">{base}</Model><Model clones="80" id="1181" name="Clone">{over}</Model>{extra}"#
        ));
        Repository::read(&zip(&member(&xml), 1))
    };
    let layout = r#"<Parameter defaultValue="1" min="1" name="Control" steps="7" type="float"/>"#;
    let extra = r#"<Model id="90" name="Extra"/>"#;
    let a = sample(layout, "", extra);
    let modified = layout
        .replace("steps=\"7\"", "steps=\"8\"")
        .replace("min=\"1\"", "min=\"0\"");
    let b = sample(&modified, "", extra);
    let result = a.impact(&b, &uses)?;
    let delta = &result["required_model_issues"]["1181"];
    assert_eq!(
        delta["parameters"],
        json!([{"index":0,"change":"modified","fields":["min","steps"]}])
    );
    assert_eq!(delta["changed_dependencies"], json!([80]));
    assert_eq!(delta["used_by"], json!({"left":["R1C1"],"right":["R1C1"]}));
    assert_eq!(result["changed_model_definitions"], json!([80]));
    let override_at_zero = r#"<Parameter name="Other" replaces="0" type="float"/>"#;
    let masked = sample(layout, override_at_zero, extra)
        .impact(&sample(&modified, override_at_zero, extra), &uses)?;
    assert_eq!(
        masked["required_model_issues"]["1181"]["status"],
        "dependency_bytes_changed"
    );
    assert_eq!(
        masked["required_model_issues"]["1181"]["parameters"],
        json!([])
    );
    let hidden = sample(layout, "<Padding/>", extra);
    assert_eq!(
        a.impact(&hidden, &uses)?["required_model_issues"]["1181"]["status"],
        "dependency_bytes_changed"
    );
    let invalid = sample(
        layout,
        "<Parameter name=\"Invalid\" replaces=\"7\" type=\"float\"/>",
        extra,
    );
    assert_eq!(
        a.impact(&invalid, &uses)?["required_model_issues"]["1181"]["status"],
        "missing_or_unresolved_layout"
    );
    let removed = a.impact(&sample(layout, "", ""), &uses)?;
    assert_eq!(removed["removed_models"], json!([90]));
    assert!(removed["required_model_issues"].get("1181").is_none());
    assert_eq!(removed["stable_for_source_review"], false);
    Ok(())
}

#[test]
fn positional_aliases_do_not_mask_other_models_or_controls() {
    let mut p = Parameter {
        name: "phi".into(),
        kind: "switch".into(),
        default: None,
        replace: None,
        fields: Default::default(),
    };
    assert!(p.label(12025, 6, "POLARITY"));
    assert!(!p.label(12025, 8, "POLARITY"));
    assert!(!p.label(9999, 6, "POLARITY"));
    p.name = "DUMMY2".into();
    assert!(!p.label(1139, 8, "DUMMY"));
    p.kind = "empty".into();
    assert!(p.label(1139, 8, "DUMMY"));
    assert!(!p.label(1139, 7, "DUMMY"));
}

#[test]
fn root_dependency_is_reported_without_invalidating_v1_journals() -> Result<()> {
    let d = Definition::read(&crate::qc::source::tests::install_grid("Voice"))?;
    let mut repo = Repository::read(&example("foo", false));
    let index = repo.index.as_mut().unwrap();
    let child = index.models.get_mut(&1181).unwrap();
    let fields = std::mem::take(&mut child.params);
    child.parent = Some(70001);
    index.models.insert(
        70001,
        Entry {
            category: 1,
            metadata: Default::default(),
            name: "Base".into(),
            parent: None,
            plugin: Some(9),
            sku: Some(1),
            params: fields,
        },
    );
    let (ok, mut report) = repo.requirements(&d).unwrap();
    let (historical, bound) = repo.plan_requirements(&d).unwrap();
    assert!(ok && historical);
    assert_eq!(report["inherited_model_ids"], json!([70001]));
    assert_eq!(report["plugin_model_ids"], json!([70001]));
    assert_eq!(bound["plugin_model_ids"], json!([]));
    report["plugin_model_ids"] = json!([]);
    assert_eq!(report, bound);
    repo.index
        .as_mut()
        .unwrap()
        .models
        .get_mut(&70001)
        .unwrap()
        .params[0]
        .name = "Changed".into();
    assert!(!repo.requirements(&d).unwrap().0);
    assert!(!repo.plan_requirements(&d).unwrap().0);
    Ok(())
}

#[test]
fn a_stable_catalog_can_still_have_an_incompatible_layout() {
    let d = Definition::read(&crate::qc::source::tests::install_grid("Voice")).unwrap();
    let repo = Repository::read(&example("foo", false));
    let (ok, report) = repo.requirements(&d).unwrap();
    assert!(ok, "{report}");
    assert_eq!(report["entitlements_verified"], false);
    let missing = Repository::read(&example("foo", true));
    assert!(missing.compare(&missing).compatible);
    let (ok, report) = missing.requirements(&d).unwrap();
    assert!(!ok);
    assert_eq!(report["issues"], json!(["tempo.model_25000_not_listed"]));
    let mut drift = d.clone();
    drift.rows[0].input.parameters[0].name = Some("Changed".into());
    drift.rows[1].output.parameters.pop();
    let (ok, report) = repo.requirements(&drift).unwrap();
    assert!(!ok);
    assert_eq!(
        report["issues"],
        json!(["R1.input.param[0].layout", "R2.output.parameter_count"])
    );
}
