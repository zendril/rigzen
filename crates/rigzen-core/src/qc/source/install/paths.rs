//! A deliberately narrow structural trace for two common full-size QC
//! layouts. Unsupported routes can still be reconstructed, but a successful
//! byte comparison is not evidence that their signal paths were understood.
use super::super::{Definition, Model, Row, States};
use crate::qc::SCENES;
use serde_json::{Value, json};
use std::collections::BTreeMap;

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

fn check_balance(row: &Row, scene: char) -> bool {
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
    let parallel = ports(first) == (1, 16) && ports(upper) == (7, 19);
    let straight = ports(first) == (1, 19) && ports(upper) == (0, 0) && !populated(upper);
    if !parallel && !straight {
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
    let points = split(upper);
    let bounds = match points {
        Some((s, m)) if parallel && (0..8).contains(&s) && (s + 1..8).contains(&m) => {
            Some((s as usize, m as usize))
        }
        Some((-1, -1)) if straight && !populated(lower) => None,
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
        "profile":if parallel{"linked_parallel"}else if straight{"single_row"}else{"other"},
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
