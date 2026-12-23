//! Only generated archives. These tests exercise the built executable, including stdio.
#[path = "profiles/device.rs"]
mod device;
#[path = "../../rigzen-core/tests/support/h90.rs"]
mod h90;
#[path = "../../rigzen-core/tests/support/qc.rs"]
mod qc;
#[path = "profiles/sound.rs"]
mod sound;
#[path = "support/source.rs"]
mod source;
use base64::{Engine, engine::general_purpose::STANDARD};
use rigzen_core::{digest, h90::sysex, qc::parse_binary, recipe::Recipe};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const FIRST: &str = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
const SECOND: &str = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";

fn native(id: &str, mix: u8) -> Vec<u8> {
    let (mut b, p) = h90::Builder::new(0x2f, 1);
    let program = b.sub(p + 4, 4);
    b.metadata(program, id);
    let side = b.sub(program + 12, 1);
    b.sub(program + 16, 0);
    let params = json!({"algorithm_name":"Room","product_id":"com.eventide.h9.room","version":"3",
      "mmix":mix,"dcay":2.5,"pdly":25,"hifq":3000,"size":50,"ermx":18,"diff":80,"mod_":11,"lolv":0,"hilv":0});
    let mut payload = STANDARD.encode(params.to_string()).into_bytes();
    payload.push(0);
    let v = b.append(&(payload.len() as u32).to_le_bytes());
    b.link(side + 4, v);
    b.append(&payload);
    b.0[p + 4..].to_vec()
}

fn save(path: &Path, value: Value) {
    fs::write(path, serde_json::to_vec_pretty(&value).unwrap()).unwrap()
}
fn get(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn manifest(folder: &Path, kind: &str) {
    let mut hashes = BTreeMap::new();
    for entry in fs::read_dir(folder).unwrap() {
        let f = entry.unwrap();
        let name = f.file_name().to_str().unwrap().to_owned();
        if name != "manifest.json" {
            hashes.insert(name, digest(&fs::read(f.path()).unwrap()));
        }
    }
    save(
        &folder.join("manifest.json"),
        json!({"schema":1,"kind":kind,"sha256":hashes}),
    );
}

fn qc_capture(path: &Path, position: u32, pc: u32) {
    qc_at(path, position, pc, 2)
}

fn qc_at(path: &Path, position: u32, pc: u32, scene: u8) {
    use qc::{bytes, value};
    fs::create_dir(path).unwrap();
    let mut grid = qc::grid(0.6, 8);
    let msg = [
        value(1, 3),
        value(2, 4),
        value(3, u32::MAX),
        value(4, u32::MAX),
        value(5, pc),
    ]
    .concat();
    grid.extend(bytes(16, &msg));
    for (tag, n) in [(16, 11), (17, 10), (33, 120)] {
        for _ in 0..n {
            grid.extend(bytes(tag, &[]));
        }
    }
    let mut snapshot = parse_binary(&grid).unwrap();
    snapshot.firmware = Some("4.1.0".into());
    snapshot.active_scene = Some(char::from(b'A' + scene));
    let slots:Vec<_>=(0..256).map(|i|json!({"position":i,"name":if i==position{"Example"}else{""},"has_key":i==position,"has_cloud_id":false,"is_readonly":false})).collect();
    let session = json!({"device":"Quad Cortex","firmware":"4.1.0","dirty":true,"position":position,"active_scene":scene,
        "directory":{"name":"Test","slots":slots}});
    save(
        &path.join("report.json"),
        json!({"source":"live_working_grid","qc":snapshot,"session":session}),
    );
    fs::write(path.join("working.pb"), grid).unwrap();
    manifest(path, "qc");
}

fn playlist(path: &Path, saved: bool) {
    playlist_at(path, saved, 1, false)
}

fn playlist_at(path: &Path, saved: bool, index: usize, drift: bool) {
    fs::create_dir(path).unwrap();
    let mut ids = [FIRST; 99];
    ids[1] = SECOND;
    ids[2] = SECOND;
    if drift {
        ids[98] = SECOND;
    }
    let raw = [
        h90::list_rows(&ids),
        h90::envelope(
            0x15,
            1,
            &if index == 1 {
                h90::current_body(1, SECOND)
            } else {
                h90::current_body_at(1, ids[index], index as u32)
            },
        ),
    ]
    .concat();
    let report = sysex::inspect(&raw).unwrap();
    save(
        &path.join("report.json"),
        json!({"source":"live_working_program","sysex":report,"saved_files":if saved{99}else{0}}),
    );
    fs::write(path.join("snapshot.syx"), raw).unwrap();
    if saved {
        let a = native(FIRST, 21);
        let b = native(SECOND, 38);
        for (i, id) in ids.iter().enumerate() {
            fs::write(
                path.join(format!("{:02}.pgm90", i + 1)),
                if *id == FIRST { &a } else { &b },
            )
            .unwrap();
        }
    }
    manifest(path, if saved { "h90_playlist" } else { "h90" });
}

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

const CREATE: &[&str] = &[
    "profile",
    "--qc",
    "primary",
    "--qc",
    "other",
    "--h90",
    "list",
    "--slot",
    "2",
    "--channel",
    "4",
    "--first-pc",
    "0",
    "--qc-device",
    "private-alias",
    "--protect-h90",
    "3",
    "--protect-qc",
    "9",
    "--out",
    "my rig.json",
];

impl Fixture {
    fn empty() -> Self {
        // Concurrent tests can observe the same clock tick, even in nanoseconds.
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "rigzen profile {} {} {}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    fn new() -> Self {
        let f = Self::empty();
        qc_capture(&f.0.join("primary"), 4, 1);
        qc_capture(&f.0.join("other"), 9, 2);
        playlist(&f.0.join("list"), true);
        f
    }
    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_rigzen"));
        c.current_dir(&self.0).args(args);
        c
    }
    fn ok(&self, args: &[&str]) -> String {
        let output = self.command(args).output().unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let s = String::from_utf8(output.stdout).unwrap();
        for secret in [FIRST, SECOND, "private-test-id", "private-alias"] {
            assert!(!s.contains(secret));
        }
        s
    }
    fn json(&self, args: &[&str]) -> Value {
        serde_json::from_str(&self.ok(args)).unwrap()
    }
    fn fail(&self, args: &[&str], reason: &str) {
        let output = self.command(args).output().unwrap();
        let message = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && output.stdout.is_empty() && message.contains(reason),
            "{args:?}: {message}"
        );
    }
}

// Give two occupied records the same title. Only positions and the
// independently bound private identities distinguish them.
fn bound(folder: &Path, order: u64) {
    let file = folder.join("report.json");
    let mut report = get(&file);
    let s = &mut report["session"];
    let position = s["position"].as_u64().unwrap();
    for i in [4, 5] {
        let row = &mut s["directory"]["slots"][i];
        row["name"] = json!("Example");
        row["has_key"] = json!(true);
    }
    s["dirty"] = json!(false);
    s["binding"] = json!({"observed_us":order,"device":digest(b"device"),"setlist":digest(b"setlist"),
        "preset":digest(&position.to_le_bytes()),"directory":digest(b"opaque directory"),"blank_records":[6,7,9]});
    save(&file, report);
    manifest(folder, "qc");
}

#[test]
fn checks_manual_reload_without_implying_saved_bytes() {
    let f = Fixture::new();
    let away = f.0.join("away");
    let back = f.0.join("back");
    qc_capture(&away, 5, 2);
    qc_capture(&back, 4, 1);
    bound(&f.0.join("primary"), 1);
    bound(&away, 2);
    bound(&back, 3);
    let args = &["qc-reload-check", "primary", "away", "back"];
    let report = f.json(args);
    assert_eq!(report["working_bytes_match"], true);
    assert_eq!(report["ordered_identity_matches"], true);
    assert_eq!(report["saved_state"], "unknown");
    assert_eq!(report["all_clean"], true);
    assert!(!report.to_string().contains(&digest(b"device")));
    f.fail(
        &["qc-reload-check", "primary", "primary", "back"],
        "different intermediate",
    );
    f.fail(
        &["qc-reload-check", "primary", "away", "primary"],
        "capture_not_later",
    );
    let grid = back.join("working.pb");
    let mut raw = fs::read(&grid).unwrap();
    raw.extend(qc::bytes(400, b"opaque change"));
    fs::write(&grid, raw).unwrap();
    manifest(&back, "qc");
    assert_eq!(f.json(args)["working_bytes_match"], false);
    let file = away.join("report.json");
    let mut r = get(&file);
    r["session"]["binding"]["preset"] = json!(digest(&4u64.to_le_bytes()));
    save(&file, r);
    manifest(&away, "qc");
    f.fail(args, "unexpected_preset_identity");
}

#[test]
fn edit_requires_all_execution_flags_and_an_intact_copy_before_opening_usb() {
    let f = Fixture::new();
    let args = [
        "qc-edit",
        "one.yaml",
        "--qc",
        "primary",
        "--copy",
        "missing",
        "--copy-id",
        "old",
    ];
    f.fail(&[&args[..], &["--execute"]].concat(), "required");
    f.fail(
        &[&args[..], &["--edit-id", "wrong", "--out", "attempt"]].concat(),
        "--execute",
    );
    f.fail(
        &[
            &args[..],
            &["--execute", "--edit-id", "wrong", "--out", "attempt"],
        ]
        .concat(),
        "copy.json",
    );
    assert!(!f.0.join("attempt").exists());
}

#[test]
fn copy_command_is_offline_by_default_and_rejects_stale_execution_before_usb() {
    let f = Fixture::new();
    let later = f.0.join("later");
    qc_capture(&later, 4, 1);
    bound(&later, 20);
    bound(&f.0.join("primary"), 10);
    f.ok(CREATE);
    let args = [
        "qc-copy",
        "--profile",
        "my rig.json",
        "--check",
        "later",
        "--destination",
        "6",
        "--name",
        "Trial",
    ];
    let result = f.json(&args);
    let id = result["copy_id"].as_str().unwrap();
    assert_eq!(id.len(), 64);
    assert_eq!(result["blockers"], json!([]));
    assert!(!result.to_string().contains(&digest(b"device")));
    f.fail(&[&args[..], &["--execute"]].concat(), "required");
    f.fail(
        &[&args[..], &["--copy-id", id, "--out", "attempt"]].concat(),
        "--execute",
    );
    let mut moved = args;
    moved[6] = "7";
    let exec = ["--execute", "--copy-id", id, "--out", "attempt"];
    f.fail(&[&moved[..], &exec].concat(), "copy ID mismatch");
    for (position, name, reason) in [
        ("9", "Trial", "destination_protected"),
        ("6", "../unsafe", "unsafe_native_filename"),
        ("4", "Trial", "destination_is_source"),
    ] {
        moved[6] = position;
        moved[8] = name;
        f.fail(&[&moved[..], &exec].concat(), reason);
    }
    assert!(!f.0.join("attempt").exists());
}

#[test]
fn qc_preflight_rechecks_policy_and_identity_even_when_the_names_match() {
    let f = Fixture::new();
    let later = f.0.join("later");
    qc_capture(&later, 4, 1);
    bound(&later, 20);
    bound(&f.0.join("primary"), 10);
    let summary = f.json(CREATE).to_string();
    assert!(!summary.contains(&digest(b"device")) && !summary.contains("blank_records"));
    let mut r = Recipe::parse(
        f.ok(&["recipe", "--profile", "my rig.json", "--scene", "H"])
            .as_bytes(),
    )
    .unwrap();
    r.qc.as_mut().unwrap().controls[0].value = 3.;
    fs::write(f.0.join("test.yaml"), r.yaml().unwrap()).unwrap();
    let p = f.json(&["plan", "test.yaml", "--profile", "my rig.json"]);
    let id = p["plan_id"].as_str().unwrap();
    let run = |check: &str, dest: &str, name: &str, reason: &str| {
        let out = f
            .command(&[
                "qc-preflight",
                "test.yaml",
                "--profile",
                "my rig.json",
                "--plan-id",
                id,
                "--check",
                check,
                "--destination",
                dest,
                "--name",
                name,
            ])
            .output()
            .unwrap();
        assert_eq!(
            out.status.success(),
            reason.is_empty(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["device_write_allowed"], false);
        assert_eq!(report["saved_state"], "unknown");
        if !reason.is_empty() {
            assert!(
                report["blockers"]
                    .as_array()
                    .unwrap()
                    .contains(&json!(reason)),
                "{report}"
            );
        }
        report["check_id"].clone()
    };
    let clean = run("later", "6", "Trial", "");
    assert_ne!(clean, run("later", "7", "Trial", ""));
    assert_ne!(clean, run("later", "6", "New name", ""));
    run("primary", "6", "Trial", "capture_not_later");
    run("other", "6", "Trial", "missing_capture_binding");
    run("later", "4", "Trial", "destination_is_source");
    run("later", "5", "Trial", "destination_has_metadata");
    run("later", "6", "eXample", "name_collision");
    run("later", "8", "Trial", "destination_record_not_blank");
    run("later", "9", "Trial", "destination_protected");
    let file = later.join("report.json");
    let base = get(&file);
    for (key, reason) in [
        ("device", "device_changed"),
        ("setlist", "setlist_changed"),
        ("preset", "unexpected_preset_identity"),
        ("directory", "directory_bytes_changed"),
    ] {
        let mut data = base.clone();
        data["session"]["binding"][key] = json!(digest(b"replacement"));
        save(&file, data);
        manifest(&later, "qc");
        run("later", "6", "Trial", reason);
    }
    let mut dirty = base.clone();
    dirty["session"]["dirty"] = json!(true);
    save(&file, dirty);
    manifest(&later, "qc");
    run("later", "6", "Trial", "unsaved_edits_possible");
    let mut changed = base.clone();
    changed["session"]["active_scene"] = json!(3);
    changed["qc"]["active_scene"] = json!("D");
    save(&file, changed);
    manifest(&later, "qc");
    run("later", "6", "Trial", "source_scene_changed");
    let mut malformed = base.clone();
    malformed["session"]["binding"]["blank_records"] = json!([4, 6]);
    save(&file, malformed);
    manifest(&later, "qc");
    f.fail(
        &["summary", "--qc", "later"],
        "invalid QC blank record evidence",
    );
    save(&file, base);
    let grid = later.join("working.pb");
    let mut raw = fs::read(&grid).unwrap();
    raw.extend(qc::bytes(400, b"opaque"));
    fs::write(&grid, raw).unwrap();
    manifest(&later, "qc");
    run("later", "6", "Trial", "working_bytes_changed");
    r.qc.as_mut().unwrap().controls[0].value = 1.;
    fs::write(f.0.join("test.yaml"), r.yaml().unwrap()).unwrap();
    f.fail(
        &[
            "qc-preflight",
            "test.yaml",
            "--profile",
            "my rig.json",
            "--plan-id",
            id,
            "--check",
            "later",
            "--destination",
            "6",
            "--name",
            "Trial",
        ],
        "plan or source changed",
    );
}

#[test]
fn stage_and_recover_check_pinned_bytes_even_when_the_candidate_is_lost() {
    let f = Fixture::new();
    f.ok(CREATE);
    let source = fs::read(f.0.join("primary/working.pb")).unwrap();
    let mut r = Recipe::parse(
        f.ok(&["recipe", "--profile", "my rig.json", "--scene", "H"])
            .as_bytes(),
    )
    .unwrap();
    let recipe = f.0.join("test.yaml");
    let plan = || f.json(&["plan", "test.yaml", "--profile", "my rig.json"]);
    fn stage<'a>(id: &'a str, dir: &'a str) -> [&'a str; 8] {
        [
            "stage",
            "test.yaml",
            "--profile",
            "my rig.json",
            "--plan-id",
            id,
            "--out",
            dir,
        ]
    }
    fs::write(&recipe, r.yaml().unwrap()).unwrap();
    let noop = plan();
    assert_eq!(noop["staging"]["blocked"], "no pending changes");
    r.qc.as_mut().unwrap().controls[0].value = 3.25;
    fs::write(&recipe, r.yaml().unwrap()).unwrap();
    let p = plan();
    let id = p["plan_id"].as_str().unwrap();
    assert_eq!(
        p["staging"]["files"]["qc"]["original_sha256"],
        digest(&source)
    );
    assert_eq!(p["staging"]["files"]["qc"]["source"], "qc_working_grid");
    let args = stage(noop["plan_id"].as_str().unwrap(), "bad");
    f.fail(&args, "changed");
    assert!(!f.0.join("bad").exists());
    let args = stage(id, "primary/subfolder");
    f.fail(&args, "outside captures");
    let args = stage(id, "stage");
    let result = f.json(&args);
    assert_eq!(result["files"], p["staging"]["files"]);
    f.fail(&args, "without overwriting");
    let folder = f.0.join("stage");
    let original = folder.join("original.pb");
    let candidate = folder.join("candidate.pb");
    let review = folder.join("review.json");
    assert_eq!(fs::read(&original).unwrap(), source);
    let new = fs::read(&candidate).unwrap();
    assert_eq!(digest(&new), result["files"]["qc"]["candidate_sha256"]);
    let grid = parse_binary(&new).unwrap();
    let before = parse_binary(&source).unwrap();
    let key = "R4C7.param[0]";
    assert_eq!(
        grid.scene_controls[key][..7],
        before.scene_controls[key][..7]
    );
    assert!((grid.parameters[key].display[7].unwrap() - 3.25).abs() < 0.0001);
    assert_eq!(
        serde_json::to_value(grid.midi).unwrap(),
        serde_json::to_value(before.midi).unwrap()
    );
    let verify = &["verify-stage", "stage", "--plan-id", id];
    assert_eq!(f.json(verify), result);
    fs::write(&candidate, &source).unwrap();
    f.fail(verify, "checksum mismatch");
    fs::remove_file(&candidate).unwrap();
    let recover = &["recover", "stage", "--plan-id", id, "--out", "safe"];
    let saved_review = fs::read(&review).unwrap();
    fs::write(&review, b"{}").unwrap();
    f.fail(recover, "review does not match");
    fs::write(&review, saved_review).unwrap();
    fs::write(&original, &new).unwrap();
    f.fail(recover, "checksum mismatch");
    assert!(!f.0.join("safe").exists());
    fs::write(&original, &source).unwrap();
    assert_eq!(f.json(recover)["sha256"]["original.pb"], digest(&source));
    f.fail(recover, "without overwriting");
    assert_eq!(fs::read(f.0.join("safe/original.pb")).unwrap(), source);
    assert_eq!(fs::read(f.0.join("primary/working.pb")).unwrap(), source);
}

#[test]
fn active_h90_edit_marker_blocks_the_entire_stage() {
    let f = Fixture::new();
    f.ok(CREATE);
    let mut r = Recipe::parse(f.ok(&["recipe", "--profile", "my rig.json"]).as_bytes()).unwrap();
    r.qc.as_mut().unwrap().controls[7].value = 3.;
    r.h90
        .as_mut()
        .unwrap()
        .controls
        .iter_mut()
        .find(|s| s.address == "A.mmix")
        .unwrap()
        .value = 20.;
    fs::write(f.0.join("both.yaml"), r.yaml().unwrap()).unwrap();
    let plan = f.json(&["plan", "both.yaml", "--profile", "my rig.json"]);
    assert_eq!(plan["staging"]["blocked"], "H90 working edit marker is set");
    assert_eq!(plan["staging"]["files"], json!({}));
    f.fail(
        &[
            "stage",
            "both.yaml",
            "--profile",
            "my rig.json",
            "--plan-id",
            plan["plan_id"].as_str().unwrap(),
            "--out",
            "rejected",
        ],
        "edit marker",
    );
    assert!(!f.0.join("rejected").exists());
}

#[test]
fn profile_keeps_working_and_saved_separate_and_follows_protected_aliases() {
    let f = Fixture::new();
    let summary = f.json(CREATE);
    let c = &summary["captures"];
    assert_eq!(c["qc"][0]["dirty"], true);
    assert_eq!(c["qc"][0]["saved_state"], "unknown");
    assert_eq!(summary["qc"]["active_scene"], "C");
    assert_eq!(summary["qc"]["firmware"], "4.1.0");
    assert_eq!(c["qc"][1]["protected"], true);
    assert_eq!(c["h90"]["selected_program_slots"], json!([2, 3]));
    assert_eq!(c["h90"]["protected"], true);
    assert_eq!(c["h90"]["edit_marker"], 1);
    assert_eq!(summary["h90_comparison"]["matched"], 0);
    assert_eq!(
        summary["h90_comparison"]["unresolved"]
            .as_array()
            .unwrap()
            .len(),
        9
    );
    assert_eq!(
        summary["h90_comparison"]["differences"],
        json!([
            {"side":"A","key":"mmix","unit":"%","saved":38.0,"working":0.0}
        ])
    );
    let warnings = c["warnings"].as_array().unwrap();
    for reason in [
        "qc_dirty",
        "h90_control_comparison_incomplete",
        "h90_working_controls_differ",
        "h90_possible_unsaved_edits",
        "shared_h90_program",
        "h90_referenced_by_protected_qc",
        "on_load_links_only_scene_routes_unknown",
    ] {
        assert!(warnings.contains(&json!(reason)));
    }
    let inspect = f.json(&["inspect", "--profile", "my rig.json"]);
    assert_eq!(inspect["sysex"]["working"]["controls"][0]["value"], 0.0);
    assert_eq!(inspect["h90"]["algorithm_data"]["A"]["mmix"], 38);
    let report = f.json(&["links", "--profile", "my rig.json"]);
    assert_eq!(c["links"], report);
    assert_eq!(report["programs"][0]["references"][1]["playlist_slot"], 3);
    assert_eq!(report["programs"][0]["references"][0]["playlist_slot"], 2);
    assert_eq!(report["unresolved"], json!([]));
    assert_eq!(
        report["programs"][0]["references"][0]["active_scene_at_capture"],
        "C"
    );
    let file = f.0.join("my rig.json");
    assert_eq!(get(&file)["qc"][0]["folder"], "primary");
    let initial = fs::read(&file).unwrap();
    f.fail(CREATE, "without overwriting");
    assert_eq!(fs::read(file).unwrap(), initial);
}

#[test]
fn input_and_policy_changes_invalidate_bindings() {
    let f = Fixture::new();
    f.ok(CREATE);
    let file = f.0.join("my rig.json");
    let mut recipe = Recipe::parse(
        f.ok(&["recipe", "--profile", "my rig.json", "--block", "A"])
            .as_bytes(),
    )
    .unwrap();
    let mix = recipe
        .h90
        .as_mut()
        .unwrap()
        .controls
        .iter_mut()
        .find(|row| row.address == "A.mmix")
        .unwrap();
    assert_eq!(mix.base, 38.);
    mix.value = 42.;
    let yaml = recipe.yaml().unwrap();
    fs::write(f.0.join("tone.yaml"), &yaml).unwrap();
    let args = ["plan", "tone.yaml", "--profile", "my rig.json"];
    let plan = f.json(&args);
    assert_eq!(plan["differences"][0]["status"], "change");
    assert_eq!(plan["captures"]["h90"]["protected"], true);
    assert_eq!(plan["offline_only"], true);
    f.fail(&["plan", "tone.yaml", "--h90", "list/02.pgm90"], "binding");
    let original = get(&file);
    for (key, value) in [("slot", json!(3)), ("qc_device", json!("renamed"))] {
        let mut changed = original.clone();
        changed[key] = value;
        save(&file, changed);
        f.fail(&args, "binding");
    }
    let mut changed = original.clone();
    changed["policy"]["protected_h90_slots"] = json!([]);
    save(&file, changed.clone());
    f.fail(&args, "binding");
    changed["policy"]["channel"] = json!(0);
    save(&file, changed);
    f.fail(&args, "MIDI channel");
    save(&file, original);
    let other = f.0.join("other");
    let mut report = get(&other.join("report.json"));
    report["session"]["dirty"] = json!(false);
    save(&other.join("report.json"), report);
    f.fail(&args, "checksum mismatch");
    manifest(&other, "qc");
    f.fail(&args, "manifest changed");
}

#[test]
fn rehashed_same_title_swaps_and_alias_drift_are_rejected_even_off_target() {
    let f = Fixture::new();
    let dir = f.0.join("list");
    let a = dir.join("01.pgm90");
    let b = dir.join("99.pgm90");
    fs::copy(dir.join("02.pgm90"), &a).unwrap();
    manifest(&dir, "h90_playlist");
    f.fail(&["verify", "list"], "identity mismatch");
    f.fail(CREATE, "identity mismatch");
    assert!(!f.0.join("my rig.json").exists());
    fs::copy(&b, &a).unwrap();
    fs::write(b, native(FIRST, 65)).unwrap();
    manifest(&dir, "h90_playlist");
    f.fail(
        &["summary", "--h90", "list", "--slot", "2"],
        "different files for shared",
    );
}

#[test]
fn distinguishes_snapshots_and_validates_cross_file_evidence() {
    let f = Fixture::new();
    let dir = f.0.join("working");
    playlist(&dir, false);
    let working = f.json(&["summary", "--h90", "working"]);
    assert!(working["h90"].is_null());
    assert!(working.get("h90_comparison").is_none());
    assert!(working["captures"]["h90"]["selected_saved_slot"].is_null());
    f.fail(
        &["summary", "--h90", "working", "--slot", "2"],
        "playlist capture",
    );
    f.fail(
        &["summary", "--h90", "list", "--slot", "100"],
        "outside captured",
    );
    f.fail(
        &["summary", "--h90", "list", "--qc", "primary/working.pb"],
        "loose files",
    );
    let r = f.json(&["summary", "--qc", "primary", "--h90", "list"]);
    assert_eq!(r["captures"]["h90"]["selected_saved_slot"], 2);
    let report = dir.join("report.json");
    let mut tampered = get(&report);
    tampered["sysex"]["working"]["edit_marker"] = json!(0);
    save(&report, tampered);
    manifest(&dir, "h90");
    f.fail(&["verify", "working"], "report and snapshot disagree");
    let dir = f.0.join("primary");
    let report = dir.join("report.json");
    let mut tampered = get(&report);
    tampered["session"]["active_scene"] = json!(6);
    save(&report, tampered);
    manifest(&dir, "qc");
    f.fail(
        &["summary", "--qc", "primary"],
        "report and working grid disagree",
    );
}

#[test]
fn mcp_uses_the_same_immutable_profile_as_cli() {
    let f = Fixture::new();
    f.ok(CREATE);
    let config = f.json(&["mcp-config", "--profile", "my rig.json"]);
    let args = config["mcpServers"]["rigzen"]["args"].as_array().unwrap();
    assert_eq!(args.len(), 3);
    assert_eq!(args[1], "--profile");
    assert!(Path::new(args[2].as_str().unwrap()).is_absolute());
    let cli = f.json(&["summary", "--profile", "my rig.json"]);
    let patch = f.json(&["h90-patch", "--profile", "my rig.json"]);
    assert_eq!(patch["format"], "rigzen.h90-patch");
    assert_eq!(patch["h90"]["routing"]["status"], "unresolved");
    let yaml = f.ok(&["recipe", "--profile", "my rig.json", "--scene", "H"]);
    fs::write(f.0.join("scene.yaml"), &yaml).unwrap();
    let preview = f.json(&["plan", "scene.yaml", "--profile", "my rig.json"]);
    let mut child = Command::new(env!("CARGO_BIN_EXE_rigzen"))
        .args(args.iter().map(|s| s.as_str().unwrap()))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut send = |msg: Value| {
        writeln!(input, "{msg}").unwrap();
        if msg.get("id").is_none() {
            return Value::Null;
        }
        let response: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
        assert_eq!(response["id"], msg["id"]);
        response["result"].clone()
    };
    send(
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}),
    );
    send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
    let call = |id: u8, name: &str, arguments: Value| json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":arguments}});
    assert_eq!(
        send(call(2, "inspect_rig", json!({"compact":true})))["structuredContent"],
        cli
    );
    fs::write(f.0.join("list/02.pgm90"), b"changed after startup").unwrap();
    assert_eq!(
        send(call(7, "draft_h90_patch", json!({})))["structuredContent"],
        patch
    );
    assert_eq!(
        send(call(8, "draft_h90_patch", json!({"path":"elsewhere"})))["isError"],
        true
    );
    f.fail(
        &["summary", "--profile", "my rig.json"],
        "checksum mismatch",
    );
    assert_eq!(
        send(call(3, "inspect_links", json!({})))["structuredContent"],
        cli["captures"]["links"]
    );
    assert_eq!(
        send(call(4, "inspect_links", json!({"channel":3})))["isError"],
        true
    );
    assert_eq!(
        send(call(5, "draft_recipe", json!({"scene":"H"})))["structuredContent"]["recipe"],
        yaml
    );
    assert_eq!(
        send(call(6, "plan_changes", json!({"recipe":yaml})))["structuredContent"],
        preview
    );
    drop(input);
    assert!(child.wait().unwrap().success());
}

#[test]
fn protects_aliases_without_guessing_at_unresolved_dependencies() {
    let f = Fixture::new();
    f.ok(CREATE);
    let file = f.0.join("my rig.json");
    let mut data = get(&file);
    data["policy"]["protected_qc_positions"] = json!([]);
    data["policy"]["channel"] = json!(6);
    save(&file, data.clone());
    let summary = f.json(&["summary", "--profile", "my rig.json"]);
    let evidence = &summary["captures"];
    assert_eq!(evidence["h90"]["protected"], true);
    assert_eq!(evidence["links"]["programs"], json!([]));
    assert_eq!(evidence["links"]["unresolved"].as_array().unwrap().len(), 2);
    assert!(
        evidence["warnings"]
            .as_array()
            .unwrap()
            .contains(&json!("selected_h90_not_linked_to_primary_qc"))
    );
    data["slot"] = json!(1);
    save(&file, data.clone());
    let summary = f.json(&["summary", "--profile", "my rig.json"]);
    assert_eq!(summary["captures"]["h90"]["protected"], false);
    assert_eq!(
        summary["captures"]["h90"]["working_is_selected_program"],
        false
    );
    data["policy"]["protected_h90_slots"] = json!([0]);
    save(&file, data.clone());
    f.fail(
        &["summary", "--profile", "my rig.json"],
        "protected position",
    );
    data["policy"]["protected_h90_slots"] = json!([2, 2]);
    save(&file, data);
    f.fail(
        &["summary", "--profile", "my rig.json"],
        "protected position",
    );
    f.fail(
        &["summary", "--profile", "my rig.json", "--demo"],
        "cannot be used",
    );
}

#[test]
fn same_title_and_layout_cannot_retarget_a_capture_recipe() {
    let f = Fixture::new();
    let draft = f.ok(&["recipe", "--h90", "list", "--slot", "2", "--block", "A"]);
    fs::write(f.0.join("draft.yaml"), draft).unwrap();
    f.fail(
        &["plan", "draft.yaml", "--h90", "list", "--slot", "1"],
        "binding",
    );
    let plan = f.json(&["plan", "draft.yaml", "--h90", "list"]);
    assert_eq!(plan["differences"], json!([]));
    assert_eq!(plan["h90_comparison"]["differences"][0]["saved"], 38.0);
    let raw = f.ok(&["recipe", "--h90", "list/02.pgm90", "--block", "A"]);
    fs::write(f.0.join("raw.yaml"), raw).unwrap();
    f.fail(&["plan", "raw.yaml", "--h90", "list"], "binding");
}

#[test]
fn compares_only_the_same_program_and_side_even_with_identical_titles() {
    let f = Fixture::new();
    let other = f.json(&["summary", "--h90", "list", "--slot", "1"]);
    assert_eq!(
        other["h90_comparison"],
        json!({"status":"unavailable","reason":"different_program"})
    );
    let alias = f.json(&["summary", "--h90", "list", "--slot", "3"]);
    let loose = f.json(&[
        "inspect",
        "--h90",
        "list/02.pgm90",
        "--sysex",
        "list/snapshot.syx",
    ]);
    assert_eq!(alias["h90_comparison"], loose["h90_comparison"]);
    assert_eq!(loose["h90_comparison"]["differences"][0]["working"], 0.0);
    let mut saved = native(SECOND, 0);
    fs::write(f.0.join("test.pgm90"), &saved).unwrap();
    let args = [
        "summary",
        "--h90",
        "test.pgm90",
        "--sysex",
        "list/snapshot.syx",
    ];
    let zero = f.json(&args);
    assert_eq!(zero["h90_comparison"]["matched"], 1);
    assert_eq!(zero["h90_comparison"]["differences"], json!([]));
    assert_eq!(zero["sysex"]["working"]["edit_marker"], 1);
    let offset = saved.windows(4).position(|s| s == b"mock").unwrap();
    saved[offset..offset + 4].copy_from_slice(b"diff");
    fs::write(f.0.join("test.pgm90"), saved).unwrap();
    let different = f.json(&args);
    assert_eq!(different["h90_comparison"]["matched"], 0);
    assert_eq!(
        different["h90_comparison"]["unresolved"][0]["reason"],
        "preset_identity_unverified"
    );
    assert!(!loose.to_string().contains("mock"));
}

#[test]
fn historical_inputs_are_pinned_dependencies_only() {
    let f = Fixture::new();
    let mut args = vec![
        "profile",
        "--qc",
        "primary",
        "--reference-qc",
        "other/working.pb",
        "--h90",
        "list",
        "--slot",
        "2",
        "--channel",
        "4",
        "--first-pc",
        "0",
        "--out",
        "local.json",
    ];
    let result = f.json(&args);
    let evidence = &result["captures"];
    assert_eq!(evidence["qc"][0]["source"], "working_capture");
    let historical = &evidence["qc"][1];
    assert_eq!(historical["source"], "historical_export");
    assert_eq!(historical["protected"], true);
    for key in ["active_scene", "position", "dirty", "read_only"] {
        assert!(historical.get(key).is_none());
    }
    assert_eq!(evidence["h90"]["protected"], true);
    let links = f.json(&["links", "--profile", "local.json"]);
    assert_eq!(links["historical_qc_indices"], json!([1]));
    assert_eq!(links["programs"][0]["shared"], true);
    let second = &links["programs"][0]["references"][1];
    assert_eq!(second["qc_index"], 1);
    assert!(second.get("active_scene_at_capture").is_none());
    let path = f.0.join("local.json");
    let mut profile = get(&path);
    assert_eq!(profile["reference_qc"][0]["file"], "other/working.pb");
    let draft = f.ok(&["recipe", "--profile", "local.json", "--scene", "B"]);
    fs::write(f.0.join("draft.yaml"), draft).unwrap();
    args[4] = "primary/working.pb";
    f.fail(&args, "duplicate QC reference");
    fs::copy(f.0.join("primary/working.pb"), f.0.join("other/working.pb")).unwrap();
    f.fail(
        &["summary", "--profile", "local.json"],
        "QC reference changed",
    );
    profile["reference_qc"] = json!([]);
    save(&path, profile.clone());
    f.fail(
        &["plan", "draft.yaml", "--profile", "local.json"],
        "binding",
    );
    profile["qc"] = json!([]);
    save(&path, profile);
    f.fail(
        &["summary", "--profile", "local.json"],
        "requires a QC capture",
    );
}

const PAIR: &[&str] = &[
    "--before-qc",
    "earlier",
    "--before-h90",
    "before-list",
    "--qc",
    "primary",
    "--h90",
    "list",
];

const PRESET_MAP: &[&str] = &["--preset-change", "--channel", "4", "--first-pc", "0"];

#[test]
fn preset_check_binds_the_map_and_log_and_separates_slot_from_program() {
    let f = Fixture::new();
    qc_at(&f.0.join("earlier"), 5, 0, 2);
    bound(&f.0.join("earlier"), 10);
    bound(&f.0.join("primary"), 20);
    playlist_at(&f.0.join("before-list"), true, 0, false);
    let mut args = [PAIR, PRESET_MAP].concat();
    let summary = |args: &[&str]| f.json(&[&["summary"][..], args].concat());
    let initial = summary(&args);
    let s = &initial["captures"]["preset_check"];
    assert!(initial["captures"].get("scene_check").is_none());
    assert_eq!(s["from_position"], 5);
    assert_eq!(s["to_position"], 4);
    assert_eq!(s["qc_identity_order_checked"], true);
    assert_eq!(s["predicted_slot"], 2);
    assert_eq!(s["predicted_pc"], 1);
    assert_eq!(s["h90_program_changed"], true);
    assert_eq!(s["working_slot_matches"], true);
    assert_eq!(s["working_program_matches"], true);
    assert_eq!(s["saved_files_unchanged"], 99);
    assert_eq!(s["midi_comparison"]["status"], "no_log");
    assert_eq!(s["recall_cause_verified"], false);
    let path = f.0.join("events.json");
    let pc = |t: u16, p: u8| json!({"kind":"program_change","at_ms":t,"program":p,"channel":4});
    let events = |messages: Value| {
        save(
            &path,
            json!({"schema":1,"duration_ms":5000,"events":messages}),
        )
    };
    args.extend(["--midi-log", "events.json"]);
    events(json!([]));
    let silent = summary(&args);
    assert_eq!(
        silent["captures"]["preset_check"]["midi_comparison"]["status"],
        "no_pc_or_cc"
    );
    assert_ne!(
        silent["captures"]["capture_id"],
        initial["captures"]["capture_id"]
    );
    events(json!([pc(20, 1)]));
    let observed = summary(&args);
    assert_eq!(
        observed["captures"]["preset_check"]["midi_comparison"]["status"],
        "single_expected_pc"
    );
    assert_eq!(
        observed["captures"]["preset_check"]["midi_source_verified"],
        false
    );
    let conf = f.json(&[&["mcp-config"][..], &args].concat());
    let configured = conf["mcpServers"]["rigzen"]["args"].as_array().unwrap();
    let flags = configured
        .iter()
        .skip(1)
        .map(|v| v.as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(summary(&flags), observed);
    let recipe = f.ok(&[&["recipe", "--scene", "C"][..], &args].concat());
    fs::write(f.0.join("check.yaml"), recipe).unwrap();
    fn plan<'a>(flags: &[&'a str]) -> Vec<&'a str> {
        [&["plan", "check.yaml"][..], flags].concat()
    }
    assert_eq!(
        f.json(&plan(&args))["captures"]["preset_check"],
        observed["captures"]["preset_check"]
    );
    args[12] = "1";
    let remapped = summary(&args);
    assert_eq!(remapped["captures"]["preset_check"]["predicted_slot"], 1);
    assert_eq!(
        remapped["captures"]["preset_check"]["working_slot_matches"],
        false
    );
    f.fail(&plan(&args), "binding");
    args[12] = "0";
    events(json!([pc(1, 0), pc(10, 1), pc(30, 1)]));
    f.fail(&plan(&args), "binding");
    playlist_at(&f.0.join("alias"), true, 2, false);
    args[7] = "alias";
    let alias = summary(&args);
    let p = &alias["captures"]["preset_check"];
    assert_eq!(p["working_slot_matches"], false);
    assert_eq!(p["working_program_matches"], true);
    assert_eq!(p["midi_comparison"]["matching_pc_count"], 2);
    assert_eq!(p["midi_comparison"]["status"], "multiple_program_values");
    assert_eq!(
        p["midi_activity"]["channels"]["4"]["programs"],
        json!([0, 1, 1])
    );
    assert_eq!(
        p["midi_activity"]["channels"]["4"]["repeated_program_values"],
        1
    );
    args[10] = "3";
    let unresolved = summary(&args);
    let p = &unresolved["captures"]["preset_check"];
    assert!(p["predicted_pc"].is_null() && p["working_slot_matches"].is_null());
    assert_eq!(p["midi_comparison"]["status"], "on_load_unresolved");
    assert!(
        !unresolved["captures"]["links"]["unresolved"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn preset_checks_refuse_stale_changed_and_unmapped_inputs() {
    let f = Fixture::new();
    qc_at(&f.0.join("earlier"), 5, 0, 3);
    playlist_at(&f.0.join("before-list"), true, 0, false);
    let args = [&["summary"][..], PAIR, PRESET_MAP].concat();
    f.fail(&args, "unchanged directory");
    bound(&f.0.join("earlier"), 20);
    bound(&f.0.join("primary"), 15);
    f.fail(&args, "capture_not_later");
    bound(&f.0.join("primary"), 25);
    f.fail(
        &[&["summary"][..], PAIR].concat(),
        "position or directory changed",
    );
    f.fail(
        &[&["summary"][..], PAIR, &["--preset-change"]].concat(),
        "--first-pc",
    );
    f.fail(
        &[&["summary"][..], PAIR, &["--channel", "1"]].concat(),
        "--preset-change",
    );
    f.fail(&[&["summary"][..], PRESET_MAP].concat(), "--before-qc");
    let mut bad = args.clone();
    bad[11] = "17";
    f.fail(&bad, "MIDI channel");
    bad[11] = "4";
    bad[13] = "128";
    f.fail(&bad, "first PC");
    bad[13] = "0";
    bad[2] = "primary";
    f.fail(&bad, "different QC positions");
    let folder = f.0.join("before-list");
    for slot in [2, 3] {
        fs::write(folder.join(format!("{slot:02}.pgm90")), native(SECOND, 26)).unwrap();
    }
    manifest(&folder, "h90_playlist");
    f.fail(&args, "saved H90 files changed");
}

#[test]
fn scene_check_separates_program_identity_from_alias_position_and_midi() {
    let f = Fixture::new();
    qc_at(&f.0.join("earlier"), 4, 1, 6);
    playlist_at(&f.0.join("before-list"), false, 2, false);
    let summary = f.json(&[&["summary"][..], PAIR].concat());
    let check = &summary["captures"]["scene_check"];
    assert_eq!(check["before"]["scene"], "G");
    assert_eq!(check["after"]["scene"], "C");
    assert_eq!(check["before"]["working_slot"], 3);
    assert_eq!(check["after"]["working_slot"], 2);
    assert_eq!(check["h90_slot_changed"], true);
    assert_eq!(check["h90_program_changed"], false);
    assert_eq!(check["h90_snapshot_bytes_changed"], true);
    assert_eq!(check["recall_cause_verified"], false);
    assert!(check["midi_log"].is_null());
    assert_eq!(summary["qc"]["active_scene"], "C");
    let mut args = PAIR.to_vec();
    args[3] = "list";
    let same = f.json(&[&["summary"][..], &args].concat());
    assert_eq!(
        same["captures"]["scene_check"]["h90_snapshot_bytes_changed"],
        false
    );
    playlist_at(&f.0.join("distinct"), false, 0, false);
    args[3] = "distinct";
    let other = f.json(&[&["summary"][..], &args].concat());
    assert_eq!(
        other["captures"]["scene_check"]["h90_program_changed"],
        true
    );
    let path = f.0.join("events.json");
    let mut log = json!({"schema":1,"duration_ms":4000,"events":[{"kind":"program_change","at_ms":11,"channel":4,"program":1}]});
    save(&path, log.clone());
    args.extend(["--midi-log", "events.json"]);
    let observed = f.json(&[&["summary"][..], &args].concat());
    let scene = &observed["captures"]["scene_check"];
    assert_eq!(scene["midi_log"], log);
    assert_eq!(
        scene["midi_activity"]["channels"]["4"]["programs"],
        json!([1])
    );
    assert_eq!(scene["midi_source_verified"], false);
    assert_eq!(scene["recall_cause_verified"], false);
    let config = f.json(&[&["mcp-config"][..], &args].concat());
    let configured = config["mcpServers"]["rigzen"]["args"].as_array().unwrap();
    let mut replay = vec!["summary"];
    replay.extend(configured.iter().skip(1).map(|v| v.as_str().unwrap()));
    assert_eq!(f.json(&replay), observed);
    let recipe = f.ok(&[&["recipe", "--scene", "C"][..], &args].concat());
    fs::write(f.0.join("draft.yaml"), recipe).unwrap();
    let plan = [&["plan", "draft.yaml"][..], &args].concat();
    assert_eq!(f.json(&plan)["captures"]["scene_check"], *scene);
    log["events"] = json!([]);
    save(&path, log);
    f.fail(&plan, "binding");
    let empty = f.json(&[&["summary"][..], &args].concat());
    assert!(
        empty["captures"]["warnings"]
            .as_array()
            .unwrap()
            .contains(&json!("no_pc_or_cc_observed_on_input"))
    );
    assert!(
        empty["captures"]["scene_check"]["midi_log"]["events"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    fs::write(path, b"{}").unwrap();
    f.fail(&plan, "missing field");
}

#[test]
fn scene_checks_reject_confounded_or_incomplete_pairs() {
    let f = Fixture::new();
    qc_at(&f.0.join("earlier"), 4, 1, 6);
    qc_at(&f.0.join("changed-grid"), 4, 5, 6);
    playlist_at(&f.0.join("before-list"), false, 2, true);
    let mut args = [&["summary"][..], PAIR].concat();
    f.fail(&args, "playlist changed");
    args[2] = "primary";
    f.fail(&args, "same QC scene");
    args[2] = "other";
    f.fail(&args, "position or directory changed");
    args[2] = "changed-grid";
    f.fail(&args, "working bytes changed");
    args[2] = "earlier";
    args[4] = "list";
    args.extend(["--slot", "1"]);
    f.fail(&args, "no slot override");
    f.fail(
        &[
            "summary",
            "--qc",
            "primary",
            "--h90",
            "list",
            "--before-qc",
            "earlier",
        ],
        "--before-h90",
    );
    f.fail(
        &["summary", "--midi-log", "events.json", "--demo"],
        "cannot be used",
    );
    f.fail(&["summary", "--midi-log", "events.json"], "--before-qc");
    f.fail(
        &["summary", "--before-h90", "list", "--demo"],
        "cannot be used",
    );
    f.fail(
        &[
            "summary",
            "--before-qc",
            "earlier",
            "--before-h90",
            "list",
            "--profile",
            "x.json",
        ],
        "cannot be used",
    );
}
