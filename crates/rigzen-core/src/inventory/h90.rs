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
    let mut actions: Vec<_> = ["add", "remove", "remove_all", "restore", "preserve"]
        .into_iter()
        .filter(|&key| options[key] == true)
        .collect();
    if options["replace"] == true
        || (options.get("replace").is_none() && options.get("current").is_some())
    {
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
        assignment_operations(&json!({"current":{"expression":[0.25,0.75]},
        "replace":false,"remove":true,"restore":true,"preserve":true})),
        json!(["remove", "restore", "preserve"])
    );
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

#[test]
fn a_failed_exact_recall_overrides_offline_encoding_for_save_status() -> Result<()> {
    let mut builder = Builder::default();
    let report = json!({"device_writes":0,"selection_id":"one","read_only_controls":[],
    "knobs":{"editable":1,"read_only":0},"controls":[{
        "address":[0,6,1],"side":"A","algorithm":"Effect","control":"Length",
        "save_probe":"native_roundtrip","mode":"measured_position","allowed_values":[8,12],
        "save_restriction":"known_nonexact_recall","recall_check":{"check":"measured_position_mismatch"}
    }]});
    builder.example(&report, ["Effect", "Thru"], &BTreeMap::new())?;
    let row = &builder.rows[0];
    assert_eq!(row.stages.live, Partial);
    assert_eq!(row.stages.save, Blocked);
    assert_eq!(row.evidence["save_probe"], "native_roundtrip");
    assert_eq!(row.evidence["recall_check"], "measured_position_mismatch");
    Ok(())
}

#[test]
fn an_isolated_trial_is_a_gap_until_a_verified_reversal_enrolls_the_pair() -> Result<()> {
    let mut builder = Builder::default();
    let mut report = json!({"device_writes":0,"selection_id":"one","controls":[],
    "knobs":{"editable":0,"read_only":2},"read_only_controls":[
        {"address":[0,6,1],"side":"A","algorithm":"Effect","control":"Key",
         "reason":"unverified_domain","standalone_trial":true,
         "position_trial":{"side":"A","control":"Key","value":0.25}},
        {"address":[0,6,2],"side":"A","algorithm":"Effect","control":"Mode",
         "reason":"unverified_domain","position_trial_blocker":"off_grid_start"}
    ]});
    builder.example(&report, ["Effect", "Thru"], &BTreeMap::new())?;
    let trial = &builder.rows[0];
    assert_eq!(trial.evidence["position_trial"], true);
    assert_eq!(trial.evidence["standalone_trial"], true);
    assert_eq!(trial.stages.live, Blocked);
    assert_eq!(trial.stages.reverse, Unverified);
    let blocked = &builder.rows[1];
    assert_eq!(blocked.evidence["position_trial"], false);
    assert_eq!(blocked.evidence["position_trial_blocker"], "off_grid_start");
    let mut prior = report.clone();
    prior["selection_id"] = "rejected".into();
    prior["read_only_controls"][1]["position_trial_blocker"] = "unconfirmed_object_grid".into();
    let mut replay = Builder::default();
    replay.example(
        &prior,
        ["Effect", "Thru"],
        &BTreeMap::from([([0, 6, 2], ("verified_pair", true))]),
    )?;
    let rejected = &replay.rows[1];
    assert_eq!(
        rejected.evidence["position_trial_blocker"],
        "unconfirmed_object_grid"
    );
    assert_eq!(rejected.evidence["position_trial"], false);
    assert_eq!(rejected.stages.live, Blocked);
    assert_eq!(rejected.stages.reverse, Supported);
    report["selection_id"] = "two".into();
    report["read_only_controls"]
        .as_array_mut()
        .unwrap()
        .remove(0);
    report["knobs"] = json!({"editable":1,"read_only":1});
    report["controls"] = json!([{"address":[0,6,1],"side":"A","algorithm":"Effect",
        "control":"Key","mode":"measured_position","allowed_values":[1,2],
        "save_probe":"no_native_field"}]);
    let next = builder.rows.len();
    let proof = BTreeMap::from([([0, 6, 1], ("verified_pair", false))]);
    builder.example(&report, ["Effect", "Thru"], &proof)?;
    let measured = &builder.rows[next];
    assert_eq!(measured.stages.live, Partial);
    assert_eq!(measured.stages.reverse, Supported);
    assert_eq!(measured.stages.save, Blocked);
    assert_eq!(measured.evidence["allowed_values"], json!([1, 2]));
    assert!(measured.evidence["min"].is_null() && measured.evidence["max"].is_null());
    assert!(measured.evidence.get("standalone_trial").is_none());
    Ok(())
}

#[test]
fn optional_extra_neither_extends_the_native_probe_nor_exposes_a_command() -> Result<()> {
    let mut builder = Builder::default();
    let mut report = json!({"device_writes":0,"selection_id":"one","read_only_controls":[],
    "knobs":{"editable":1,"read_only":0},"controls":[{
        "address":[0,6,1],"side":"A","algorithm":"Effect","control":"Blend",
        "save_probe":"native_roundtrip","mode":"measured_position","allowed_values":[0,75],
        "additional_position_trial":{"side":"A","control":"Blend","value":0.25}
    }]});
    let proof = BTreeMap::from([([0, 6, 1], ("verified_pair", false))]);
    builder.example(&report, ["Effect", "Thru"], &proof)?;
    let prior = &builder.rows[0];
    assert_eq!(prior.evidence["additional_position_trial"], true);
    assert_eq!(prior.evidence["position_trial"], false);
    assert!(prior.evidence.get("additional_measured_point").is_none());
    report["selection_id"] = "two".into();
    let row = &mut report["controls"][0];
    row.as_object_mut()
        .unwrap()
        .remove("additional_position_trial");
    row["allowed_values"] = json!([0, 75, 25]);
    row["save_probe_value"] = 75.into();
    row["additional_measured_point"] = json!({"value":25,"display":"Private","position":0.25,"working_only":true,"save_allowed":false});
    let next = builder.rows.len();
    builder.example(&report, ["Effect", "Thru"], &proof)?;
    let tested = &builder.rows[next];
    assert_eq!(tested.stages.save, Partial);
    assert_eq!(tested.evidence["save_probe_value"], 75);
    assert!(tested.evidence.get("additional_position_trial").is_none());
    assert_eq!(
        tested.evidence["additional_measured_point"],
        json!({"value":25,"working_only":true,"save_allowed":false})
    );
    Ok(())
}

impl Builder {
    /// Active declarations only. Keep the profile/ prefix separate from
    /// h90/ observations so these cannot qualify a control or a device.
    fn assignment_bindings(&mut self) -> Result<()> {
        for (name, model) in crate::h90::tone::registered_controls(None) {
            for (label, field) in model["controls"]
                .as_object()
                .context("missing registered H90 controls")?
            {
                let mapping = &field["assignment"];
                if mapping.is_null() {
                    continue;
                }
                let key = field["key"]
                    .as_str()
                    .context("missing H90 controller key")?;
                let kind = mapping["kind"]
                    .as_str()
                    .context("missing H90 controller kind")?;
                for side in mapping["sides"]
                    .as_array()
                    .context("missing H90 controller sides")?
                {
                    let side = side.as_str().context("missing H90 controller side")?;
                    self.rows.push(Row::new(
                        format!("profile/h90/assignment/{name}/{side}/{key}/{kind}"),
                        "h90_assignment_binding",
                        name,
                        label,
                        Stages {
                            understand: Supported,
                            author: Partial,
                            scene: NotApplicable,
                            ..Stages::default()
                        },
                        "requires_matching_program_layout",
                        json!({
                            "source":"active_profile","firmware":crate::firmware::H90,
                            "version":model["version"],"side":side,
                            "at":format!("{}.assignments",side.to_ascii_lowercase()),
                            "key":key,"kind":kind,"normalized_endpoints":mapping["normalized_endpoints"],
                            "allowed_cc":mapping["allowed_cc"],"allowed_hot_switch":mapping["allowed_hot_switch"],
                            "reversed_range":mapping["reversed_range"],
                            "file_only":true,"working_write":false,
                            "requires_matching_layout":true,"inspect":"h90_resolve.controller_assignments",
                            "operations":["add","replace","remove"]
                        }),
                    ));
                }
            }
        }
        Ok(())
    }

    /// A fresh directory may reorder ordinals. Use it for drafting only.
    /// Every live example and save still needs its original pinned library.
    pub fn authoring_library(
        &mut self,
        session: &LiveSession,
        original: &Library,
        current: &Library,
    ) -> Result<()> {
        ensure!(
            self.h90.is_none() && self.library_id.is_none() && self.selections.is_empty(),
            "load H90 authoring references before any selections"
        );
        let original_id = session.inventory_id(original)?;
        let current_id = session.inventory_id(current)?;
        self.library(current)?;
        self.scopes
            .insert("h90/library".into(), profile::hash(&current_id)?);
        self.h90.as_mut().context("missing H90 authoring summary")?["separate_authoring_library"] =
            (current_id != original_id).into();
        self.library_id = Some(original_id);
        Ok(())
    }

    pub(super) fn library(&mut self, library: &Library) -> Result<()> {
        let lib = library.summary();
        let native = NativeLibrary::new(library)?.summary(None);
        self.assignment_bindings()?;
        for (name, counts) in lib["examples"]
            .as_object()
            .context("missing H90 directory")?
        {
            let effect = &native["effects"][name];
            let (a, b) = (
                effect["A"].as_u64().unwrap_or(0),
                effect["B"].as_u64().unwrap_or(0),
            );
            let copies = &effect["without_controllers"];
            let can_copy = |side: &str| copies[side].as_u64().is_some_and(|n| n > 0);
            let both_with_copy = (a > 0 || can_copy("A")) && (b > 0 || can_copy("B"));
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
                json!({"available":counts["available"],"captured":counts["captured"],"A":a,"B":b,
                    "without_controllers":copies, "both_sides_with_explicit_removal":both_with_copy,
                    "directory":{"A":counts["A"],"B":counts["B"]}}),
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
                        "native_roundtrip"
                            if row["save_restriction"] == "known_nonexact_recall" =>
                        {
                            Blocked
                        }
                        "native_roundtrip" => Partial,
                        "no_native_field" | "native_check_failed" => Blocked,
                        _ => Unverified,
                    },
                    ..Stages::default()
                };
                let mut control_row = Row::new(
                    format!("h90/{n:02}/{label}/{section}/{key}"),
                    if knob { "h90_knob" } else { "h90_effect" },
                    name,
                    control,
                    stages,
                    reason,
                    json!({"example":n,"side":label,"index":key,"mode":row["mode"],"unit":row["unit"],
                        "min":(!limited).then_some(&row["min"]),"max":(!limited).then_some(&row["max"]),
                        "step":(!limited).then_some(&row["step"]),"choices":row["choices"],
                        "allowed_values":row["allowed_values"],"activation":row["activation"],
                        "dependent_label":row["dependent_label"],"save_restriction":row["save_restriction"],
                        "recall_check":row["recall_check"]["check"],
                        "exercise_only":row["exercise_only"].is_object(),
                        "comparison":row["comparison"],"assignment_count":row["assignment_count"],
                        "assigned":reason=="assigned",
                        "draft_actions":(reason=="assigned").then(||assignment_operations(&row["assignment_draft"])),
                        "save_probe":row["save_probe"],"position_trial":row["position_trial"].is_object(),"exercise_replayed":proof.is_some(),
                        "reversal_method":proof.map(|p|p.0),"additional_history":proof.map(|p|p.1)}),
                );
                if let Some(passed) = row["independent_revision"].as_bool() {
                    control_row.evidence["independent_revision"] = passed.into();
                    if passed {
                        control_row.evidence["file_control"] = row["draft_control"].clone();
                    }
                }
                if row["position_trial"].is_object() && row["standalone_trial"] == true {
                    control_row.evidence["standalone_trial"] = true.into();
                }
                if let Some(
                    blocker @ ("off_grid_start"
                    | "position_resolution_mismatch"
                    | "unconfirmed_object_grid"),
                ) = row["position_trial_blocker"].as_str()
                {
                    control_row.evidence["position_trial_blocker"] = blocker.into();
                }
                if row["additional_position_trial"].is_object() {
                    control_row.evidence["additional_position_trial"] = true.into();
                }
                if let Some(extra) = row.get("additional_measured_point") {
                    control_row.evidence["additional_measured_point"] = json!({
                        "value":extra["value"],"working_only":true,"save_allowed":false
                    });
                    control_row.evidence["save_probe_value"] = row["save_probe_value"].clone();
                }
                rows.push(control_row);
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
        if let Some(independent) = report["independent_program"].as_bool() {
            let passed = rows
                .iter()
                .filter(|r| r.evidence["independent_revision"] == true)
                .count();
            rows.push(Row::new(
                format!("h90/{n:02}/program"),
                "h90_program",
                &pair.join(" + "),
                "Independent file",
                Stages {
                    understand: Supported,
                    author: if independent { Supported } else { Blocked },
                    scene: NotApplicable,
                    ..Stages::default()
                },
                if independent {
                    "independent_roundtrip"
                } else {
                    "requires_library_example"
                },
                json!({"example":n,"pair":pair,"file_controls":report["independent_controls"],
                    "independent_revisions":passed,"file_only":true}),
            ));
        }
        self.selections.insert(selection.to_owned());
        self.rows.extend(rows);
        Ok(())
    }
}
