//! A classification is meaningful only together with its boundary.
//! In particular, a complete definition is never a physical save receipt.
use super::Device as Family;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Serialize, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub(super) enum Class {
    FullyManaged,
    InspectableOnly,
    RequiresManualProvisioning,
    Unsupported,
    Unknown,
}
use Class::*;

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Boundary {
    Definition,
    Layout,
    Archive,
    Device,
    Physical,
}
use Boundary::*;

#[derive(Clone, Copy, Serialize)]
pub(super) struct Rule {
    boundary: Boundary,
    pub classification: Class,
    pub check: &'static str,
}
pub(super) type Matrix = BTreeMap<&'static str, Rule>;

pub(super) fn matrix(device: Family) -> Matrix {
    let mut rules = Matrix::new();
    let mut add = |name, boundary, classification, check| {
        rules.insert(
            name,
            Rule {
                boundary,
                classification,
                check,
            },
        );
    };
    add(
        "firmware",
        Device,
        RequiresManualProvisioning,
        "Confirm the unit and installed firmware against the selected profile. Resolve any migration before installation.",
    );
    add(
        "licenses",
        Device,
        RequiresManualProvisioning,
        "Check access to the required models and effects on the replacement unit. A catalog entry cannot prove entitlement.",
    );
    add(
        "global_io",
        Device,
        RequiresManualProvisioning,
        "Restore device input and output modes, levels and global routing separately. Check the actual signal path.",
    );
    add(
        "global_midi",
        Device,
        RequiresManualProvisioning,
        "Check ports, channels, filters and program numbering on the unit. A declared message cannot establish reception.",
    );
    add(
        "clock",
        Device,
        RequiresManualProvisioning,
        "Check tempo source, synchronization and clock distribution with the rig connected.",
    );
    add(
        "controllers",
        Physical,
        RequiresManualProvisioning,
        "Check pedal calibration, switches, polarity, endpoints and the response to external controllers.",
    );
    add(
        "connections",
        Physical,
        RequiresManualProvisioning,
        "Verify physical connections, channel routing and levels independently.",
    );
    add(
        "listening",
        Physical,
        RequiresManualProvisioning,
        "Audition the recalled sounds and compare levels and transitions.",
    );
    add(
        "replace_occupied",
        Device,
        Unsupported,
        "Preserve occupied material. Choose a verified vacant destination or resolve the conflict separately.",
    );
    add(
        "other",
        Device,
        Unknown,
        "Identify any remaining device settings before relying on a complete rebuild.",
    );
    match device {
        Family::Qc => {
            add(
                "preset",
                Definition,
                FullyManaged,
                "Rebuild the complete preset, model chain, controls, bypass and preset-wide values.",
            );
            add(
                "routing",
                Definition,
                FullyManaged,
                "Reconstruct row ports, splits, mixers, level controls and sidechains.",
            );
            add(
                "scenes",
                Definition,
                FullyManaged,
                "Rebuild the default scene, labels, colors, scene values and bypass states.",
            );
            add(
                "stomps",
                Definition,
                FullyManaged,
                "Preserve switch groups, labels and momentary states. Check installation restrictions separately.",
            );
            add(
                "expression",
                Definition,
                FullyManaged,
                "Preserve the stored parameter and bypass expression data.",
            );
            add(
                "preset_midi",
                Definition,
                FullyManaged,
                "Project the declared bank-free load message and verify its number and channel.",
            );
            add(
                "manual_links",
                Layout,
                FullyManaged,
                "Retain scene and program associations for manual selection. They send no MIDI.",
            );
            add(
                "positions",
                Layout,
                FullyManaged,
                "Resolve each zero-based preset position in its named setlist.",
            );
            add(
                "directory",
                Archive,
                InspectableOnly,
                "Use a complete checked directory per setlist to inspect occupancy and protection.",
            );
            add(
                "saved_contents",
                Device,
                Unknown,
                "Obtain independent saved-preset evidence. A directory and a working capture cannot prove saved contents.",
            );
            add(
                "setlist_creation",
                Device,
                Unsupported,
                "Provide the named setlists separately. Restore planning assigns positions within them.",
            );
            add(
                "models",
                Archive,
                InspectableOnly,
                "Compare model layouts and plugin references with a compatible target catalog.",
            );
            add(
                "asset_catalog",
                Archive,
                InspectableOnly,
                "Check the library names, generations and file pins. A selector or library name cannot establish installed content.",
            );
            add(
                "ir_library",
                Device,
                RequiresManualProvisioning,
                "Provide each impulse response in channel order and verify the installed content independently.",
            );
            add(
                "capture_library",
                Device,
                RequiresManualProvisioning,
                "Provide compatible Neural Captures of the required generation and verify their content.",
            );
            add(
                "asset_transfer",
                Device,
                Unsupported,
                "Keep independent copies or a retrieval method. Rigzen cannot extract or upload library content.",
            );
            add(
                "output_eq",
                Device,
                RequiresManualProvisioning,
                "Review global output EQ separately from EQ blocks in the preset.",
            );
        }
        Family::H90 => {
            add(
                "program",
                Definition,
                FullyManaged,
                "Rebuild the complete program, both effects, controls and stored properties.",
            );
            add(
                "routing",
                Definition,
                FullyManaged,
                "Reconstruct series or parallel routing inside the program.",
            );
            add(
                "assignments",
                Definition,
                FullyManaged,
                "Preserve target objects, local controller ranges, HotSwitch and expression assignments.",
            );
            add(
                "midi_assignments",
                Definition,
                FullyManaged,
                "Rebuild the stored MIDI CC records and endpoints within each program.",
            );
            add(
                "positions",
                Layout,
                FullyManaged,
                "Resolve one-based program slots and shared references in the intended playlist.",
            );
            add(
                "playlist",
                Archive,
                InspectableOnly,
                "Compare all 99 saved entries in the supplied playlist, including aliases.",
            );
            add(
                "saved_contents",
                Archive,
                InspectableOnly,
                "Compare complete supported program settings using saved data and resolved algorithm references.",
            );
            add(
                "playlist_creation",
                Device,
                Unsupported,
                "Prepare and select the correct playlist separately. Its name, ordering among other lists and other playlists are outside the layout.",
            );
            add(
                "algorithms",
                Archive,
                InspectableOnly,
                "Check effect references and the installation layout for each algorithm pair.",
            );
            add(
                "global_settings",
                Device,
                RequiresManualProvisioning,
                "Check system settings, insert configuration and global defaults used by programs and effects.",
            );
            add(
                "kill_dry",
                Device,
                RequiresManualProvisioning,
                "Confirm the global Kill Dry value where a program or effect inherits it.",
            );
        }
    }
    rules
}

pub(super) const LEGEND: [(Class, &str); 5] = [
    (
        FullyManaged,
        "The supported definition or placement is reproducible offline. Physical installation is assessed separately.",
    ),
    (
        InspectableOnly,
        "Rigzen can compare supplied evidence within this boundary.",
    ),
    (
        RequiresManualProvisioning,
        "The operator must provision or independently check this item.",
    ),
    (
        Unsupported,
        "Rigzen has no supported operation for this task.",
    ),
    (Unknown, "The available evidence cannot establish coverage."),
];

pub(super) fn reference(device: Option<Family>) -> Value {
    let mut devices = BTreeMap::new();
    for d in [Family::Qc, Family::H90] {
        if device.is_none_or(|want| want == d) {
            devices.insert(d, matrix(d));
        }
    }
    json!({"format":"rigzen.configuration-capabilities","version":1,
        "classifications":BTreeMap::from(LEGEND),"devices":devices,
        "offline_only":true,"device_access":false,"device_writes":0,
        "device_write_allowed":false,"hardware_ready":false})
}
