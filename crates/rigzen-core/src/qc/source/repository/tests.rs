use super::*;
use flate2::{Compression, GzBuilder};
use std::io::Write;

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
    let d = Definition::read(&crate::qc::source::tests::install_grid("Voice")).unwrap();
    let mut body = String::new();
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
                    attrs.insert("stepNames", "Normal,Split".into());
                    attrs.insert("defaultValue", "0".into());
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
    zip(&member(&xml(&body)), 1)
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
