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

type Operation = (&'static str, State, &'static str, Check);

const GROUPS: &[(&str, &[Operation])] = &[
    (
        "qc_parameters",
        &[
            (
                "Enumerate blocks and parameters",
                Supported,
                "Rebuild from the pinned declarations, retaining hidden and unresolved entries.",
                Offline,
            ),
            (
                "Write an ordinary setting",
                Partial,
                "A named session key and a measured trial are tracked separately for each model.",
                IsolatedDevice,
            ),
            (
                "Change a dependent control",
                Partial,
                "Selectors, multiple gates and complete groups require different evidence.",
                IsolatedDevice,
            ),
            (
                "Choose a cabinet microphone",
                Partial,
                "Use a measured menu for the same cabinet and channel. A label must be unique.",
                IsolatedDevice,
            ),
            (
                "Use captures, IRs and plugin blocks",
                Partial,
                "Check local asset identities, installed files and working readbacks. Ownership is outside the catalog.",
                IsolatedDevice,
            ),
            (
                "Operate the looper transport",
                Unsupported,
                "The configuration menu does not cover record, playback or clock control.",
                ExternalSignal,
            ),
            (
                "Change global EQ and hardware settings",
                Unsupported,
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
                Partial,
                "A switch needs its own supported address or successful reversal. Inspect the individual bypass row.",
                IsolatedDevice,
            ),
            (
                "Set scene bypass",
                Partial,
                "Check assignment, a change in one scene, reversal and preservation of the other seven scenes.",
                IsolatedDevice,
            ),
            (
                "Change a parameter by scene",
                Partial,
                "Only the listed scene keys have an applicable path. Verify each address and its prerequisites.",
                IsolatedDevice,
            ),
            (
                "Name and copy scenes",
                Partial,
                "Verify names, copy targets and unrelated blocks for each supported layout.",
                IsolatedDevice,
            ),
            (
                "Assign a primary latch",
                Partial,
                "The standalone builder can add a supported primary assignment. Verify the resulting switch on a controller.",
                PhysicalController,
            ),
            (
                "Create momentary switches, groups and custom labels",
                Unsupported,
                "Secondary roles and general switch creation are outside the checked primary latch path.",
                PhysicalController,
            ),
            (
                "Map expression pedals",
                Unsupported,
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
                Partial,
                "Use the declared route families. Check both mixers, all scenes and zero writes on repeat.",
                IsolatedDevice,
            ),
            (
                "Move, replace and remove blocks",
                Partial,
                "Require operation evidence for the layout. Preserve active paths, unused cells and manual changes.",
                IsolatedDevice,
            ),
            (
                "Move across rows or branches",
                Unsupported,
                "A path change requires independent routing and assignment checks.",
                IsolatedDevice,
            ),
            (
                "Remove a split or link",
                Unsupported,
                "Changing endpoints leaves the link in place. Removal needs a safe sequence and undo.",
                IsolatedDevice,
            ),
            (
                "Use alternative splitter modes and arbitrary ports",
                Partial,
                "Preview only declared endpoints. Port and mode changes need separate checks for audio continuity.",
                ExternalSignal,
            ),
            (
                "Select a sidechain",
                Partial,
                "A dynamic menu, source and sink flags and the complete grid matter. Verify actual signal separately.",
                ExternalSignal,
            ),
            (
                "Route an external loop",
                Partial,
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
                Partial,
                "Usable examples depend on the selected library, side and device profile.",
                Offline,
            ),
            (
                "Build a series or parallel pair",
                Partial,
                "Check exact source examples and assignments. Arbitrary permutations have no blanket proof.",
                FreeSlot,
            ),
            (
                "Adjust a knob, gain or bypass",
                Partial,
                "A direct value, an allowed set and a measured position have different domains.",
                IsolatedDevice,
            ),
            (
                "Change an assigned knob independently",
                Blocked,
                "A controller mapping can own the value. Check the current mode and the assignment first.",
                PhysicalController,
            ),
            (
                "Change a synced time or linked value",
                Partial,
                "Dependencies and note subdivisions must survive a reversal and a separate recall.",
                IsolatedDevice,
            ),
            (
                "Resolve a saved and working disagreement",
                Blocked,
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
                Partial,
                "Compare all saved and working controller records during edits and after recall.",
                FreeSlot,
            ),
            (
                "Revise an existing range or endpoint",
                Partial,
                "Only specific example mappings are editable. Check the endpoints and all unrelated mappings.",
                FreeSlot,
            ),
            (
                "Create or remove arbitrary mappings",
                Unsupported,
                "General expression, HotSwitch and MIDI assignment creation and deletion remain open.",
                PhysicalController,
            ),
            (
                "Check physical pedal response",
                Unverified,
                "Exercise the full range and every switch state on the pedal. Readback cannot establish physical travel.",
                PhysicalController,
            ),
        ],
    ),
    (
        "persistence",
        &[
            (
                "Save a new QC sound and reopen it",
                Partial,
                "A matching definition, accepted grid and original records are needed. Preserve the other 255 records.",
                FreeSlot,
            ),
            (
                "Save a new H90 audition",
                Partial,
                "Use a reviewed INIT destination and compare the native program, original working edit and 98 other slots.",
                FreeSlot,
            ),
            (
                "Recall an H90 edit exactly",
                Partial,
                "Compare every property to the audition after a real departure. Report individual differences without rounding.",
                FreeSlot,
            ),
            (
                "Reopen and edit arbitrary existing presets",
                Unsupported,
                "A standalone snapshot does not reconstruct the protected baseline and user intent.",
                Offline,
            ),
            (
                "Manage existing slots in place",
                Unsupported,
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
                Partial,
                "Check both selections, the no-op repeat and return using current playlist references.",
                WiredDevices,
            ),
            (
                "Select an H90 program on QC preset load",
                Partial,
                "Observed program selection is limited to tested presets, MIDI mappings and wiring.",
                WiredDevices,
            ),
            (
                "Control the H90 from native QC scene changes",
                Unverified,
                "Independently observe the outgoing program or control change, channel and resulting program.",
                WiredDevices,
            ),
            (
                "Recover a partial two-device transition",
                Partial,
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
                Supported,
                "Verify original file hashes, exclusive destinations and a round trip on synthetic files.",
                Offline,
            ),
            (
                "Preserve or adopt manual edits",
                Partial,
                "Supported adjustments can be reconciled. Reject conflicting manual and requested edits.",
                IsolatedDevice,
            ),
            (
                "Recover interrupted device writes",
                Partial,
                "Replay complete evidence and verify current state. A possible delivery never grants a retry.",
                IsolatedDevice,
            ),
            (
                "Rebuild a complete rig from definitions",
                Unverified,
                "Resolve both devices, every asset and playlist reference, then test a fresh target.",
                SpareRig,
            ),
            (
                "Restore a whole device automatically",
                Unsupported,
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
                Supported,
                "Use matching DI, routing and recording provenance. Test clipping, short takes and missing data.",
                Offline,
            ),
            (
                "Read live meter taps",
                Partial,
                "A silent subscription and synthetic tests are available. Validate live readings against the display.",
                ExternalSignal,
            ),
            (
                "Run a reamp comparison",
                Partial,
                "Verify channel mapping, equal input and exact return on the selected route and audio interface.",
                ExternalSignal,
            ),
            (
                "Check a physical signal path",
                Unverified,
                "Confirm an actual source, destination and safe level through sidechains and external effects.",
                ExternalSignal,
            ),
            (
                "Accept the sound by ear",
                Unverified,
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
                Supported,
                "Compare layouts, dependencies and changed defaults independently of a live selection.",
                Offline,
            ),
            (
                "Identify firmware changes",
                Partial,
                "Track device versions and review announcements before relying on new features.",
                TargetFirmware,
            ),
            (
                "Transfer evidence across firmware",
                Blocked,
                "Re-establish declared addresses, working controls, save and recall on the target version.",
                TargetFirmware,
            ),
            (
                "Migrate a whole rig",
                Unsupported,
                "A lossless migration needs asset, mapping, scene and routing checks plus recovery from the originals.",
                SpareRig,
            ),
        ],
    ),
];

pub(super) fn add(areas: &mut Value) {
    for area in areas.as_array_mut().expect("static inventory areas") {
        let (_, checks) = GROUPS
            .iter()
            .find(|(name, _)| area["id"] == *name)
            .expect("every roadmap area has operations");
        area["operations"] = checks.iter().map(|(name,state,scope,test)| {
            json!({"action":name,"status":state,"scope":scope,"test":test})
        }).collect();
    }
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
