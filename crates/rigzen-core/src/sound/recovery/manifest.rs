use super::*;

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Encoding {
    Source,
    PortableProgram,
    Overrides,
}

impl Needs {
    pub(super) fn add(
        &mut self,
        sound: &SoundDefinition,
        catalog: Option<&qc::Catalog>,
        plan: &mut Plan,
        collection: bool,
    ) -> Result<()> {
        let key = &sound.logical_id.0;
        let mut member = json!({"revision":sound.revision,"target":sound.target,
            "standalone_status":sound.reconstruction.status,
            "offline_build_sha256":sound.reconstruction.native_sha256,
            "destination":sound.destination,"inherited":sound.inherited,
            "deployment_blockers":sound.reconstruction.deployment_blockers});
        // A standalone QC member with an external PC is resolved by the
        // collection's checked pairing. No other external link is waived.
        let requirements: Vec<_> = sound
            .reconstruction
            .requirements
            .iter()
            .filter(|r| {
                !(collection
                    && r.path == "/qc/midi/on_load"
                    && r.status == Status::RequiresReference)
            })
            .collect();
        if !requirements.is_empty() {
            plan.block(format!(
                "Resolve the listed reconstruction requirements for {key}."
            ));
        }
        member["requirements"] = json!(requirements);
        match &sound.configuration {
            Configuration::Resolved(config) => {
                member["midi_link"] = json!(config.link);
                if let Some(q) = &config.qc {
                    let data = q.recovery_requirements(&mut self.models, &mut self.cells);
                    if let Err(e) = crate::firmware::check_qc_tags(&data["provenance"]) {
                        plan.block(format!("Review QC firmware provenance for {key} ({e}). Preserve the source tags."));
                    }
                    for id in data["blocks"]
                        .as_object()
                        .unwrap()
                        .values()
                        .filter_map(|block| block["id"].as_u64())
                    {
                        if qc::source::asset_loader(id as u32).is_ok() {
                            plan.block(format!("Resolve the missing logical asset identities on QC loader {id} in {key}."));
                        }
                    }
                    member["qc"] = data;
                }
                for (role, program) in [("h90", &config.h90), ("manual_h90", &config.manual_h90)] {
                    if let Some(program) = program {
                        member[role] =
                            self.program(serde_json::to_value(program)?, Encoding::Source)?;
                    }
                }
            }
            Configuration::H90Program(p) => {
                member["h90"] =
                    self.program(serde_json::to_value(p)?, Encoding::PortableProgram)?;
            }
            Configuration::H90Overrides { program, live } => {
                member["h90"] =
                    self.program(serde_json::to_value(program)?, Encoding::Overrides)?;
                member["h90"]["live_settings"] = json!(live);
                plan.block(format!(
                    "Resolve the H90 overrides in {key} into a standalone program."
                ));
            }
            Configuration::QcOverrides(doc) => {
                let deps = &sound.dependencies;
                if let Some(hash) = deps["catalog_sha256"].as_str() {
                    ensure!(
                        catalog.map(qc::Catalog::draft_sha) == Some(hash),
                        "supply the matching QC catalog for this draft"
                    );
                }
                let raw = serde_json::to_value(doc)?;
                let mut blocks = BTreeMap::new();
                for row in deps["models"].as_array().context("missing QC models")? {
                    let at = row["at"].as_str().context("missing QC address")?;
                    let id = serde_json::from_value::<u32>(row["id"].clone())?;
                    let b = &raw["blocks"][at];
                    ensure!(b["id"] == id, "QC dependency differs from its block");
                    self.models.insert(id);
                    self.cells.insert(id);
                    let mut assets = vec![];
                    if let Some(names) = b["assets"].as_array() {
                        let loader = qc::source::asset_loader(id).ok();
                        if let Some((kind, count)) = loader {
                            let expected = if kind == Kind::Ir {
                                "impulse_response"
                            } else {
                                "neural_capture"
                            };
                            ensure!(
                                names.len() == count && row["required_assets"]["kind"] == expected,
                                "inconsistent kind or channel count for QC loader {id}"
                            );
                        } else {
                            plan.block(format!("Identify the asset type and generation of unreviewed QC loader {id} in {key}."));
                        }
                        for (i, name) in names.iter().enumerate() {
                            let name = name.as_str().context("missing QC asset name")?;
                            let kind = if let Some((kind, _)) = loader {
                                self.assets.insert((kind, name.to_owned(), id));
                                json!(kind)
                            } else {
                                row["required_assets"]["kind"].clone()
                            };
                            assets.push(json!({"kind":kind,"channel":i+1,"name":name}));
                        }
                    }
                    blocks.insert(
                        at,
                        json!({"id":id,"name":row["model"],"assets":assets,
                        "controls":b["controls"],"latch":b["latch"],"sidechain":b["sidechain"],
                        "external_io_required":row["external_io_required"]==true}),
                    );
                }
                member["qc"] = json!({"blocks":blocks,"routing":doc.recovery_routing(&mut self.models),
                    "microphones":deps["microphones"],"catalog_sha256":deps["catalog_sha256"]});
            }
        }
        ensure!(
            self.members.insert(key.clone(), member).is_none(),
            "duplicate sound key"
        );
        Ok(())
    }

    // Project the three validated H90 encodings. The object form has a
    // native code and ordered fields, not an invented product/version pair.
    fn program(&mut self, doc: Value, construction: Encoding) -> Result<Value> {
        let mut sides = BTreeMap::new();
        let mut pair = ["Thru".to_owned(), "Thru".to_owned()];
        for (i, side) in ["a", "b"].into_iter().enumerate() {
            let bank = &doc[side];
            if bank.is_null() && doc["mode"] == "working" {
                continue;
            }
            let data = if construction == Encoding::Source {
                &bank["algorithm"]
            } else {
                bank
            };
            let name = if construction == Encoding::Source {
                &data["name"]
            } else {
                &data["algorithm"]
            };
            if !data.is_null() {
                pair[i] = name
                    .as_str()
                    .context("missing H90 algorithm name")?
                    .to_owned();
            }
            self.algorithms.insert(pair[i].clone());
            let controls = &data["controls"];
            let keys = controls
                .as_object()
                .into_iter()
                .flat_map(|m| m.keys())
                .collect::<BTreeSet<_>>();
            let field = |key: &str, other: &str| data.get(key).unwrap_or(&controls[other]).clone();
            sides.insert(side,json!({"name":pair[i],"code":data["code"],"version":field("version","version"),
                "product":field("product","product_id"),"control_keys":keys,
                "reference":data["reference"],"assignments":data["assignments"],"objects":data["objects"],
                "properties":bank["properties"],"settings":bank["settings"]}));
        }
        if sides.len() == 2 {
            self.pairs.insert(pair);
        }
        Ok(
            json!({"construction":construction,"routing":doc["routing"],"sides":sides,
            "program":doc["program"],"assignment_targets":doc["targets"]}),
        )
    }
}
