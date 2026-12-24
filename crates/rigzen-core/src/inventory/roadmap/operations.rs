//! Product-level operations which cannot be counted by enumerating controls.
//! Each entry describes the narrow product scope and the next type of test.
//! None can provide device evidence to a session.
use super::*;

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Check {
    Offline,
    IsolatedDevice,
    FreeSlot,
    WiredDevices,
    ExternalSignal,
    PhysicalController,
    SpareRig,
    Listening,
    TargetFirmware,
}

use Check::*;

// Product checks without a row population stay explicitly editorial.
// Never use roadmap summaries to authorize a device operation.
#[derive(Clone, Copy)]
enum Basis {
    Editorial(State),
    Rows(&'static str, Stage),
    Structure(&'static str),
    SavedRoute(&'static str),
    SavedStructure(&'static str),
    Variation(&'static str),
    EditAfterRecall,
    Mapping(&'static str),
    AssignedKnob,
    AssignedDraft(&'static str),
    SideCopies,
    Microphone,
}
use Basis::*;

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Stage {
    Discover,
    Author,
    Live,
    Scene,
    Save,
    Recall,
}
use Stage::*;

impl Stage {
    fn get(self, s: Stages) -> State {
        match self {
            Discover => s.discover,
            Author => s.author,
            Live => s.live,
            Scene => s.scene,
            Save => s.save,
            Recall => s.recall,
        }
    }
}

impl Basis {
    fn assess(self, rows: &[Row]) -> (State, Value) {
        let (kind, stage) = match self {
            Editorial(state) => return (state, Value::Null),
            Rows(kind, stage) => (kind, stage),
            Structure(_) => ("qc_structure", Live),
            SavedRoute(_) | SavedStructure(_) | Variation(_) => ("qc_save", Recall),
            EditAfterRecall => ("qc_save", Live),
            Mapping(_) => ("h90_assignment", Author),
            AssignedKnob => ("h90_knob", Live),
            AssignedDraft(_) => ("h90_knob", Author),
            SideCopies => ("h90_algorithm", Author),
            Microphone => ("qc_parameter", Live),
        };
        let mut counts = BTreeMap::new();
        let mut total = 0;
        for row in rows.iter().filter(|r| r.kind == kind) {
            let mut state = stage.get(row.stages);
            match self {
                Structure(op) if row.control != op => continue,
                SavedRoute(op) if row.evidence["active_route"] != op => continue,
                SavedStructure(op) if row.evidence["last_structure"] != op => continue,
                Variation(op) if row.evidence["variation_source"] != op => continue,
                EditAfterRecall => {
                    let visit = &row.evidence["reopened"];
                    state = match visit["verified_setting_requests"].as_u64() {
                        Some(count)
                            if row.stages.recall == Supported
                                && visit["route_preserved"] == true
                                && visit["repeat_preview_requests"] == 0 =>
                        {
                            if count == 0 {
                                Partial
                            } else {
                                Supported
                            }
                        }
                        _ => Unverified,
                    };
                }
                Mapping(op) => {
                    let Some(ops) = row.evidence["operations"].as_array() else {
                        continue;
                    };
                    if !ops.iter().any(|v| v == op) {
                        state = Unsupported;
                    }
                }
                AssignedDraft(op) => {
                    if row.evidence["assigned"] != true {
                        continue;
                    }
                    let Some(actions) = row.evidence["draft_actions"].as_array() else {
                        continue;
                    };
                    state = if actions
                        .iter()
                        .any(|k| k == op || (op == "remove" && k == "remove_all"))
                    {
                        Supported
                    } else {
                        Blocked
                    };
                }
                AssignedKnob if row.evidence["assignment_count"].as_u64().unwrap_or(0) == 0 => {
                    continue;
                }
                SideCopies if row.evidence["both_sides_with_explicit_removal"] == true => {
                    state = Supported
                }
                Microphone if row.evidence["factory_selector"] != true => continue,
                Microphone if row.evidence["factory_pair_trial"] == true && state == Supported => {
                    state = Partial
                }
                _ => {}
            }
            if state != NotApplicable {
                *counts.entry(state).or_insert(0usize) += 1;
                total += 1usize;
            }
        }
        let status = if total == 0 {
            Unverified
        } else if counts.get(&Supported) == Some(&total) {
            Supported
        } else if counts.contains_key(&Supported) || counts.contains_key(&Partial) {
            Partial
        } else if counts.contains_key(&Blocked) {
            Blocked
        } else if counts.get(&Unsupported) == Some(&total) {
            Unsupported
        } else {
            Unverified
        };
        let mut evidence = json!({"kind":kind, "stage":stage, "total":total, "counts":counts});
        match self {
            EditAfterRecall => evidence["requires_reopened_edit"] = true.into(),
            Mapping(op) => evidence["operation"] = op.into(),
            Structure(op) => evidence["control"] = op.into(),
            SavedRoute(op) => evidence["active_route"] = op.into(),
            SavedStructure(op) => evidence["last_structure"] = op.into(),
            Variation(op) => evidence["variation_source"] = op.into(),
            AssignedKnob => evidence["assigned"] = true.into(),
            AssignedDraft(op) => evidence["draft_action"] = op.into(),
            SideCopies => evidence["allow_explicit_controller_removal"] = true.into(),
            Microphone => evidence["factory_selector"] = true.into(),
            _ => {}
        }
        (status, evidence)
    }
}

type Operation = (&'static str, Basis, &'static str, Check);

const GROUPS: &[(&str, &[Operation])] = &[
    (
        "qc_parameters",
        &[
            (
                "Enumerate blocks and parameters",
                Rows("qc_parameter", Discover),
                "Rebuild from the pinned declarations, retaining hidden and unresolved entries.",
                Offline,
            ),
            (
                "Write an ordinary setting",
                Rows("qc_parameter", Live),
                "A named session key and a measured trial are tracked separately for each model.",
                IsolatedDevice,
            ),
            (
                "Change a dependent control",
                Editorial(Partial),
                "Selectors, multiple gates and complete groups require different evidence.",
                IsolatedDevice,
            ),
            (
                "Choose a cabinet microphone",
                Microphone,
                "Use a measured choice for the exact cabinet and channel. A verified exchange between the two inserted microphones counts as partial menu coverage.",
                IsolatedDevice,
            ),
            (
                "Use captures, IRs and plugin blocks",
                Editorial(Partial),
                "Check local asset identities, installed files and working readbacks. Ownership is outside the catalog.",
                IsolatedDevice,
            ),
            (
                "Operate the looper transport",
                Editorial(Unsupported),
                "The configuration menu does not cover record, playback or clock control.",
                ExternalSignal,
            ),
            (
                "Change global EQ and hardware settings",
                Editorial(Unsupported),
                "Block EQ and preset settings do not expose general global configuration.",
                IsolatedDevice,
            ),
        ],
    ),
    (
        "qc_performance",
        &[
            (
                "Set shared bypass",
                Rows("qc_bypass", Live),
                "A switch needs its own supported address or successful reversal. Inspect the individual bypass row.",
                IsolatedDevice,
            ),
            (
                "Set scene bypass",
                Rows("qc_bypass", Scene),
                "Check assignment, a change in one scene, reversal and preservation of the other seven scenes.",
                IsolatedDevice,
            ),
            (
                "Change a parameter by scene",
                Rows("qc_parameter", Scene),
                "Only the listed scene keys have an applicable path. Verify each address and its prerequisites.",
                IsolatedDevice,
            ),
            (
                "Name and copy scenes",
                Editorial(Partial),
                "Verify names, copy targets and unrelated blocks for each supported layout.",
                IsolatedDevice,
            ),
            (
                "Assign a primary latch",
                Editorial(Partial),
                "The standalone builder can add a supported primary assignment. Verify the resulting switch on a controller.",
                PhysicalController,
            ),
            (
                "Create momentary switches, groups and custom labels",
                Editorial(Unsupported),
                "Secondary roles and general switch creation are outside the checked primary latch path.",
                PhysicalController,
            ),
            (
                "Map expression pedals",
                Editorial(Unsupported),
                "Protect existing mappings. General range creation and physical travel need independent checks.",
                PhysicalController,
            ),
        ],
    ),
    (
        "qc_routing",
        &[
            (
                "Place, link and split rows",
                Editorial(Partial),
                "Use the declared route families. Check both mixers, all scenes and zero writes on repeat.",
                IsolatedDevice,
            ),
            (
                "Move, replace and remove blocks on the same path",
                Rows("qc_chain", Live),
                "Require operation evidence for the layout. Preserve active paths, unused cells and manual changes.",
                IsolatedDevice,
            ),
            (
                "Transfer a block between branches",
                Structure("transfer"),
                "Move one unassigned block within a split. Keep another active block on the source path in every scene. General cross-row moves remain open.",
                IsolatedDevice,
            ),
            (
                "Collapse a split",
                Structure("collapse"),
                "Remove the last lower block and retire its otherwise untouched split. Recheck every scene before preview.",
                IsolatedDevice,
            ),
            (
                "Unlink the last serial row",
                Structure("unlink"),
                "Requires serial removal evidence. Remove the last unassigned R3 block with no split left and untouched retiring lanes.",
                IsolatedDevice,
            ),
            (
                "Change the stereo splitter",
                Structure("stereo"),
                "Normal and Split require the measured mirrored layout on this unit and explicit routing permission. Save and recall are separate.",
                IsolatedDevice,
            ),
            (
                "Use alternative splitter modes and arbitrary ports",
                Editorial(Partial),
                "Preview only declared endpoints. Port and mode changes need separate checks for audio continuity.",
                ExternalSignal,
            ),
            (
                "Select a sidechain",
                Rows("qc_sidechain", Live),
                "A dynamic menu, source and sink flags and the complete grid matter. Verify actual signal separately.",
                ExternalSignal,
            ),
            (
                "Route an external loop",
                Editorial(Partial),
                "A saved stereo loop has been read back. Test sends, returns and signal gain with cables attached.",
                ExternalSignal,
            ),
        ],
    ),
    (
        "h90_parameters",
        &[
            (
                "Choose an algorithm on either side",
                Rows("h90_algorithm", Author),
                "Counts examples that retain their controller mappings on each side.",
                Offline,
            ),
            (
                "Allow an unmapped copy on the opposite side",
                SideCopies,
                "Includes explicit controller removal on a new copy. Original programs and default reference selection stay unchanged.",
                Offline,
            ),
            (
                "Build a series or parallel pair",
                Editorial(Partial),
                "Run the offline pair matrix for the selected library. Physical save and recall evidence applies to individual trials.",
                FreeSlot,
            ),
            (
                "Keep an independently editable program",
                Rows("h90_program", Author),
                "Checks the complete pair without its library. Knob rows separately check one file revision against the working planner.",
                Offline,
            ),
            (
                "Adjust a knob",
                Rows("h90_knob", Live),
                "A direct value, an allowed set and a measured position have different domains.",
                IsolatedDevice,
            ),
            (
                "Change an assigned knob independently",
                AssignedKnob,
                "A controller mapping can own the value. Check the current mode and the assignment first.",
                PhysicalController,
            ),
            (
                "Remove a recalled knob assignment in a copy",
                AssignedDraft("remove"),
                "Counts assigned knobs with a checked single or complete-group removal on the recalled example.",
                Offline,
            ),
            (
                "Set a recalled knob after removing its mapping",
                AssignedDraft("set_after_removal"),
                "Only listed values in a separate draft qualify. This does not grant a working edit.",
                Offline,
            ),
            (
                "Change a synced time or linked value",
                Editorial(Partial),
                "Dependencies and note subdivisions must survive a reversal and a separate recall.",
                IsolatedDevice,
            ),
            (
                "Resolve a saved and working disagreement",
                Editorial(Blocked),
                "A mismatched scalar, position, division or absent counterpart requires its own proof.",
                IsolatedDevice,
            ),
        ],
    ),
    (
        "h90_performance",
        &[
            (
                "Retain existing assignments",
                Editorial(Partial),
                "Compare all saved and working controller records during edits and after recall.",
                FreeSlot,
            ),
            (
                "Revise an existing range or endpoint",
                Mapping("replace"),
                "Draft changes apply only to listed library targets. Check the endpoints and all unrelated mappings after recall.",
                FreeSlot,
            ),
            (
                "Add a mapping to an eligible library target",
                Mapping("add"),
                "Use the listed controller and draft constraints for the pinned example. Verify the saved result separately.",
                Offline,
            ),
            (
                "Remove one library mapping",
                Mapping("remove"),
                "Remove a single listed assignment in a draft. Independent working edits and physical travel require their own checks.",
                Offline,
            ),
            (
                "Remove all mappings on a library target",
                Mapping("remove_all"),
                "Use the complete group on the pinned example. Preserve assignments on other controls.",
                Offline,
            ),
            (
                "Set a knob after removing its mappings",
                Mapping("set_after_removal"),
                "Only targets with a declared setting after removal can be edited this way in a draft. Check a separate save and recall.",
                Offline,
            ),
            (
                "Edit controller mappings in an independent program",
                Rows("h90_assignment_binding", Author),
                "Only registered bindings on a matching layout can be changed. Verify the saved endpoints and physical response separately.",
                Offline,
            ),
            (
                "Create or remove arbitrary mappings",
                Editorial(Unsupported),
                "General expression, HotSwitch and MIDI assignment creation and deletion remain open.",
                PhysicalController,
            ),
            (
                "Check physical pedal response",
                Editorial(Unverified),
                "Exercise the full range and every switch state on the pedal. Readback cannot establish physical travel.",
                PhysicalController,
            ),
        ],
    ),
    (
        "persistence",
        &[
            (
                "Recall a saved QC working grid after departure",
                Rows("qc_save", Recall),
                "A matching definition, accepted grid and original records are needed. Preserve the other 255 records.",
                FreeSlot,
            ),
            (
                "Reopen a recalled QC preset and edit its settings",
                EditAfterRecall,
                "Count each verified save once. A clean visit alone is partial. Require a settings change with readback, preserved routing and an unchanged repeat preview.",
                IsolatedDevice,
            ),
            (
                "Recall a saved QC stereo splitter in Normal mode",
                SavedRoute("normal"),
                "Requires the mirrored selector to match the saved Normal setting across eight scenes.",
                FreeSlot,
            ),
            (
                "Recall a QC block transferred between branches",
                SavedStructure("transfer"),
                "The last verified structural change must transfer a block across branches. Recheck its destination after recall.",
                FreeSlot,
            ),
            (
                "Recall a QC layout after collapsing a split",
                SavedStructure("collapse"),
                "The original session must verify the collapse before saving. A simple serial layout alone provides no evidence.",
                FreeSlot,
            ),
            (
                "Recall a QC layout after unlinking the last row",
                SavedStructure("unlink"),
                "Requires the original unlink operation and the saved layout after departure and return.",
                FreeSlot,
            ),
            (
                "Recall a saved QC stereo split",
                SavedRoute("stereo"),
                "Only active Split examples matching the shared mirrored control in all eight scenes count. Each needs a separate save and departure.",
                FreeSlot,
            ),
            (
                "Recall a saved QC sidechain",
                SavedRoute("sidechain"),
                "Only active examples with a verified dynamic menu, source and sink count. Check the audio signal separately.",
                FreeSlot,
            ),
            (
                "Save an H90 audition on the checked examples",
                Rows("h90_save", Save),
                "Use a reviewed INIT destination and compare the native program, original working edit and 98 other slots.",
                FreeSlot,
            ),
            (
                "Recall an H90 edit exactly",
                Rows("h90_save", Recall),
                "Compare every property to the audition after a real departure. Report individual differences without rounding.",
                FreeSlot,
            ),
            (
                "Adopt an existing QC preset and recall a variation",
                Variation("adopted"),
                "Only copies made from two matching clean observations count. Check the original bytes and the new preset after departure and return.",
                FreeSlot,
            ),
            (
                "Save and recall a variation of a reopened QC tone",
                Variation("reopened"),
                "Requires a complete earlier save and recall, a verified editing visit and a new creation. Check both presets independently.",
                FreeSlot,
            ),
            (
                "Make a variation of an existing H90 program",
                Editorial(Partial),
                "Requires a verified playlist, a unique saved program and an exact reconstruction before renaming the copy.",
                Offline,
            ),
            (
                "Manage existing slots in place",
                Editorial(Unsupported),
                "General overwrite, delete, rename and reorganization need target-specific protections and recovery.",
                SpareRig,
            ),
        ],
    ),
    (
        "midi",
        &[
            (
                "Select a QC scene and H90 program by computer",
                Editorial(Partial),
                "Check both selections, the no-op repeat and return using current playlist references.",
                WiredDevices,
            ),
            (
                "Select an H90 program on QC preset load",
                Editorial(Partial),
                "Observed program selection is limited to tested presets, MIDI mappings and wiring.",
                WiredDevices,
            ),
            (
                "Control the H90 from native QC scene changes",
                Rows("native_scene", Live),
                "A configured single PC and matching pedal transition count as partial. Empty tables provide a control only. Check the physical path and repeatability separately.",
                WiredDevices,
            ),
            (
                "Recover a partial two-device transition",
                Editorial(Partial),
                "Stop after uncertain delivery. Reconcile both states before a separate return.",
                WiredDevices,
            ),
        ],
    ),
    (
        "recovery",
        &[
            (
                "Back up and restore local revisions",
                Editorial(Supported),
                "Verify original file hashes, exclusive destinations and a round trip on synthetic files.",
                Offline,
            ),
            (
                "Adjust one selected sound through the shared library",
                Editorial(Partial),
                "Attach one authorized working session. Check the full definition, live preview, approval, readback and unchanged repeat. Device saves are separate.",
                IsolatedDevice,
            ),
            (
                "Review an unchanged deployment against installation history",
                Editorial(Partial),
                "Verify the earlier QC installation and recall against a later matching target. Keep licensing and other dependencies visible. A review cannot authorize a write.",
                Offline,
            ),
            (
                "Preserve or adopt manual edits",
                Editorial(Partial),
                "Supported adjustments can be reconciled. Reject conflicting manual and requested edits.",
                IsolatedDevice,
            ),
            (
                "Recover interrupted device writes",
                Editorial(Partial),
                "Replay complete evidence and verify current state. A possible delivery never grants a retry.",
                IsolatedDevice,
            ),
            (
                "Rebuild a complete rig from definitions",
                Editorial(Unverified),
                "Resolve both devices, every asset and playlist reference, then test a fresh target.",
                SpareRig,
            ),
            (
                "Restore a whole device automatically",
                Editorial(Unsupported),
                "Private observations do not form a complete device image or general rollback.",
                SpareRig,
            ),
        ],
    ),
    (
        "audio",
        &[
            (
                "Compare recorded levels and peaks",
                Editorial(Supported),
                "Use matching DI, routing and recording provenance. Test clipping, short takes and missing data.",
                Offline,
            ),
            (
                "Read live meter taps",
                Editorial(Partial),
                "A silent subscription and synthetic tests are available. Validate live readings against the display.",
                ExternalSignal,
            ),
            (
                "Run a reamp comparison",
                Editorial(Partial),
                "Verify channel mapping, equal input and exact return on the selected route and audio interface.",
                ExternalSignal,
            ),
            (
                "Check a physical signal path",
                Editorial(Unverified),
                "Confirm an actual source, destination and safe level through sidechains and external effects.",
                ExternalSignal,
            ),
            (
                "Accept the sound by ear",
                Editorial(Unverified),
                "Listen at a controlled level and make the requested musical revisions.",
                Listening,
            ),
        ],
    ),
    (
        "migration",
        &[
            (
                "Compare QC declarations",
                Editorial(Supported),
                "Compare layouts, dependencies and changed defaults independently of a live selection.",
                Offline,
            ),
            (
                "Identify firmware changes",
                Editorial(Partial),
                "Track device versions and review announcements before relying on new features.",
                TargetFirmware,
            ),
            (
                "Transfer evidence across firmware",
                Editorial(Blocked),
                "Re-establish declared addresses, working controls, save and recall on the target version.",
                TargetFirmware,
            ),
            (
                "Migrate a whole rig",
                Editorial(Unsupported),
                "A lossless migration needs asset, mapping, scene and routing checks plus recovery from the originals.",
                SpareRig,
            ),
        ],
    ),
];

pub(super) fn add(areas: &mut Value, rows: &[Row]) {
    for area in areas.as_array_mut().expect("static inventory areas") {
        let (_, checks) = GROUPS
            .iter()
            .find(|(name, _)| area["id"] == *name)
            .expect("every roadmap area has operations");
        area["operations"] = checks
            .iter()
            .map(|(name, basis, scope, test)| {
                let (state, evidence) = basis.assess(rows);
                json!({"action":name,"status":state,"scope":scope,"test":test,
                "status_source": if evidence.is_null() {"editorial"} else {"inventory"},
                "evidence":evidence})
            })
            .collect();
    }
}

#[test]
fn draft_permissions_and_recalls_are_independent() {
    let example = |ops: Value| {
        Row::new(
            "demo".into(),
            "h90_assignment",
            "Demo",
            "X",
            Stages {
                author: Supported,
                ..Stages::default()
            },
            "example_authoring",
            json!({"operations":ops}),
        )
    };
    let rows = [
        example(json!(["add"])),
        example(json!(["remove", "set_after_removal"])),
    ];
    let (state, evidence) = Mapping("set_after_removal").assess(&rows);
    assert_eq!(state, Partial);
    assert_eq!(evidence["counts"]["supported"], 1);
    assert_eq!(evidence["total"], 2);
    assert_eq!(Mapping("replace").assess(&rows).0, Unsupported);
    assert_eq!(AssignedKnob.assess(&rows).0, Unverified);
    let qc = |source: Value| {
        Row::new(
            "demo".into(),
            "qc_save",
            "Demo",
            "X",
            Stages {
                recall: Supported,
                ..Stages::default()
            },
            "verified_working_recall",
            json!({"variation_source":source}),
        )
    };
    let mut sample = qc(Value::Null);
    let status = |row: &Row| EditAfterRecall.assess(std::slice::from_ref(row)).0;
    assert_eq!(status(&sample), Unverified);
    sample.evidence["reopened"] = json!({"verified_setting_requests":0,
        "repeat_preview_requests":0,"route_preserved":true});
    assert_eq!(status(&sample), Partial);
    sample.evidence["reopened"]["verified_setting_requests"] = 2.into();
    assert_eq!(status(&sample), Supported);
    sample.evidence["reopened"]["route_preserved"] = false.into();
    assert_eq!(status(&sample), Unverified);
    let recalled = [qc(Value::Null), qc(json!("reopened"))];
    assert_eq!(Variation("adopted").assess(&recalled).0, Unverified);
    assert_eq!(Variation("reopened").assess(&recalled).1["total"], 1);
    assert_eq!(
        Variation("adopted").assess(&[qc(json!("adopted"))]).0,
        Supported
    );
    let saved = |recall| {
        Row::new(
            "demo".into(),
            "h90_save",
            "Demo",
            "X",
            Stages {
                save: Supported,
                recall,
                ..Stages::default()
            },
            "demo",
            json!({}),
        )
    };
    let rows = [saved(Supported), saved(Blocked)];
    assert_eq!(Rows("h90_save", Save).assess(&rows).0, Supported);
    let (state, evidence) = Rows("h90_save", Recall).assess(&rows);
    assert_eq!(state, Partial);
    assert_eq!(evidence["counts"]["blocked"], 1);
}

#[test]
fn every_area_has_one_operation_group_and_clear_checks() {
    let areas = super::areas(&[]);
    let list = areas.as_array().unwrap();
    assert_eq!(list.len(), GROUPS.len());
    let mut ids = BTreeSet::new();
    let mut actions = BTreeSet::new();
    for area in list {
        assert!(ids.insert(area["id"].as_str().unwrap()));
        let operations = area["operations"].as_array().unwrap();
        assert!(!operations.is_empty());
        for row in operations {
            assert!(actions.insert(row["action"].as_str().unwrap()));
            assert!(!row["scope"].as_str().unwrap().is_empty());
            assert!(LEGEND.iter().any(|(state, _)| row["status"] == *state));
        }
    }
}
