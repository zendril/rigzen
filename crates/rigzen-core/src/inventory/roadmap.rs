//! Editorial product scope is separate from operation states derived from these inputs.
//! Do not infer device verification from documentation or a zero gap count.
use super::*;
mod operations;

pub(super) fn areas(rows: &[Row]) -> Value {
    let measure = |kind: &str, stage: fn(&Stages) -> State| {
        let relevant = rows
            .iter()
            .filter(|r| r.kind == kind && stage(&r.stages) != NotApplicable);
        let total = relevant.clone().count();
        let ready = relevant.filter(|r| stage(&r.stages) == Supported).count();
        if total == 0 {
            Value::Null
        } else {
            json!({"kind":kind,"supported":ready,"total":total})
        }
    };
    let mut areas = json!([
        {"id":"qc_parameters","area":"QC models and parameters","status":"partial","source":"docs/roadmap.md",
         "player":"Describe a tone and adjust each named control in place.",
         "scope":"Catalog blocks and declared parameters, including gated, dependent and factory selectors.",
         "metric":"Named or declared block controls available for working edits","count":measure("qc_parameter",|s|s.live),
         "next":"Resolve missing domains and dependencies. Exercise one change, an unchanged repeat and a reversal per key.","test":"isolated_device"},
        {"id":"qc_performance","area":"QC scenes, switches and expression","status":"partial","source":"docs/roadmap.md",
         "player":"Change one scene without changing the other seven.",
         "scope":"Shared bypass, per-scene bypass and per-parameter scene assignment are separate.",
         "metric":"Scene bypass by block","count":measure("qc_bypass",|s|s.scene),
         "next":"Check the queued shared and scene trials, then scene-only parameters, latches, groups, labels, expression ranges and momentary actions. Verify physical response separately.","test":"isolated_device"},
        {"id":"qc_routing","area":"QC chains and routing","status":"partial","source":"docs/qc-chain.md",
         "metric":"Same-path operations eligible for a fresh check","count":measure("qc_chain",|s|s.live),
         "player":"Move, replace or remove a block inside a split and keep every path valid.",
         "scope":"Row placement, links, splits, mixers, sidechains, loop routing and assigned blocks have separate constraints.",
         "next":"Check the specific transfer, collapse, unlink and stereo prerequisites. Verify each saved route separately after departure.","test":"isolated_device"},
        {"id":"h90_parameters","area":"H90 algorithms, knobs and routing","status":"partial","source":"docs/h90-native.md",
         "player":"Choose effects on either side and revise a specific knob on the recalled example.",
         "scope":"Library coverage by side, series or parallel pair, gain, bypass, knobs, menus and timing dependencies.",
         "metric":"Editable knobs including restricted values","count":editable(rows),
         "next":"Exercise exact domains, positions and menu labels. Establish linked, synced and ambiguous values independently.","test":"isolated_device"},
        {"id":"h90_performance","area":"H90 performance and assignments","status":"partial","source":"docs/h90-native.md",
         "player":"Add, change or remove a controller mapping and preserve the other assignments.",
         "scope":"Each example lists the supported draft operations. A matching saved record leaves pedal response open.",
         "metric":"Assignment targets on library examples","count":assignment_choices(rows),
         "next":"Check mapping edits and preserved assignments after recall. Measure physical expression and HotSwitch behavior with a controller.","test":"physical_controller"},
        {"id":"persistence","area":"Save, recall, reopen and manage","status":"partial","source":"docs/h90-live-save.md",
         "player":"Keep an audition, switch away, recall and resume editing without losing manual changes.",
         "scope":"Free-slot creation, exact live recall, existing targets, checked adoption, rename and deletion are distinct operations.",
         "metric":"Knob save probes on editable examples","count":save_probes(rows),
         "next":"Close missing native fields and examine every recall discrepancy separately. Compare complete working state and all unrelated slots. Reopen from the definition.","test":"free_slot"},
        {"id":"midi","area":"Combined rigs and MIDI","status":"partial","source":"docs/roadmap.md",
         "player":"Select the right program on both devices with one action.",
         "metric":"Monitored native scene trials","count":native_trials(rows),
         "scope":"Paired selection, native outgoing messages and scene-specific control need separate proof.",
         "next":"Verify emitted program and control changes, channel, scene switches, both readbacks and a partial failure return.","test":"wired_devices"},
        {"id":"recovery","area":"Backup, restoration and recovery","status":"partial","source":"docs/roadmap.md",
         "player":"Recover a complete set on a replacement rig.",
         "metric":"Managed definitions reopened in isolated simulated storage","count":measure("managed_sound",|s|s.recovery.map_or(NotApplicable,|r|r.reopen)),
         "scope":"Private observations, saved definitions, dependencies and whole-device recovery have different guarantees.",
         "next":"Rehearse missing dependencies, slot conflicts, interruption and resumption offline. Verify full reconstruction separately on a spare target.","test":"spare_rig"},
        {"id":"audio","area":"Audio and measurement","status":"partial","source":"docs/roadmap.md",
         "player":"Know whether two revisions match in level and sound.",
         "scope":"Meters and captured audio comparisons do not establish signal through an external path or musical quality.",
         "next":"Run a known input through each route, compare headroom and level, then keep listening acceptance separate.","test":"signal_and_listening"},
        {"id":"migration","area":"Firmware and migration","status":"partial","source":"docs/roadmap.md",
         "player":"Know which settings still work after an update.",
         "scope":"Declarations, firmware gates and migration planning do not transfer evidence across versions.",
         "next":"Compare inventories, revalidate changed controls and repeat affected save and recall checks on the target version.","test":"target_firmware"}
    ]);
    operations::add(&mut areas, rows);
    areas
}

// Only editable or addable assignment choices are listed. A denominator covering all
// possible mappings is unavailable, so this can only be an absolute count.
fn assignment_choices(rows: &[Row]) -> Value {
    if !rows.iter().any(|r| r.kind == "h90_algorithm") {
        return Value::Null;
    }
    json!({"kind":"h90_assignment","available":rows.iter().filter(|r|r.kind=="h90_assignment").count()})
}

fn editable(rows: &[Row]) -> Value {
    let knobs = rows.iter().filter(|r| r.kind == "h90_knob");
    let total = knobs.clone().count();
    if total == 0 {
        return Value::Null;
    }
    json!({"kind":"h90_knob","editable":knobs.filter(|r|r.editable()).count(),"total":total})
}

fn native_trials(rows: &[Row]) -> Value {
    let trials = rows.iter().filter(|r| r.kind == "native_scene");
    let total = trials.clone().count();
    if total == 0 {
        return Value::Null;
    }
    json!({
        "kind":"native_scene","total":total,
        "configured":trials.clone().filter(|r|r.evidence["configured_pc"]==true).count(),
        "silent_controls":trials.clone().filter(|r|r.reason=="silent_control").count(),
        "configured_matches":trials.filter(|r|r.reason=="matching_pc_and_transition").count()
    })
}

fn save_probes(rows: &[Row]) -> Value {
    let knobs = rows.iter().filter(|r| r.kind == "h90_knob" && r.editable());
    let total = knobs.clone().count();
    if total == 0 {
        return Value::Null;
    }
    let passed = knobs.filter(|r| r.reason == "native_roundtrip").count();
    json!({"kind":"h90_knob","offline_passed":passed,"total":total})
}
