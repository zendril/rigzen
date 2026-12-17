//! Assemble a new definition from existing typed cells. Resolve only
//! members of one explicitly supplied collection, never paths in a change.
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    format: String,
    version: u8,
    base: String,
    name: String,
    collection_sha256: Option<String>,
    blocks: BTreeMap<String, qc::source::arrange::Change>,
}

pub struct Arrangement {
    pub report: Value,
    pub yaml: Option<String>,
}

pub fn arrange(
    index: &[u8],
    bytes: &[u8],
    mut read: impl FnMut(&str) -> Result<Vec<u8>>,
) -> Result<Arrangement> {
    let input: Request = author::change_document(bytes)?;
    ensure!(
        input.format == "rigzen.arrangement" && input.version == 1,
        "expected rigzen.arrangement version 1"
    );
    let mut contents = BTreeMap::new();
    let mut total = index.len();
    let review = resolve_collection(index, Some(&input.base), |file| {
        let data = read(file)?;
        total += data.len();
        ensure!(
            total <= 64 * 1024 * 1024,
            "arrangement source exceeds 64 MiB"
        );
        contents.insert(file.to_string(), data.clone());
        Ok(data)
    })?;
    let fingerprint = &review.report["collection_sha256"];
    if let Some(hash) = input.collection_sha256 {
        ensure!(
            *fingerprint == hash,
            "arrangement requires a different collection"
        );
    }
    let mut presets = BTreeMap::new();
    for (key, entry) in review.report["presets"]
        .as_object()
        .context("missing QC definitions")?
    {
        let file = entry["file"].as_str().context("missing QC filename")?;
        let parsed = Source::parse(contents.get(file).context("missing checked QC source")?)?;
        presets.insert(key.clone(), parsed.qc.context("expected a QC source")?);
    }
    let base = review.selected.context("missing base")?;
    let previous = base.build()?;
    let (target, placement) =
        base.qc
            .as_ref()
            .context("missing QC base")?
            .arrange(&presets, input.name, input.blocks)?;
    let mut report = json!({"format":"rigzen.arrangement-review","version":1,
        "collection_sha256":fingerprint,"spec_sha256":digest(bytes),"base":input.base,
        "base_sha256":previous.report["definition_sha256"],"placement":placement,
        "offline_only":true,"device_write_allowed":false,"hardware_ready":false});
    let Some(q) = target else {
        return Ok(Arrangement { report, yaml: None });
    };
    let before = RevisionSnapshot::source(base.json()?)?;
    let output = Source::assemble(
        Some(q),
        base.h90,
        base.manual_h90,
        base.pairings.as_ref().map(|r| r.on_preset_load),
        base.pairings.as_ref().and_then(|r| r.manual),
    )?;
    let next = output.build()?;
    for file in ["h90-offline.pgm90", "manual-h90-offline.pgm90"] {
        ensure!(
            next.files.get(file) == previous.files.get(file),
            "arrangement changed H90 settings"
        );
    }
    let yaml = output.yaml()?;
    let diff = before.diff(&RevisionSnapshot::source(yaml.as_bytes().to_vec())?)?;
    ensure!(
        diff["mapping_match"] == true,
        "arrangement changed a pairing"
    );
    report["diff"] = diff;
    report["dependencies"] = next.report["dependencies"].clone();
    report["result_sha256"] = next.report["definition_sha256"].clone();
    report["yaml_sha256"] = digest(yaml.as_bytes()).into();
    report["h90_programs_preserved"] = true.into();
    report["capabilities"] = output.capabilities(&next.report, true)?;
    Ok(Arrangement {
        report,
        yaml: Some(yaml),
    })
}
