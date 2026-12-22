//! End-to-end offline exercise of the same catalog, YAML and revision APIs
//! used by the CLI and MCP. Reports contain counts and catalog control keys,
//! never local file names or private asset identifiers.
use super::*;
mod coverage;
use crate::{
    source::Adjustment,
    tone::{Draft, DraftGrid, catalog_session},
};

struct Case {
    id: u32,
    block: Value,
    key: String,
    value: Value,
}

impl Case {
    fn adjustment(&self, col: usize) -> Adjustment {
        Adjustment {
            at: format!("R1C{col}"),
            control: self.key.clone(),
            value: self.value.clone(),
            scene: None,
        }
    }
}

// Exercise exact choices, dependent switches and table curves through
// authoring. Never suggest a write to the device from a declaration.
fn example(domain: &Domain<'_>) -> Value {
    match domain {
        Domain::Continuous { min, integer, .. } => json!(if *integer { min.ceil() } else { *min }),
        Domain::Switch => json!(true),
        Domain::Choice { choices, .. } => json!(choices[0]),
    }
}

fn initial(c: &Catalog, cases: &[Case]) -> Result<Draft> {
    let blocks = cases
        .iter()
        .enumerate()
        .map(|(i, case)| (format!("R1C{}", i + 1), &case.block))
        .collect::<BTreeMap<_, _>>();
    parse_blocks(c, blocks)
}

fn parse_blocks(c: &Catalog, blocks: impl Serialize) -> Result<Draft> {
    Draft::parse(
        &serde_json::to_vec(&json!({
            "format":"rigzen.tone","version":1,"name":"Catalog Test","blocks":blocks
        }))?,
        c,
    )
}

fn preview_id(report: &Value) -> Result<&str> {
    ensure!(
        report["can_apply"] == true && report["request_count"] == 0,
        "unexpected catalog simulation state"
    );
    report["preview_id"]
        .as_str()
        .context("missing simulation preview")
}

fn exercise(c: &Catalog, cases: &[Case], working: bool) -> Result<()> {
    let first = initial(c, cases)?;
    let mut grid = DraftGrid::default();
    let placement = grid.preview(&first)?;
    ensure!(
        placement["insertions"] == cases.len(),
        "incomplete draft placement"
    );
    let id = preview_id(&placement)?;
    grid.apply(&first, Some(id))?;
    let edits = cases
        .iter()
        .enumerate()
        .map(|(i, case)| case.adjustment(i + 1))
        .collect::<Vec<_>>();
    let revised = first.revise_many(c, &edits)?;
    let change = grid.preview(&revised)?;
    ensure!(
        change["insertions"] == 0
            && change["change_count"] == cases.len()
            && grid.apply(&revised, Some(id)).is_err()
            && grid.current()?.id()? == first.id()?,
        "incorrect sparse edits or stale preview accepted"
    );
    grid.apply(&revised, Some(preview_id(&change)?))?;
    let mut restored = DraftGrid::restore(&grid.snapshot()?, c)?;
    let parsed = Draft::parse(revised.yaml()?.as_bytes(), c)?;
    let repeated = restored.preview(&parsed)?;
    ensure!(
        parsed.id()? == revised.id()?
            && repeated["change_count"] == 0
            && repeated["insertions"] == 0
            && restored.apply(&parsed, Some(preview_id(&repeated)?))?["revision"] == 2,
        "YAML replay changed the draft"
    );
    ensure!(
        restored.save(&first, c).is_err(),
        "stale draft save succeeded"
    );
    let saved = restored.save(&parsed, c)?;
    ensure!(
        saved["draft_roundtrip_matches"] == true
            && saved["saved_on_device"] == false
            && saved["device_access"] == false
            && restored.save(&parsed, c).is_err()
            && restored.preview(&parsed).is_err(),
        "draft save or closure failed"
    );
    if working {
        check_plan(c, cases, &first, &revised, cases.len())?;
    }
    Ok(())
}

fn check_plan(
    c: &Catalog,
    cases: &[Case],
    first: &Draft,
    revised: &Draft,
    requests: usize,
) -> Result<()> {
    let result = catalog_session::rehearse(c, first, revised)?;
    let selectors = cases
        .iter()
        .filter_map(|case| case.block["assets"].as_array())
        .map(Vec::len)
        .sum::<usize>();
    ensure!(
        result["device_access"] == false
            && result["device_writes"] == 0
            && result["hardware_verified"] == false
            && result["saved_on_device"] == false
            && result["working_scope_checked"] == true
            && result["insertions"] == cases.len()
            && result["initial_requests"] == selectors
            && result["revision_requests"] == requests
            && result["repeat_requests"] == 0
            && result["collateral_rejected"] == true,
        "working planner rehearsal failed"
    );
    Ok(())
}

impl Catalog {
    // A second pass uses typed display values. Test one change per draft so
    // opposing dependencies (delay time vs sync note) do not cancel out.
    fn rehearse_extended(&self, case: &Case, session: &Value) -> Result<usize> {
        if session["shared_extended"] == 0 {
            return Ok(0);
        }
        let cases = std::slice::from_ref(case);
        let base = initial(self, cases)?;
        let detail = self.tone_models(Some(case.id))?;
        let info = &detail["models"][0]["catalog_session"];
        let controls = self.session_controls(&self.trial(case.id)?)?;
        let keys = info["extended_keys"]
            .as_array()
            .context("missing extended discovery")?;
        ensure!(
            keys.len() == session["shared_extended"],
            "extended discovery disagrees"
        );
        for key in keys {
            let trial = info["extended_trials"]
                .as_array()
                .context("missing QC trials")?
                .iter()
                .find(|t| t["key"] == *key && t["verified_edit"] == true)
                .context("unverified extended setting")?;
            let next = base.revise(
                self,
                "R1C1",
                key.as_str().context("invalid extended key")?,
                None,
                trial["value"].clone(),
            )?;
            let parsed = Draft::parse(next.yaml()?.as_bytes(), self)?;
            ensure!(
                parsed.id()? == next.id()?,
                "typed QC revision changed in YAML"
            );
            // Changing a time or note may require flipping either or both
            // switches. Each switch already in the requested mode costs zero.
            let field = controls
                .numeric
                .get(key.as_str().context("invalid extended key")?)
                .context("missing verified extended control")?;
            let requests = 1 + field.modes().filter(|(_, start, end)| start != end).count();
            let result = catalog_session::rehearse(self, &base, &parsed)?;
            ensure!(
                result["working_scope_checked"] == true
                    && result["device_access"] == false
                    && result["device_writes"] == 0
                    && result["revision_requests"] == requests
                    && result["repeat_requests"] == 0
                    && result["collateral_rejected"] == true,
                "extended control failed to converge on {key}, expected {requests} requests and got {}",
                result["revision_requests"]
            );
        }
        Ok(keys.len())
    }

    // The independently measured example is only one edit. Also exercise
    // every numeric key the assistant can request for this working model.
    // This is an offline encoder and synthetic readback check.
    fn rehearse_numeric(&self, case: &Case, compact: &Value) -> Result<usize> {
        let detail = self.tone_models(Some(case.id))?;
        let row = &detail["models"][0];
        let session = &row["catalog_session"];
        let keys = session["numeric_keys"]
            .as_array()
            .context("missing catalog numeric keys")?;
        ensure!(
            row["id"] == case.id
                && keys.len() == compact["shared_numeric"]
                && session["session_candidate"] == compact["session_candidate"],
            "compact and detailed discovery disagree"
        );
        if keys.is_empty() {
            ensure!(case.key == "bypass", "missing catalog edit");
            return Ok(0);
        }
        let trial = self.trial(case.id)?;
        let mut edits = Vec::with_capacity(keys.len());
        for key in keys {
            let p = trial
                .probes
                .iter()
                .find(|p| key == &p.key)
                .context("missing catalog probe for an advertised numeric key")?;
            let initial =
                row["isolated_test"]["insertion_defaults"][&p.key]["insertion_normalized"]
                    .as_f64()
                    .map(|v| v as f32)
                    .unwrap_or(p.expected);
            let display = if initial == p.target {
                p.declared
            } else {
                p.display
            };
            edits.push(Adjustment {
                at: "R1C1".into(),
                control: p.key.clone(),
                value: json!(display),
                scene: None,
            });
        }
        let cases = std::slice::from_ref(case);
        let base = initial(self, cases)?;
        let revised = base.revise_many(self, &edits)?;
        check_plan(self, cases, &base, &revised, edits.len())?;
        Ok(edits.len())
    }

    fn example_files(&self, id: u32, count: usize, working: bool) -> Result<Vec<String>> {
        let library = self
            .library()
            .context("provide a compatible --library for file loaders")?;
        let mut files = vec![];
        let mut cursor = None;
        loop {
            let page = library.query(Some(id), None, cursor)?;
            for row in page["results"].as_array().context("invalid library page")? {
                if row["unique"] != true {
                    continue;
                }
                // A unique inventory entry may contain an unsafe draft name
                // or exceed one selector report. Try the next compatible file.
                let name = row["name"].as_str().context("missing local file")?;
                let blocks = json!({"R1C1":{"id":id,"assets":vec![name;count]}});
                let Ok(draft) = parse_blocks(self, blocks) else {
                    continue;
                };
                if working && catalog_session::Start::validate_request(&draft, self).is_err() {
                    continue;
                }
                files.push(name.to_owned());
                if files.len() == count {
                    return Ok(files);
                }
            }
            let Some(next) = page["next_after"].as_u64() else {
                break;
            };
            cursor = Some(next.try_into()?);
        }
        ensure!(
            !files.is_empty(),
            "need an unambiguous compatible file for model {id}"
        );
        files.resize(count, files[0].clone());
        Ok(files)
    }

    fn regression_case(&self, id: u32, spec: &Spec<'_>, session: Option<&Value>) -> Result<Case> {
        let (key, value) = if let Some(session) = session {
            // Use the exact example the assistant can discover. An internal
            // encoder alone cannot demonstrate a usable authoring path.
            let candidate = &session["session_candidate"];
            ensure!(
                session["eligible"] == true
                    && candidate["verified_edit"] == true
                    && candidate["observed_default"] == true
                    && candidate["required_assets"] == spec.assets.as_ref().map_or(0, |a| a.count),
                "need matching isolated edit evidence for QC model {id}"
            );
            (
                candidate["control"]
                    .as_str()
                    .context("missing change")?
                    .to_owned(),
                candidate["value"].clone(),
            )
        } else {
            // Draft bypass is a document setting. It is never used here to infer
            // whether a physical bypass command is supported.
            ("bypass".into(), json!(true))
        };
        let mut block = json!({"id":id});
        if let Some(required) = &spec.assets {
            block["assets"] = json!(self.example_files(id, required.count, session.is_some())?);
        }
        let case = Case {
            id,
            block,
            key,
            value,
        };
        let draft = initial(self, std::slice::from_ref(&case))?;
        ensure!(
            draft
                .revise(self, "R1C1", "__unknown__", None, json!(true))
                .is_err(),
            "unknown setting accepted"
        );
        for field in spec.fields.iter().flatten() {
            // An ambiguous mode needs an explicit choice from the caller.
            // Pick a synthetic example here only. Real drafts never infer it.
            let mode = field
                .requires_one_of
                .as_ref()
                .map(|menu| draft.revise(self, "R1C1", &menu.control, None, json!(menu.values[0])))
                .transpose()?;
            let sample = mode.as_ref().unwrap_or(&draft);
            let revision = sample.revise(self, "R1C1", &field.key, None, example(&field.domain))?;
            let reparsed = Draft::parse(revision.yaml()?.as_bytes(), self)?;
            ensure!(
                revision.id()? == reparsed.id()?
                    && revision.id()? != sample.id()?
                    && sample
                        .revise(self, "R1C1", &field.key, None, json!([]))
                        .is_err(),
                "generated control failed validation or YAML round trip"
            );
        }
        Ok(case)
    }

    /// Supplying trial folders is an all-model assertion. A partially
    /// covered catalog cannot silently downgrade to a draft-only success.
    pub fn regression(&self, expect_models: usize, working: bool) -> Result<Value> {
        let models = self
            .0
            .definitions
            .models
            .keys()
            .copied()
            .filter_map(|id| match self.classify(id) {
                Ok(spec) if spec.role == Role::Cell => Some(Ok((id, spec))),
                Err("registry_conflict") => {
                    Some(Err(anyhow::anyhow!("registry conflict on QC model {id}")))
                }
                _ => None,
            })
            .collect::<Result<Vec<_>>>()?;
        ensure!(
            expect_models > 0 && models.len() == expect_models,
            "expected {expect_models} QC grid models, found {}",
            models.len()
        );
        let discovery = self.tone_models(None)?;
        let mut cells = discovery["models"]
            .as_array()
            .context("missing discovery")?
            .iter()
            .filter(|m| m["role"] == "cell")
            .collect::<Vec<_>>();
        ensure!(cells.len() == models.len(), "QC discovery count differs");
        cells.sort_unstable_by_key(|row| row["id"].as_u64());
        let mut controls = 0;
        let mut loaders = 0;
        let mut bypass = 0;
        let mut numeric = 0;
        let mut coverage = coverage::Report::default();
        let mut extended = 0;
        let mut candidates = 0;
        let mut cases = Vec::with_capacity(models.len());
        for ((id, spec), cell) in models.into_iter().zip(cells) {
            ensure!(cell["id"] == id, "QC discovery differs at model {id}");
            candidates += cell["catalog_session"]["extended_candidates"]
                .as_u64()
                .unwrap_or_default();
            let session = working.then_some(&cell["catalog_session"]);
            coverage.record(self, id, &cell["catalog_session"])?;
            let case = self
                .regression_case(id, &spec, session)
                .with_context(|| format!("offline authoring failed for QC model {id}"))?;
            exercise(self, std::slice::from_ref(&case), working)
                .with_context(|| format!("offline regression failed for QC model {id}"))?;
            if let Some(info) = session {
                extended += self
                    .rehearse_extended(&case, info)
                    .with_context(|| format!("typed QC regression failed for model {id}"))?;
                numeric += self
                    .rehearse_numeric(&case, info)
                    .with_context(|| format!("numeric rehearsal failed for QC model {id}"))?;
            }
            controls += spec.fields.as_ref().map_or(0, Vec::len);
            loaders += usize::from(spec.assets.is_some());
            bypass += usize::from(case.key == "bypass");
            cases.push(case);
        }
        // Interleave distant model families to catch binding and ordering mistakes.
        cases.sort_by_key(|case| case.id.reverse_bits());
        let mut mixed = 0;
        for group in cases.chunks(8).filter(|group| group.len() > 1) {
            exercise(self, group, working)
                .with_context(|| format!("mixed QC grid {} failed", mixed + 1))?;
            mixed += 1;
        }
        ensure!(
            !working || coverage.rehearsable_controls() == numeric,
            "numeric coverage and working rehearsal disagree"
        );
        Ok(json!({
            "format":"rigzen.qc.regression","version":1,"firmware":self.0.firmware,
            "grid_models":cases.len(),"generated_controls":controls,"file_loaders":loaders,
            "draft_roundtrips":cases.len() + mixed,"mixed_grids":mixed,
            "working_plans":if working {cases.len()}else{0},
            "working_mixed_grids":if working {mixed}else{0},
            "numeric_working_revisions":if working {cases.len()-bypass}else{0},
            "bypass_working_revisions":if working {bypass}else{0},
            "rehearsed_numeric_controls":numeric, "numeric_coverage":coverage,
            "extended_candidates":candidates, "rehearsed_extended_controls":extended,
            "device_access":false,"device_writes":0,"hardware_verified":false,"saved_on_device":false
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::qc::{
        assets::{Asset, AssetLibrary, Kind},
        source::repository::{
            Measurement,
            tests::{loader_catalog, verification_catalog},
        },
    };

    #[test]
    fn all_models_are_required_and_unmeasured_drafts_cannot_prove_working_support() -> Result<()> {
        let book = Catalog::import(&verification_catalog(), COROS)?;
        let report = book.regression(2, false)?;
        assert_eq!(report["grid_models"], 2);
        assert_eq!(report["mixed_grids"], 1);
        assert_eq!(report["draft_roundtrips"], 3);
        assert_eq!(report["working_plans"], 0);
        assert_eq!(report["rehearsed_numeric_controls"], 0);
        let scope = &report["numeric_coverage"];
        assert_eq!(scope["numeric_controls"], 1);
        assert_eq!(scope["measured_insertion_defaults"], 0);
        assert_eq!(scope["adjusted_and_reversed"], 0);
        assert_eq!(scope["unverified_adjustments"], 1);
        assert_eq!(scope["scene_trials"], 0);
        let first = &scope["models"][0];
        assert_eq!(first["id"], 37);
        assert_eq!(first["unverified_keys"], json!(["Level (dB)"]));
        assert_eq!(first["unmeasured_keys"], first["unverified_keys"]);
        assert_eq!(scope["models"][1]["id"], 38);
        assert_eq!(scope["models"][1]["numeric_controls"], 0);
        assert_eq!(book.unverified_numeric_keys(37)?, ["Level (dB)"]);
        assert!(book.unverified_numeric_keys(38)?.is_empty());
        assert!(book.unverified_numeric_keys(99999).is_err());
        assert_eq!(report["hardware_verified"], false);
        assert!(book.regression(1, false).is_err());
        assert!(book.regression(3, false).is_err());
        assert!(book.regression(2, true).is_err());
        assert!(
            Catalog::import(&loader_catalog(), COROS)?
                .regression(1, false)
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn file_loader_rehearses_all_exposed_keys_without_disclosing_library_entries() -> Result<()> {
        let mut book = Catalog::from_target(&loader_catalog())?;
        let target = book.target_sha()?;
        let unit = crate::digest(b"synthetic");
        let observation = Measurement {
            defaults: (0..5)
                .map(|i| {
                    (
                        format!("Level{i} (dB)"),
                        json!({"index":i,"insertion_normalized":0.5}),
                    )
                })
                .collect(),
            settings: [("Level0 (dB)".into(), json!({"index":0}))].into(),
            bypass: false,
        };
        book.add_observations(&target, &unit, [(14000, observation)].into())?;
        assert!(book.regression(1, true).is_err());
        let file = |key: &str, name: &str| Asset {
            kind: Kind::CaptureV1,
            key: key.repeat(64),
            name: name.into(),
            factory: true,
        };
        let files = AssetLibrary::new(
            unit,
            target,
            vec![
                file("b", "A/path"),
                file("c", &"B".repeat(128)),
                file("a", "Example File"),
            ],
        )?;
        let measured = book.with_library(&files.encode()?)?;
        assert_eq!(measured.regression(1, false)?["file_loaders"], 1);
        let report = measured.regression(1, true)?;
        assert_eq!(report["file_loaders"], 1);
        assert_eq!(report["numeric_working_revisions"], 1);
        assert_eq!(report["rehearsed_numeric_controls"], 5);
        let scope = &report["numeric_coverage"];
        assert_eq!(
            scope["numeric_controls"],
            report["rehearsed_numeric_controls"]
        );
        assert_eq!(scope["measured_insertion_defaults"], 5);
        assert_eq!(scope["adjusted_and_reversed"], 1);
        assert_eq!(scope["unverified_adjustments"], 4);
        let pending = measured.unverified_numeric_keys(14000)?;
        assert_eq!(
            pending,
            ["Level1 (dB)", "Level2 (dB)", "Level3 (dB)", "Level4 (dB)"]
        );
        assert_eq!(scope["models"][0]["unverified_keys"], json!(pending));
        assert_eq!(scope["models"][0]["unmeasured_keys"], json!([]));
        assert_eq!(report["hardware_verified"], false);
        assert!(!report.to_string().contains("Example File"));
        assert!(!report.to_string().contains(&"a".repeat(64)));
        Ok(())
    }
}
