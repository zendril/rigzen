//! Read embedded import mappings as bounded data without starting the editor.
use anyhow::{Context, Result, ensure};
use regex::bytes::Regex;
use rigzen_core::{MAX_INPUT_BYTES, qc::Catalog};
use serde_json::Value;
use std::{collections::BTreeSet, fs::File, io::Read, path::Path};

fn read(path: &Path, limit: usize) -> Result<Vec<u8>> {
    ensure!(path.is_file(), "expected a local input file");
    let mut data = Vec::new();
    File::open(path)?
        .take(limit as u64 + 1)
        .read_to_end(&mut data)?;
    ensure!((1..=limit).contains(&data.len()), "invalid input size");
    Ok(data)
}

pub fn inspect(editor: &Path, version: &str, catalog: &Path) -> Result<Value> {
    let catalog = Catalog::load(&read(catalog, MAX_INPUT_BYTES)?)
        .map_err(|_| anyhow::anyhow!("invalid QC catalog or checksum"))?;
    let bytes = read(editor, 256 << 20)?;
    compare(&catalog, version, &bytes)
}

fn compare(catalog: &Catalog, version: &str, bytes: &[u8]) -> Result<Value> {
    let start = Regex::new("<mapping plugin=\"")?;
    let end = Regex::new("</mapping>")?;
    let mut documents = Vec::new();
    let mut rest = bytes;
    while let Some(found) = start.find(rest) {
        let tail = &rest[found.start()..];
        let size = end
            .find(&tail[..tail.len().min(512 << 10)])
            .context("incomplete editor mapping")?
            .end();
        ensure!(documents.len() < 256, "too many editor mappings");
        let text = std::str::from_utf8(&tail[..size])?;
        ensure!(
            !text.contains("<!DOCTYPE") && !text.contains("<!ENTITY") && !text.contains('\0'),
            "unsupported mapping markup"
        );
        // Do not echo the input, parser details or editor paths in errors.
        let doc = roxmltree::Document::parse(text)
            .map_err(|_| anyhow::anyhow!("invalid editor mapping XML"))?;
        let root = doc.root_element();
        ensure!(
            root.has_tag_name("mapping")
                && root
                    .children()
                    .any(|child| child.has_tag_name("parameter_mapping")),
            "unrecognized editor mapping"
        );
        let slug = root.attribute("plugin").context("missing plugin name")?;
        let names = doc
            .descendants()
            .filter_map(|node| node.attribute("model"))
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .collect::<BTreeSet<_>>();
        documents.push((slug.to_owned(), names));
        rest = &tail[size..];
    }
    catalog.editor_evidence(version, &documents)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, GzBuilder};
    use serde_json::json;

    fn sample() -> Result<Catalog> {
        let models = r#"<Model id="1" name="Clean" plugin_id="7" sku="8"><Parameter name="Level" type="float"/></Model><Model id="2" name="Gain"/><Model id="3" name="Shared" plugin_id="1" sku="2"/><Model id="4" name="Shared" plugin_id="7" sku="8"/><Model id="5" name="Cab" plugin_id="7" sku="9"/><Model id="6" name="Drive" plugin_id="1" sku="2"/>"#;
        let xml = format!(
            r#"<?xml version="1.0" ?><Models><Category id="1" name="Test">{models}</Category></Models>"#
        );
        let gzip = GzBuilder::new()
            .operating_system(3)
            .write(Vec::new(), Compression::default());
        let mut tar = tar::Builder::new(gzip);
        let mut header = tar::Header::new_ustar();
        header.set_entry_type(tar::EntryType::Regular);
        header.set_size(xml.len() as u64);
        tar.append_data(&mut header, "ModelRepo.xml", xml.as_bytes())?;
        Catalog::import(&tar.into_inner()?.finish()?, "2.0.0")
    }

    fn mapping(slug: &str, names: &[&str]) -> String {
        let rows: String = names
            .iter()
            .map(|name| format!(r#"<device model="{name}"/>"#))
            .collect();
        format!(r#"<mapping plugin="{slug}">{rows}<parameter_mapping/></mapping>"#)
    }

    #[test]
    fn exact_names_only_and_multiple_skus() -> Result<()> {
        let work = tempfile::tempdir()?;
        let path = work.path().join("catalog.json");
        let editor = work.path().join("stand-in.bin");
        std::fs::write(&path, sample()?.encode()?)?;
        let doc = mapping("alpha", &["Clean", "Cab", "Gain", "Shared", "Unknown"]);
        std::fs::write(&editor, format!("other data{doc}\0{doc}"))?;
        let result = inspect(&editor, "1.0.2", &path)?;
        assert_eq!(result["mapping_documents"], 2);
        assert_eq!(result["ownership_verified"], false);
        assert_eq!(result["device_write_allowed"], false);
        assert_eq!(result["coros"], "2.0.0");
        assert_eq!(result["editor_version"], "1.0.2");
        let row = &result["families"][0];
        assert_eq!(row["distinct_names"], 5);
        assert_eq!(row["candidate_plugin_id"], 7);
        assert_eq!(row["missing"], 1);
        assert_eq!(row["ambiguous"], 1);
        assert_eq!(row["without_direct_plugin"], 1);
        assert_eq!(
            row["exact_name_evidence"]["7"],
            json!([{"id":5,"sku":9},{"id":1,"sku":8}])
        );
        let mut invalid: Value = serde_json::from_slice(&std::fs::read(&path)?)?;
        invalid["firmware"] = "3.0.0".into();
        std::fs::write(&path, invalid.to_string())?;
        assert!(inspect(&editor, "1.0.2", &path).is_err());
        Ok(())
    }

    #[test]
    fn ambiguous_associations_remain_unresolved() -> Result<()> {
        let catalog = sample()?;
        for data in [
            mapping("a", &["Clean", "Drive"]),
            mapping("a", &["Clean"]) + &mapping("b", &["Cab"]),
        ] {
            let result = compare(&catalog, "1.0.2", data.as_bytes())?;
            for row in result["families"].as_array().unwrap() {
                assert_eq!(row.get("candidate_plugin_id"), Some(&Value::Null));
            }
        }
        Ok(())
    }

    #[test]
    fn no_mapping_or_partial_mapping() -> Result<()> {
        let catalog = sample()?;
        let single = mapping("a", &["Clean"]);
        for bad in [
            "absent",
            &single[..single.len() - 1],
            &mapping("a", &[]),
            &mapping("../a", &["Clean"]),
            &single.repeat(257),
            &single.replace("Clean", "<!ENTITY"),
            &single.replace("Clean", "a\0b"),
            &single.replace("Clean", &"x".repeat(512 << 10)),
        ] {
            assert!(compare(&catalog, "1.0.2", bad.as_bytes()).is_err());
        }
        assert!(compare(&catalog, "bad", single.as_bytes()).is_err());
        Ok(())
    }
}
