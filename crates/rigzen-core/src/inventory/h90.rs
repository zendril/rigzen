use super::*;
use crate::h90::tone::NativeLibrary;

// Export inventory row IDs only. These questions about evidence carry no
// values, working selections, edit approvals or permission to send requests.
pub(super) fn gaps(rows: &[Row]) -> Value {
    let mut edits = Vec::new();
    let mut exercises = Vec::new();
    let mut positions = Vec::new();
    let mut saves = Vec::new();
    for row in rows.iter().filter(|r| r.kind == "h90_knob") {
        if row.editable() && row.reason != "native_roundtrip" {
            saves.push(&row.id);
        }
        if row.stages.reverse == Supported {
            continue;
        }
        if row.editable() {
            edits.push(&row.id);
        } else if row.evidence["exercise_only"] == true {
            exercises.push(&row.id);
        } else if row.evidence["position_trial"] == true {
            positions.push(&row.id);
        }
    }
    json!({"editable_without_reversal":edits,"exercise_only":exercises,
        "position_trial":positions,"editable_without_save_probe":saves})
}

// Expose supported actions without copying the player's endpoints or CCs.
fn assignment_operations(options: &Value) -> Value {
    let mut actions: Vec<_> = ["add", "remove", "remove_all", "restore"]
        .into_iter()
        .filter(|&key| options[key] == true)
        .collect();
    if options.get("current").is_some() {
        actions.push("replace");
    }
    if !options["setting_after_removal"].is_null() {
        actions.push("set_after_removal");
    }
    json!(actions)
}

#[test]
fn assignment_actions_keep_endpoint_values_private() {
    assert_eq!(
        assignment_operations(&json!({"add":true,"restore":true})),
        json!(["add", "restore"])
    );
    assert_eq!(
        assignment_operations(&json!({"remove":false,"remove_all":true,
        "restore":true,"setting_after_removal":{"max":75}})),
        json!(["remove_all", "restore", "set_after_removal"])
    );
    assert_eq!(
        assignment_operations(&json!({"current":[0.3,0.4],"remove":true})),
        json!(["remove", "replace"])
    );
}

impl Builder {
    pub(super) fn library(&mut self, library: &Library) -> Result<()> {
        let lib = library.summary();
        let native = NativeLibrary::new(library)?.summary(None);
        for (name, counts) in lib["examples"]
            .as_object()
            .context("missing H90 directory")?
        {
            let effect = &native["effects"][name];
            let (a, b) = (
                effect["A"].as_u64().unwrap_or(0),
                effect["B"].as_u64().unwrap_or(0),
            );
            let (status, reason) = match (a, b) {
                (0, 0) => (Blocked, "no_usable_example"),
                (0, _) => (Partial, "B_only"),
                (_, 0) => (Partial, "A_only"),
                _ => (Supported, "both_sides"),
            };
            self.rows.push(Row::new(
                format!("h90/library/{name}"),
                "h90_algorithm",
                name,
                "Native library",
                Stages {
                    author: status,
                    scene: NotApplicable,
                    ..Stages::default()
                },
                reason,
                json!({"available":counts["available"],"captured":counts["captured"],"A":a,"B":b}),
            ));
            for (n, choice) in effect["choices"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
            {
                for (group, kind) in [
                    ("editable_controls", "h90_native_control"),
                    ("editable_assignments", "h90_assignment"),
                    ("addable_assignments", "h90_assignment"),
                ] {
                    for (label, options) in choice[group]
                        .as_object()
                        .context("missing H90 library group")?
                    {
                        let mut evidence = json!({"example":n+1,"side":choice["side"],"usable_on":choice["usable_on"]});
                        if kind == "h90_assignment" {
                            evidence["operations"] = assignment_operations(options);
                        }
                        self.rows.push(Row::new(
                            format!("h90/library/{name}/{n}/{group}/{label}"),
                            kind,
                            name,
                            label,
                            Stages {
                                understand: Supported,
                                author: Supported,
                                scene: NotApplicable,
                                ..Stages::default()
                            },
                            "example_authoring",
                            evidence,
                        ));
                    }
                }
            }
        }
        self.h90 = Some(
            json!({"firmware":crate::firmware::H90,"directory_algorithms":lib["algorithms"],
            "covered":lib["algorithms_covered"],"native_algorithms":native["algorithms"],"routing":native["routes"]}),
        );
        Ok(())
    }

    pub(super) fn example(
        &mut self,
        report: &Value,
        pair: [&str; 2],
        exercised: &BTreeMap<[u32; 3], (&str, bool)>,
    ) -> Result<()> {
        ensure!(
            report["device_writes"] == 0
                && report["restoration_required"] != true
                && report["manual_controls"].is_null(),
            "need a clean H90 example"
        );
        let selection = report["selection_id"]
            .as_str()
            .context("missing H90 selection")?;
        let n = self.selections.len() + 1;
        ensure!(
            !self.selections.contains(selection),
            "duplicate H90 selection"
        );
        let mut rows = Vec::new();
        let mut addresses = BTreeSet::new();
        for (group, status) in [
            ("controls", "editable"),
            ("read_only_controls", "read_only"),
        ] {
            let edits = status == "editable";
            let mut knobs = 0;
            for row in report[group].as_array().context("missing H90 controls")? {
                let addr: [u32; 3] = serde_json::from_value(row["address"].clone())?;
                let [side, section, key] = addr;
                ensure!(
                    side <= 1 && matches!(section, 4 | 6) && addresses.insert(addr),
                    "unexpected H90 address"
                );
                let label = if side == 0 { "A" } else { "B" };
                let name = pair[side as usize];
                ensure!(
                    row["algorithm"] == name && row["side"] == label && name != "Thru",
                    "wrong H90 side or algorithm"
                );
                let control = row["control"].as_str().context("missing H90 control")?;
                let reason = row[if edits { "save_probe" } else { "reason" }]
                    .as_str()
                    .context("missing H90 outcome")?;
                let knob = section == 6;
                knobs += usize::from(knob);
                let proof = exercised.get(&addr);
                let limited = edits
                    && (row["mode"] == "measured_position" || row["allowed_values"].is_array());
                ensure!(
                    !limited
                        || row["allowed_values"]
                            .as_array()
                            .is_some_and(|v| v.len() >= 2),
                    "missing restricted H90 values"
                );
                if knob
                    && limited
                    && let Some(binding) = profile::qualification::measured::key(
                        selection,
                        addr,
                        &row["measured_points"],
                    )
                {
                    self.scopes.insert(
                        format!("h90/points/h90/{n:02}/{label}/{section}/{key}"),
                        binding,
                    );
                }
                let stages = Stages {
                    understand: if limited {
                        Partial
                    } else if edits {
                        Supported
                    } else {
                        Unverified
                    },
                    author: if limited {
                        Partial
                    } else if edits {
                        Supported
                    } else {
                        Unverified
                    },
                    live: if limited {
                        Partial
                    } else if edits {
                        Supported
                    } else {
                        Blocked
                    },
                    scene: NotApplicable,
                    reverse: if proof.is_some() {
                        Supported
                    } else {
                        Unverified
                    },
                    save: match reason {
                        "native_roundtrip" => Partial,
                        "no_native_field" | "native_check_failed" => Blocked,
                        _ => Unverified,
                    },
                    ..Stages::default()
                };
                rows.push(Row::new(format!("h90/{n:02}/{label}/{section}/{key}"),
                    if knob {"h90_knob"} else {"h90_effect"},name,control,stages,reason,
                    json!({"example":n,"side":label,"index":key,"mode":row["mode"],"unit":row["unit"],
                        "min":(!limited).then_some(&row["min"]),"max":(!limited).then_some(&row["max"]),
                        "step":(!limited).then_some(&row["step"]),"choices":row["choices"],
                        "allowed_values":row["allowed_values"],"activation":row["activation"],
                        "dependent_label":row["dependent_label"],"save_restriction":row["save_restriction"],
                        "recall_check":row["recall_check"]["check"],
                        "exercise_only":row["exercise_only"].is_object(),
                        "comparison":row["comparison"],"assignment_count":row["assignment_count"],
                        "save_probe":row["save_probe"],"position_trial":row["position_trial"].is_object(),"exercise_replayed":proof.is_some(),
                        "reversal_method":proof.map(|p|p.0),"additional_history":proof.map(|p|p.1)})));
            }
            ensure!(
                report["knobs"][status] == knobs,
                "H90 inventory count mismatch"
            );
        }
        for (label, name) in ["A", "B"].into_iter().zip(pair) {
            let thru = name == "Thru";
            let here = rows.iter().filter(|r| r.evidence["side"] == label);
            let available = here.clone().filter(|r| r.editable()).count();
            let unrestricted = here.clone().filter(|r| r.stages.live == Supported).count();
            let total = here.count();
            let live = if thru {
                NotApplicable
            } else if total == 0 {
                Unverified
            } else if available == 0 {
                Blocked
            } else if unrestricted == total {
                Supported
            } else {
                Partial
            };
            rows.push(Row::new(
                format!("h90/{n:02}/{label}"),
                "h90_side",
                name,
                label,
                Stages {
                    author: Supported,
                    live,
                    scene: NotApplicable,
                    ..Stages::default()
                },
                "original_recall_only",
                json!({"example":n,"side":label,"pair":pair,"editable":available,"observed":total}),
            ));
        }
        self.selections.insert(selection.to_owned());
        self.rows.extend(rows);
        Ok(())
    }
}
