//! A deliberately narrow structural trace for common full-size QC
//! layouts. Unsupported routes can still be reconstructed, but a successful
//! byte comparison is not evidence that their signal paths were understood.
use super::super::{Definition, Model, Row, States};
use crate::qc::SCENES;
use anyhow::{Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

// Only these port tuples have known, sparse port operations. A serial
// study can exercise the same port pair without adding a split or mixer.
type Ports = [(u32, u32); 4];
const SINGLE: Ports = [(1, 19), (0, 0), (0, 0), (0, 0)];
pub(super) const LINKED: Ports = [(1, 16), (0, 0), (7, 19), (0, 0)];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StudyLayout {
    SingleRow,
    LinkedSerial,
}

impl StudyLayout {
    pub(super) fn ports(self) -> Ports {
        match self {
            Self::SingleRow => SINGLE,
            Self::LinkedSerial => LINKED,
        }
    }

    /// Derive only a disposable test layout. Never edit the original rows
    /// or copy its split points, inputs, outputs, stomps, scene data or MIDI.
    pub(super) fn fixture(self, source: &Definition, blank: &Definition) -> Result<Definition> {
        ensure!(
            split(&blank.rows[0]) == Some((-1, -1))
                && split(&blank.rows[2]) == Some((-1, -1))
                && blank.rows[1].split_points.is_empty()
                && blank.rows[3].split_points.is_empty(),
            "expected a neutral QC layout"
        );
        let mut result = blank.clone();
        for (i, (input, output)) in self.ports().into_iter().enumerate() {
            let row = &mut result.rows[i];
            row.input_port = input;
            row.output_port = output;
            row.cells.clone_from(&source.rows[i].cells);
            ensure!(
                input != 0 || !populated(row),
                "study layout cannot include row {}",
                i + 1
            );
            ensure!(
                input == 0 || populated(row),
                "study layout needs a model on row {}",
                i + 1
            );
        }
        let trace = audit(&result);
        ensure!(
            trace["status"] == "traced" && trace["profile"] == json!(self),
            "study layout cannot isolate this grid"
        );
        Ok(result)
    }
}

/// Show row-local facts without inferring signal flow from a partial
/// match. In particular a row carrying an output but no input still has
/// stored routing. It must not silently become a disabled lane.
pub(super) fn row_inventory(d: &Definition) -> Value {
    let mut rows = Vec::new();
    for (i, row) in d.rows.iter().enumerate() {
        let mut cells = Vec::new();
        let mut active = BTreeMap::new();
        for scene in SCENES {
            let mut enabled = vec![];
            for (c, slot) in row.cells.iter().enumerate() {
                let Some(cell) = slot else { continue };
                let at = location(i, c);
                if scene == 'A' {
                    cells.push(at.clone());
                }
                if !state(&cell.bypass, scene) {
                    enabled.push(at);
                }
            }
            active.insert(scene, enabled);
        }
        rows.push(
            json!({"row":i+1,"input_port":row.input_port,"output_port":row.output_port,
            "split_points":row.split_points,"cells":cells,"enabled_by_scene":active,
            "output_without_input":row.input_port==0 && row.output_port!=0}),
        );
    }
    let alternatives = [StudyLayout::SingleRow, StudyLayout::LinkedSerial]
        .into_iter()
        .filter(|shape| {
            d.rows
                .iter()
                .zip(shape.ports())
                .all(|(row, (input, _))| populated(row) == (input != 0))
        })
        .map(|shape| {
            let differences = d
                .rows
                .iter()
                .zip(shape.ports())
                .enumerate()
                .filter(|(_, (r, to))| ports(r) != *to)
                .map(|(i, (r, to))| json!({"row":i+1,"source":ports(r),"study":to}))
                .collect::<Vec<_>>();
            json!({"layout":shape,"port_differences":differences,"copies_source_settings":false,
                "routing_equivalence_verified":false,"requires_reviewed_blank":true})
        })
        .collect::<Vec<_>>();
    json!({"rows":rows,"study_shapes_by_occupied_row":alternatives,
        "scope":"stored_rows_and_bypass_only","signal_flow_inferred":false})
}

fn state<T>(table: &States<T>, scene: char) -> &T {
    match table {
        States::Shared(v) => v,
        States::Scenes(all) => &all[&scene],
    }
}

fn param(m: &Model, i: usize, scene: char) -> Option<&Value> {
    m.parameters.get(i).map(|p| state(&p.values, scene))
}

fn populated(row: &Row) -> bool {
    row.cells.iter().any(Option::is_some)
}

fn ports(r: &Row) -> (u32, u32) {
    (r.input_port, r.output_port)
}

fn split(row: &Row) -> Option<(i32, i32)> {
    match row.split_points.as_slice() {
        [p] => Some((p.split, p.mix)),
        _ => None,
    }
}

pub(super) fn check_balance(row: &Row, scene: char) -> bool {
    let Some(simple) = row.splitter.as_ref() else {
        return false;
    };
    let Some(combined) = row.combined_splitter.as_ref() else {
        return false;
    };
    let Some(mixer) = row.mixer.as_ref() else {
        return false;
    };
    let eq = |m: &Model, n, expected: Value| param(m, n, scene) == Some(&expected);
    simple.id == 10002
        && combined.id == 10004
        && mixer.id == 11000
        && eq(simple, 0, json!(5.0))
        && eq(simple, 1, json!("Normal"))
        && eq(combined, 0, json!("Balance"))
        && eq(combined, 1, json!("Normal"))
        && eq(combined, 2, json!(5.0))
        && eq(combined, 6, json!("Regular"))
        && eq(mixer, 6, json!({"float_value":0.0}))
}

fn location(r: usize, c: usize) -> String {
    format!("R{}C{}", r + 1, c + 1)
}

pub(super) fn audit(d: &Definition) -> Value {
    let [first, second, upper, lower] = &d.rows;
    let mut issues = Vec::<String>::new();
    let linked = ports(first) == LINKED[0] && ports(upper) == LINKED[2];
    let serial = linked
        && split(upper) == Some((-1, -1))
        && populated(first)
        && populated(upper)
        && !populated(lower);
    let parallel = linked && !serial;
    let straight = ports(first) == SINGLE[0] && ports(upper) == SINGLE[2] && !populated(upper);
    if !linked && !straight {
        issues.push("unrecognized_input_or_output_path".into());
    }
    if ports(second) != (0, 0) || populated(second) {
        issues.push("second_row_in_use".into());
    }
    if ports(lower) != (0, 0) {
        issues.push("independent_lower_lane_port".into());
    }
    if !second.split_points.is_empty()
        || !lower.split_points.is_empty()
        || split(first) != Some((-1, -1))
    {
        issues.push("unexpected_additional_split".into());
    }
    if serial
        && d.rows
            .iter()
            .any(|r| r.split_bypass.iter().chain(&r.mix_bypass).any(|v| *v))
    {
        issues.push("unexpected_serial_mix_bypass".into());
    }
    let points = split(upper);
    let bounds = match points {
        Some((s, m)) if parallel && (0..8).contains(&s) && (s + 1..8).contains(&m) => {
            Some((s as usize, m as usize))
        }
        Some((-1, -1)) if (straight || serial) && !populated(lower) => None,
        _ => {
            issues.push("unresolved_split_or_merge".into());
            None
        }
    };
    let mut before = Vec::new();
    let mut branch_a = Vec::new();
    let mut branch_b = Vec::new();
    let mut after = Vec::new();
    let mut scenes = BTreeMap::new();
    let mut ports_by_row = vec![];
    for (r, row) in d.rows.iter().enumerate() {
        ports_by_row.push(ports(row));
        for (c, cell) in row.cells.iter().enumerate() {
            let Some(cell) = cell else { continue };
            let at = location(r, c);
            if cell.model.sidechain_sink == Some(true) || cell.model.sidechain_source == Some(true)
            {
                issues.push(format!("{at}.sidechain"));
            }
            match (r, bounds) {
                (0, _) => before.push(at),
                (2, None) if serial => before.push(at),
                (2, Some((start, _))) if c < start => before.push(at),
                (2, Some((_, end))) if c > end => after.push(at),
                (2, Some(_)) => branch_a.push(at),
                (3, Some((start, end))) if (start..=end).contains(&c) => branch_b.push(at),
                _ => issues.push(format!("{at}.outside_traced_paths")),
            }
        }
    }
    if parallel && (branch_a.is_empty() || branch_b.is_empty()) {
        issues.push("empty_parallel_branch".into());
    }
    for (i, scene) in SCENES.into_iter().enumerate() {
        let mut bypassed = vec![];
        let mut assigned = BTreeMap::new();
        let mut changes = Vec::new();
        for (r, row) in d.rows.iter().enumerate() {
            let mut visit = |at: String, m: &Model| {
                for p in &m.parameters {
                    if matches!(p.values, States::Scenes(_)) {
                        assigned.insert(
                            format!("{at}.param[{}]", p.index),
                            json!({"name":p.name,"unit":p.unit,"value":state(&p.values,scene)}),
                        );
                    }
                }
            };
            for (c, cell) in row.cells.iter().enumerate() {
                let Some(cell) = cell else { continue };
                let at = location(r, c);
                if *state(&cell.bypass, scene) {
                    bypassed.push(at.clone());
                }
                visit(at, &cell.model);
            }
            for (role, m) in [
                ("input", Some(&row.input)),
                ("output", Some(&row.output)),
                ("splitter", row.splitter.as_ref()),
                ("combined", row.combined_splitter.as_ref()),
                ("mixer", row.mixer.as_ref()),
            ] {
                if let Some(m) = m {
                    visit(format!("R{}.{role}", r + 1), m);
                }
            }
        }
        if bounds.is_some() {
            if upper.split_bypass.get(i) != Some(&false) || upper.mix_bypass.get(i) != Some(&false)
            {
                changes.push("split_or_merge_bypass_unresolved");
            }
            if !check_balance(upper, scene) {
                changes.push("splitter_not_verified_centered_normal");
            }
            if [&branch_a, &branch_b]
                .iter()
                .any(|cells| cells.iter().all(|at| bypassed.contains(at)))
            {
                changes.push("branch_has_no_active_block");
            }
        }
        for reason in &changes {
            issues.push(format!("{scene}.{reason}"));
        }
        scenes.insert(
            scene,
            json!({"label":d.scenes[&scene].label,"color":d.scenes[&scene].color,
            "bypassed":bypassed,"assigned_controls":assigned,"issues":changes}),
        );
    }
    json!({"status":if issues.is_empty(){"traced"}else{"unresolved"},
        "profile":if parallel{"linked_parallel"}else if straight{"single_row"}else if serial{"linked_serial"}else{"other"},
        "ports_by_row":ports_by_row,"split_and_merge_zero_based":bounds,
        "common_input":before,"branch_a":branch_a,"branch_b":branch_b,"common_output":after,
        "scenes":scenes,"issues":issues,"scope":"offline_structure_only","audio_verified":false})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::qc::{
        preset::{Flag, Preset, Split},
        source::tests::install_grid,
    };
    use anyhow::Result;
    use prost::Message;

    fn example() -> Result<Definition> {
        let mut p = Preset::decode(install_grid("Two lanes").as_slice())?;
        for row in &mut p.chains {
            row.in_portid = 0;
            row.out_portid = 0;
        }
        p.stomp_mode_assignments.clear();
        p.stomp_is_momentary.clear();
        p.stomp_labels.clear();
        p.chains[0].in_portid = 1;
        p.chains[0].out_portid = 16;
        p.chains[0].split_control_points = vec![Split { split: -1, mix: -1 }];
        p.chains[2].in_portid = 7;
        p.chains[2].out_portid = 19;
        p.chains[2].split_control_points = vec![Split { split: 1, mix: 5 }];
        let a = p.chains[0].models[0].encode_to_vec();
        for (row, col) in [(2, 2), (3, 4), (2, 7)] {
            p.chains[row].models[col] = crate::qc::preset::Block::decode(a.as_slice())?;
            p.bypass[row].columns[col].scene_mode = Some(false);
        }
        let mut splitter = p.chains[0].splitter[0].encode_to_vec();
        let mut simple = crate::qc::preset::Block::decode(splitter.as_slice())?;
        let mut combined = crate::qc::preset::Block::decode(splitter.as_slice())?;
        combined.hash = 10004;
        for _ in 3..8 {
            splitter = combined.params[0].encode_to_vec();
            combined
                .params
                .push(crate::qc::preset::Param::decode(splitter.as_slice())?);
        }
        for p in [&mut simple.params[0], &mut combined.params[2]] {
            p.param_values = vec![crate::qc::preset::ParamValue::from_float(0.5); 8];
        }
        p.chains[2].splitter.push(simple);
        p.chains[2].combined_splitter.push(combined);
        let mixer = p.chains[0].mixer[0].encode_to_vec();
        p.chains[2]
            .mixer
            .push(crate::qc::preset::Block::decode(mixer.as_slice())?);
        p.chains[2].split_bypass = vec![Flag { bypass: false }; 8];
        p.chains[2].mix_bypass = vec![Flag { bypass: false }; 8];
        Definition::read(&p.encode_to_vec())
    }

    #[test]
    fn serial_study_keeps_two_rows_and_never_infers_a_link_from_outputs_alone() -> Result<()> {
        let mut serial = example()?;
        serial.rows[3].cells.fill(None);
        serial.rows[2].split_points[0] = Split { split: -1, mix: -1 };
        let traced = audit(&serial);
        assert_eq!(traced["profile"], "linked_serial");
        assert_eq!(traced["status"], "traced");
        assert_eq!(
            traced["common_input"],
            json!(["R1C1", "R1C4", "R3C3", "R3C8"])
        );
        assert_eq!(traced["branch_a"], json!([]));
        let mut ambiguous = serial.clone();
        ambiguous.rows[2].input_port = 1;
        ambiguous.rows[1].output_port = 19;
        let unresolved = audit(&ambiguous);
        assert_eq!(unresolved["status"], "unresolved");
        assert!(super::super::compute::check_target(&ambiguous).is_err());
        let facts = row_inventory(&ambiguous);
        assert_eq!(facts["rows"][1]["output_without_input"], true);
        assert_eq!(facts["rows"][0]["enabled_by_scene"]["A"], json!(["R1C4"]));
        assert_eq!(
            facts["rows"][0]["enabled_by_scene"]["B"],
            json!(["R1C1", "R1C4"])
        );
        assert_eq!(
            facts["study_shapes_by_occupied_row"][0]["port_differences"],
            json!([{"row":2,"source":[0,19],"study":[0,0]},
                    {"row":3,"source":[1,19],"study":[7,19]}])
        );
        let mut split = serial.clone();
        split.rows[2].split_bypass[1] = true;
        assert_eq!(audit(&split)["status"], "unresolved");
        serial.rows[2].cells[2]
            .as_mut()
            .unwrap()
            .model
            .sidechain_sink = Some(true);
        assert_eq!(audit(&serial)["status"], "unresolved");
        Ok(())
    }

    #[test]
    fn each_scene_tracks_actual_paths_and_flags_independent_or_unprocessed_routes() -> Result<()> {
        let d = example()?;
        let report = audit(&d);
        assert_eq!(report["status"], "traced", "{}", report["issues"]);
        assert_eq!(report["branch_a"], json!(["R3C3"]));
        assert_eq!(report["branch_b"], json!(["R4C5"]));
        assert_eq!(report["common_output"], json!(["R3C8"]));
        assert_eq!(report["scenes"]["A"]["bypassed"], json!(["R1C1"]));
        assert_eq!(report["scenes"]["B"]["bypassed"], json!([]));
        assert_eq!(
            report["scenes"]["C"]["assigned_controls"]["R3C3.param[1]"]["value"],
            false
        );
        let mut zero = d.clone();
        zero.rows[2].split_points[0].split = 0;
        assert_eq!(audit(&zero)["status"], "traced");
        assert!(
            super::super::compute::target_issues(&zero, &audit(&zero))
                .iter()
                .any(|v| v == "unverified_zero_column_split")
        );
        for problem in [
            "input",
            "output",
            "stray",
            "dry",
            "reverse",
            "balance",
            "bypass",
            "sidechain",
        ] {
            let mut copy = d.clone();
            let lower = &mut copy.rows[3];
            match problem {
                "input" => lower.input_port = 1,
                "output" => lower.output_port = 19,
                "stray" => lower.cells.swap(4, 0),
                "dry" => lower.cells[4].as_mut().unwrap().bypass = States::Shared(true),
                "reverse" => copy.rows[2].split_points[0].mix = 0,
                "balance" => {
                    copy.rows[2].combined_splitter.as_mut().unwrap().parameters[2].values =
                        States::Shared(json!(9.))
                }
                "bypass" => copy.rows[2].mix_bypass[5] = true,
                _ => lower.cells[4].as_mut().unwrap().model.sidechain_source = Some(true),
            }
            assert_eq!(audit(&copy)["status"], "unresolved", "{problem}");
        }
        Ok(())
    }
}
