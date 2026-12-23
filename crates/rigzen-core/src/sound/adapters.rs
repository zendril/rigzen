//! Reuse the owner of each format for validation. Format detection never
//! grants permission to treat a sparse or library document as a source.
use super::reconstruction::MissingReference;
use super::*;
use crate::source::Source;

pub(super) struct Parts {
    pub name: Option<String>,
    pub target: Target,
    pub configuration: Configuration,
    pub destination: Option<(source::Load, Option<u8>)>,
    pub dependencies: Value,
    pub inherited: BTreeMap<String, Value>,
    pub reconstruction: Reconstruction,
}

pub(super) fn read(bytes: &[u8], inputs: Inputs<'_>) -> Result<Parts> {
    // Compact formats use the bounded change parser. Larger sources, including
    // JSON containing nulls, must go through their own strict parser and guard.
    if let Ok(raw) = source::change_document::<Value>(bytes) {
        match raw["format"].as_str() {
            Some("rigzen.tone") => return quad(bytes, &raw, inputs),
            Some("rigzen.h90") => {
                let program = h90::tone::Tone::parse(bytes)?;
                if raw["mode"] == "working" {
                    return working(program);
                }
                let inherited = program.inherited(&raw)?;
                let mut parts = resolved(Source::parse(bytes)?)?;
                parts.inherited = inherited;
                return Ok(parts);
            }
            Some("rigzen.h90.draft") => return draft(bytes, &raw, inputs),
            Some("rigzen.h90.program") => {
                let program = h90::tone::PortableProgram::parse(&raw)?;
                let built = program.build()?;
                let mut reconstruction = Reconstruction::empty();
                reconstruction.deployment_blockers =
                    serde_json::from_value(built.report["blockers"].clone())?;
                reconstruction
                    .native_sha256
                    .insert("h90".into(), digest(&built.files["h90-offline.pgm90"]));
                return Ok(Parts {
                    name: Some(program.name.clone()),
                    target: Target::H90,
                    dependencies: program.dependencies(),
                    inherited: BTreeMap::new(),
                    configuration: Configuration::H90Program(Box::new(program)),
                    destination: None,
                    reconstruction,
                });
            }
            Some("rigzen.h90.live-tone") => return live(bytes, raw, inputs),
            _ => {}
        }
    }
    resolved(Source::parse(bytes)?)
}

fn resolved(source: Source) -> Result<Parts> {
    // Enforces manifest, protected state, pairing consistency and native readback.
    let ResolvedSource {
        configuration: config,
        destination,
        report,
        capabilities,
    } = source.into_sound()?;
    let mut reconstruction = Reconstruction::empty();
    reconstruction.deployment_blockers = serde_json::from_value(report["blockers"].clone())?;
    for role in ["qc", "h90", "manual_h90"] {
        if let Some(hash) = report[role]["sha256"].as_str() {
            reconstruction
                .native_sha256
                .insert(role.into(), hash.into());
            let stage = match role {
                "qc" if destination.is_some() => "paired_install_blockers",
                "qc" => "install_blockers",
                _ => "creation_blockers",
            };
            for reason in capabilities[role][stage].as_array().into_iter().flatten() {
                let reason = reason.as_str().context("invalid deployment blocker")?;
                reconstruction
                    .deployment_blockers
                    .push(format!("{role}.{reason}"));
            }
        }
    }
    if reconstruction
        .deployment_blockers
        .iter()
        .any(|b| b == "external_preset_load_target")
    {
        reconstruction.require(
            Status::RequiresReference,
            "/qc/midi/on_load",
            "Resolve the external program change against the intended playlist.",
        );
    }
    if reconstruction
        .deployment_blockers
        .iter()
        .any(|b| b == "unverified_qc_model_layouts")
        // Unknown controls remain protected and block deployment. They
        // can still travel as typed values if the independent receiver
        // reconstructs every field without a catalog or native template.
        && config.qc.as_ref().is_none_or(|d| qc::source::install::assemble(d).is_err())
    {
        let catalog = &report["qc"]["coverage"]["catalog"];
        reconstruction.require(
            Status::Partial,
            "/qc/rows",
            format!(
                "Unverified QC models {} or missing parameters {}.",
                catalog["unknown_models"], catalog["missing_parameters"]
            ),
        );
    }
    let (target, name) = match (&config.qc, &config.h90) {
        (Some(q), Some(_)) => (Target::Paired, &q.name),
        (Some(q), None) => (Target::Qc, &q.name),
        (None, Some(h)) => (Target::H90, &h.name),
        (None, None) => anyhow::bail!("empty validated source"),
    };
    Ok(Parts {
        name: Some(name.clone()),
        target,
        configuration: Configuration::Resolved(Box::new(config)),
        destination,
        dependencies: report["dependencies"].clone(),
        inherited: BTreeMap::new(),
        reconstruction,
    })
}

fn quad(bytes: &[u8], raw: &Value, inputs: Inputs<'_>) -> Result<Parts> {
    let (document, check) = if let Some(catalog) = inputs.qc_catalog {
        ensure!(
            inputs.microphones.is_none(),
            "use the catalog's own microphone menus"
        );
        let draft = tone::Draft::parse(bytes, catalog)?;
        let check = draft.check()?;
        (tone::Document::from(draft), check)
    } else {
        if raw.get("catalog_sha256").is_some() {
            return Err(MissingReference(
                "/catalog_sha256",
                "Supply the matching QC catalog to validate this draft.",
            )
            .into());
        }
        let tone = match inputs.microphones {
            Some(mics) => tone::Tone::parse_with_mics(bytes, mics)?,
            None => tone::Tone::parse(bytes)?,
        };
        let check = tone.check()?;
        (tone::Document::from(tone), check)
    };

    let mut reconstruction = Reconstruction::empty();
    if check.get("catalog_sha256").is_some() {
        reconstruction.require(
            Status::RequiresReference,
            "/catalog_sha256",
            "Retain the matching QC model and control declarations.",
        );
    }
    for block in check["signal_chain"]
        .as_array()
        .context("missing QC signal chain")?
    {
        let at = block["at"].as_str().context("missing block address")?;
        reconstruction.require(
            Status::RequiresReference,
            format!("/blocks/{at}"),
            format!(
                "Model {} needs actual insertion defaults for omitted settings and scene values.",
                block["id"]
            ),
        );
        let values = &raw["blocks"][at];
        if values.get("bypass").is_none() {
            reconstruction.require(
                Status::RequiresReference,
                format!("/blocks/{at}/bypass"),
                "The initial bypass state is inherited at insertion.",
            );
        }
        // Never infer the controls of a catalog-only model from a similarly
        // named registered model. The block requirement still covers opaque fields.
        if block["catalog_derived"] != true {
            let id = serde_json::from_value(block["id"].clone())?;
            let discovery = tone::discover(Some(id), None)?;
            for control in discovery["models"][0]["controls"]
                .as_array()
                .context("missing control declarations")?
            {
                let key = control["key"].as_str().context("missing QC control key")?;
                if values["controls"].get(key).is_none()
                    && control["working_level"]["key"]
                        .as_str()
                        .is_none_or(|alias| values["controls"].get(alias).is_none())
                {
                    reconstruction.require(
                        Status::RequiresReference,
                        format!("/blocks/{at}/controls/{}", path_key(key)),
                        "The control's insertion value is not specified.",
                    );
                }
            }
        }
        for (key, reason) in block["draft_only"].as_object().into_iter().flatten() {
            reconstruction.require(
                Status::Partial,
                format!("/blocks/{at}/controls/{}", path_key(key)),
                format!("This catalog control is draft-only. {reason}"),
            );
        }
        if let Some(assets) = block["assets"].as_array() {
            for (i, asset) in assets.iter().enumerate() {
                reconstruction.require(
                    Status::RequiresAssets,
                    format!("/blocks/{at}/assets/{i}"),
                    format!("Provide and verify the named asset {asset} on the destination."),
                );
            }
        }
        if block["external_io_required"] == true {
            reconstruction.require(
                Status::RequiresReference,
                format!("/blocks/{at}"),
                "Verify the external I/O routing for this block.",
            );
        }
    }
    for mic in check["microphone_dependencies"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let at = mic["at"].as_str().context("missing microphone address")?;
        let control = mic["control"]
            .as_str()
            .context("missing microphone selector")?;
        reconstruction.require(
            Status::RequiresReference,
            format!("/blocks/{at}/controls/{}", path_key(control)),
            "Verify this selector against the cabinet's microphone menu.",
        );
    }
    let dependencies = json!({"firmware": check["firmware"], "models": check["signal_chain"],
        "catalog_sha256": check["catalog_sha256"], "microphones": check["microphone_dependencies"]});
    Ok(Parts {
        name: Some(
            check["name"]
                .as_str()
                .context("missing QC name")?
                .to_owned(),
        ),
        target: Target::Qc,
        configuration: Configuration::QcOverrides(Box::new(document)),
        destination: None,
        dependencies,
        inherited: check
            .get("default_scene")
            .map(|scene| BTreeMap::from([("/default_scene".into(), scene.clone())]))
            .unwrap_or_default(),
        reconstruction,
    })
}

fn h90_overrides(
    program: h90::tone::Tone,
    live: Option<Vec<h90::install::LiveChange>>,
    reconstruction: Reconstruction,
) -> Result<Parts> {
    let doc = serde_json::to_value(&program)?;
    let mut banks = BTreeMap::new();
    for side in ["a", "b"] {
        if let Some(bank) = doc.get(side) {
            banks.insert(
                side,
                json!({"algorithm": bank["algorithm"], "reference": bank["reference"]}),
            );
        }
    }
    Ok(Parts {
        name: doc["name"].as_str().map(str::to_owned),
        target: Target::H90,
        configuration: Configuration::H90Overrides {
            program: Box::new(program),
            live,
        },
        destination: None,
        dependencies: json!({"firmware":crate::firmware::H90,"effects":banks}),
        inherited: BTreeMap::new(),
        reconstruction,
    })
}

fn working(program: h90::tone::Tone) -> Result<Parts> {
    let doc = serde_json::to_value(&program)?;
    let mut reconstruction = Reconstruction::empty();
    for side in ["a", "b"] {
        if let Some(controls) = doc[side]["controls"].as_object() {
            for control in controls.keys() {
                reconstruction.require(
                    Status::RequiresSession,
                    format!("/{side}/controls/{}", path_key(control)),
                    "Apply this sparse edit only to its matching saved and working program.",
                );
            }
        }
    }
    h90_overrides(program, None, reconstruction)
}

fn references(doc: &Value, prefix: &str, reconstruction: &mut Reconstruction) {
    for side in ["a", "b"] {
        if doc[side].get("reference").is_some() {
            reconstruction.require(Status::RequiresReference, format!("{prefix}/{side}/reference"),
                "Retain the exact private library example for the inherited effect, program fields and assignments.");
        }
    }
}

fn draft(bytes: &[u8], raw: &Value, inputs: Inputs<'_>) -> Result<Parts> {
    let mut reconstruction = Reconstruction::empty();
    let report = if let Some(library) = inputs.h90_library {
        let report = library.draft(bytes, None)?;
        references(&report["definition"], "", &mut reconstruction);
        if report["requires_live_selector_exercise"] == true
            || report["requires_live_position_exercise"] == true
        {
            reconstruction.require(
                Status::RequiresSession,
                "",
                "Exercise the protected selector or measured position in its working selection.",
            );
        }
        report
    } else {
        for (side, path) in [("a", "/a/reference"), ("b", "/b/reference")] {
            if raw[side].get("reference").is_some() {
                return Err(MissingReference(
                    path,
                    "Supply the H90 native library to validate the requested reference.",
                )
                .into());
            }
        }
        let report = h90::tone::draft(bytes, inputs.h90_directory, None, false)?;
        if report["eligible_for_review"] == true {
            reconstruction.require(
                Status::Partial,
                "",
                "Review the draft as a standalone program before relying on its resolved settings.",
            );
        } else {
            let reason = report["review_blocker"]
                .as_str()
                .context("missing H90 draft blocker")?;
            for side in ["a", "b"] {
                if let Some(bank) = report["definition"].get(side) {
                    reconstruction.require(
                        Status::Partial,
                        format!("/{side}"),
                        format!(
                            "Cannot build this arrangement independently with {}. {reason}",
                            bank["algorithm"]
                        ),
                    );
                }
            }
        }
        report
    };
    h90_overrides(
        serde_json::from_value(report["definition"].clone())?,
        None,
        reconstruction,
    )
}

fn live(bytes: &[u8], mut raw: Value, inputs: Inputs<'_>) -> Result<Parts> {
    let live = h90::install::LiveTone::parse(bytes)?;
    let program = live.program_bytes()?;
    if let Some(library) = inputs.h90_library {
        let compiled = library.compile(&program, None)?;
        ensure!(
            compiled.report()["definition"] == serde_json::from_slice::<Value>(&program)?,
            "compilation changed the pinned H90 program"
        );
    }
    let mut reconstruction = Reconstruction::empty();
    references(&raw["program"], "/program", &mut reconstruction);
    let mut settings: Vec<h90::install::LiveChange> =
        serde_json::from_value(raw["settings"].take())?;
    // LiveTone has already rejected duplicate addresses. List order is not intent.
    settings.sort_by(|a, b| (a.side, &a.control).cmp(&(b.side, &b.control)));
    for (index, change) in settings.iter().enumerate() {
        reconstruction.require(
            Status::RequiresSession,
            format!("/settings/{index}"),
            format!(
                "Verify {}.{} against the selected working program.",
                change.side, change.control
            ),
        );
    }
    h90_overrides(
        serde_json::from_slice(&program)?,
        Some(settings),
        reconstruction,
    )
}
