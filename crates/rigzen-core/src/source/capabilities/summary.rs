//! Collection-level grouping of compiler decisions. Only read the checked
//! projection. Never accept this report as input to a writer.
use super::*;
use std::collections::BTreeSet;

fn rows(v: &Value) -> Result<&serde_json::Map<String, Value>> {
    v.as_object().context("missing capability rows")
}

fn list(v: &Value) -> Result<&Vec<Value>> {
    v.as_array().context("missing capability list")
}

fn count(v: &Value) -> Result<u64> {
    v.as_u64().context("invalid capability count")
}

#[derive(Default, Serialize)]
struct GridModel<'a> {
    name: Option<&'a str>,
    positions: BTreeMap<&'a str, Vec<&'a str>>,
    unverified_scene_bypass: BTreeMap<&'a str, Vec<&'a str>>,
    windows_insertion_readback: bool,
}

#[derive(Default, Serialize)]
struct Protection<'a> {
    occurrences: usize,
    by_build: BTreeMap<&'a str, usize>,
    model_controls: BTreeMap<u64, BTreeSet<u64>>,
}

#[derive(Default)]
struct Grid<'a> {
    blocks: usize,
    protection: BTreeMap<&'a str, Protection<'a>>,
    models: BTreeMap<u64, GridModel<'a>>,
    grid_controls: BTreeMap<&'a str, u64>,
    other_controls: BTreeMap<&'a str, u64>,
}

impl<'a> Grid<'a> {
    fn collect(&mut self, key: &'a str, preset: &'a Value) -> Result<Value> {
        let mut blocks = 0;
        let mut observed = 0;
        let mut editable = 0;
        let mut controls = 0;
        for (address, p) in rows(&preset["models"])? {
            let totals = if p["grid_block"].as_bool().context("invalid block role")? {
                let id = count(&p["model"])?;
                let inserted = p["windows_insertion_readback"]
                    .as_bool()
                    .context("missing insertion scope")?;
                let entry = self.models.entry(id).or_insert_with(|| GridModel {
                    name: p["name"].as_str(),
                    windows_insertion_readback: inserted,
                    ..Default::default()
                });
                entry.positions.entry(key).or_default().push(address);
                if p["bypass"]["scene_assigned"] == true && p["bypass"]["build"] == false {
                    entry
                        .unverified_scene_bypass
                        .entry(key)
                        .or_default()
                        .push(address);
                }
                let mut protected = 0;
                for (reason, methods) in rows(&p["protected_by_reason"])? {
                    let group = self.protection.entry(reason).or_default();
                    for (method, fields) in rows(methods)? {
                        let indices = list(fields)?;
                        group.occurrences += indices.len();
                        protected += indices.len();
                        *group.by_build.entry(method).or_default() += indices.len();
                        let controls = group.model_controls.entry(id).or_default();
                        for index in indices {
                            controls.insert(count(index)?);
                        }
                    }
                }
                ensure!(
                    protected as u64 == count(&p["counts"]["protected"])?,
                    "incomplete QC protection report"
                );
                blocks += 1;
                observed += usize::from(inserted);
                controls += count(&p["counts"]["controls"])?;
                editable += count(&p["counts"]["editable"])?;
                &mut self.grid_controls
            } else {
                &mut self.other_controls
            };
            for (field, v) in rows(&p["counts"])? {
                *totals.entry(field).or_default() += count(v)?;
            }
        }
        self.blocks += blocks;
        Ok(
            json!({"blocks":blocks,"controls":controls,"editable":editable,
            "blocks_with_windows_insertion_readback":observed}),
        )
    }
}

impl CollectionReview {
    pub fn coverage_summary(&self) -> Result<Value> {
        let report = self.capabilities(true)?;
        let mut summary = base(true);
        summary["format"] = json!("rigzen.collection-coverage");
        summary["collection_sha256"] = report["collection_sha256"].clone();
        summary["factory_defaults_verified"] = json!(false);
        summary["firmware_blockers"] = report["firmware"]["blockers"].clone();

        // Section names may themselves contain dots and slashes. Match
        // the exact member before the final reason, never a key prefix.
        let mut firmware = BTreeMap::<&str, Vec<&str>>::new();
        for b in list(&report["firmware"]["blockers"])? {
            let (member, reason) = b
                .as_str()
                .and_then(|s| s.rsplit_once('.'))
                .context("invalid firmware blocker")?;
            ensure!(
                report["firmware"]["sections"].get(member).is_some(),
                "unattributed firmware blocker"
            );
            firmware.entry(member).or_default().push(reason);
        }

        let mut programs = BTreeMap::new();
        let mut layouts = BTreeMap::<String, Vec<u64>>::new();
        let mut blocked = BTreeSet::new();
        let mut controls = 0;
        let mut assignments = 0;
        let mut editable_assignments = 0;
        let mut variable_assignments = 0usize;
        let mut with_readback = 0usize;
        for (k, p) in rows(&report["programs"])? {
            let slot = k.parse::<u64>()?;
            let profile = firmware
                .get(format!("programs/{k}").as_str())
                .cloned()
                .unwrap_or_default();
            if !profile.is_empty() || !list(&p["creation_blockers"])?.is_empty() {
                blocked.insert(slot);
            }
            let a = p["sides"]["A"]["algorithm"]
                .as_str()
                .context("missing H90 A")?;
            let b = p["sides"]["B"]["algorithm"]
                .as_str()
                .context("missing H90 B")?;
            let route = p["routing"].as_str().context("missing H90 route")?;
            let layout = format!("{a} / {b} ({route})");
            layouts.entry(layout.clone()).or_default().push(slot);
            let mut editable = 0usize;
            let mut variable = 0usize;
            for side in rows(&p["sides"])?.values() {
                for item in list(&side["assignments"])? {
                    editable += usize::from(!list(&item["source_edit_fields"])?.is_empty());
                    let address = item["address"].as_str().context("invalid H90 assignment")?;
                    variable +=
                        usize::from(rows(&p["variation_assignment_forms"])?.contains_key(address));
                }
            }
            controls += count(&p["control_count"])?;
            assignments += count(&p["assignment_count"])?;
            editable_assignments += editable;
            variable_assignments += variable;
            with_readback += usize::from(p["windows_creation_readback_for_layout"] == true);
            programs.insert(
                slot,
                json!({"layout":layout,"users":p["users"],"controls":p["control_count"],
                "assignments":p["assignment_count"],"assignments_with_editable_fields":editable,"assignments_with_variations":variable,
                "firmware_blockers":profile,"creation_blockers":p["creation_blockers"],
                "windows_creation_readback_for_layout":p["windows_creation_readback_for_layout"],
                "windows_working_readback_for_layout":p["windows_working_readback_for_layout"]}),
            );
        }
        for slots in layouts.values_mut() {
            slots.sort_unstable();
        }
        summary["h90"] = json!({"programs":programs,"count":programs.len(),"slots_by_layout":layouts,
            "controls":controls,"assignments":assignments,"assignments_with_editable_fields":editable_assignments,"assignments_with_variations":variable_assignments,
            "blocked_creations":blocked,"without_creation_blockers":programs.len()-blocked.len(),
            "programs_with_windows_creation_readback_for_layout":with_readback});

        let mut grid = Grid::default();
        let mut presets = BTreeMap::new();
        let mut clear = Vec::new();
        let mut gaps = Vec::new();
        for (key, p) in rows(&report["presets"])? {
            let profile = firmware
                .get(format!("presets/{key}").as_str())
                .cloned()
                .unwrap_or_default();
            let mut missing = BTreeMap::new();
            for role in ["on_preset_load", "manual"] {
                let link = &p["pairings"][role];
                if !link.is_null() {
                    let slot = count(&link["slot"])?;
                    ensure!(programs.contains_key(&slot), "missing H90 dependency");
                    if blocked.contains(&slot) {
                        missing.insert(role, slot);
                    }
                }
            }
            if profile.is_empty() && list(&p["install_blockers"])?.is_empty() && missing.is_empty()
            {
                clear.push(key);
            } else {
                gaps.push(key);
            }
            let blocks = grid.collect(key, p)?;
            let mut row = json!({"workflow":p["install_workflow"],"grid":blocks,"all_controls":p["counts"],
                "pairings":p["pairings"],"route":p["route"]["profile"],"routing_issues":p["route"]["issues"],
                "stomp_blockers":p["stomp_blockers"],"install_blockers":p["install_blockers"],
                "firmware_blockers":profile,"blocked_h90_creations":missing});
            if p["stored_port_trial"].is_object() {
                row["stored_port_trial"] = p["stored_port_trial"].clone();
            }
            presets.insert(key, row);
        }
        summary["qc"] = json!({"presets":presets,"count":presets.len(),"without_source_blockers":clear,
            "with_source_blockers":gaps,"blocks":grid.blocks,"distinct_grid_models":grid.models.len(),
            "grid_models":grid.models,"grid_protection":grid.protection,"grid_controls":grid.grid_controls,"lane_and_tempo_controls":grid.other_controls});
        Ok(summary)
    }
}
