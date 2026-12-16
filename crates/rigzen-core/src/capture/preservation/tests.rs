use crate::{
    capture::{H90, H90State, Qc, QcOrigin},
    digest,
    h90::{
        self,
        sysex::{Playlist, Report, Slot},
    },
    qc::{
        self,
        wire::{Binding, Directory},
    },
    source::{Load, Manual, Source},
};

fn grid(order: u64) -> Qc {
    let mut q = Qc::historical(&qc::source::tests::grid()).unwrap();
    q.fingerprint = format!("capture {order}");
    q.state.origin = QcOrigin::WorkingCapture {
        position: 11,
        active_scene: 'C',
        dirty: false,
        read_only: false,
    };
    q.state.binding = Some(Binding {
        observed_us: order,
        device: digest(b"device"),
        setlist: digest(b"set"),
        preset: digest(b"preset"),
        directory: digest(b"directory"),
        blank_records: vec![],
        records: (0..256u32).map(|i| digest(&i.to_le_bytes())).collect(),
    });
    q.state.directory = Some(Directory {
        name: "Synthetic".into(),
        slots: (0..256)
            .map(|position| qc::wire::Slot {
                position,
                name: "Example".into(),
                is_readonly: false,
                has_key: true,
                has_cloud_id: false,
            })
            .collect(),
    });
    q
}

#[test]
fn hidden_changes_and_missing_identity_evidence_do_not_pass_directory_preservation() {
    let a = grid(1);
    let mut b = grid(2);
    let check = b.compare_directory(&a, 11).unwrap();
    assert_eq!(check["other_records_match"], true);
    assert_eq!(check["unrelated_preset_bytes_verified"], false);
    assert!(b.compare_directory(&a, 10).is_err());
    let records = b.state.binding.as_mut().unwrap();
    records.directory = digest(b"updated");
    records.records[11] = digest(b"new");
    let check = b.compare_directory(&a, 11).unwrap();
    assert_eq!(check["target_record_changed"], true);
    assert_eq!(check["other_records_match"], true);
    b.state.binding.as_mut().unwrap().records[254] = digest(b"elsewhere");
    let check = b.compare_directory(&a, 11).unwrap();
    assert_eq!(check["other_records_match"], false);
    assert_eq!(check["observed_changes_outside_target"][0], 254);
    assert!(a.compare_directory(&b, 11).unwrap()["other_records_match"].is_null());
    b.state.binding = None;
    assert!(b.compare_directory(&a, 11).unwrap()["other_records_match"].is_null());
}

fn playlist(slot: u32, selected: u32) -> H90 {
    let bytes = if slot == 1 {
        h90::source::tests::program(false, None)
    } else {
        h90::source::tests::program(true, Some(42))
    };
    let list = Playlist {
        name: "Collection".into(),
        slots: (1..=99)
            .map(|slot| Slot {
                slot,
                name: "Example".into(),
                id: format!("identity-{slot}"),
            })
            .collect(),
    };
    H90 {
        report: Report {
            playlist: Some(list),
            ..Default::default()
        },
        snapshot_sha256: digest(b"snapshot"),
        manifest: digest(b"manifest"),
        saved_hashes: (1..=99u32).map(|i| (i, digest(&i.to_le_bytes()))).collect(),
        state: H90State {
            working_slot: selected,
            selected_saved_slot: Some(slot),
            selected_program_slots: vec![slot],
            working_is_selected_program: Some(slot == selected),
            edit_marker: Some(0),
            differing_side_labels: vec![],
            protected: false,
        },
        program: Some(h90::parse(&bytes).unwrap()),
    }
}

fn paired() -> Source {
    Source::draft(
        Some(&qc::source::tests::grid()),
        Some(&h90::source::tests::program(false, None)),
        Some(&h90::source::tests::program(true, Some(42))),
        Some(Load {
            channel: 6,
            slot: 1,
            first_pc: 0,
        }),
        Some(Manual {
            scene: 'F',
            slot: 12,
        }),
    )
    .unwrap()
}

#[test]
fn an_alias_of_a_target_remains_unrelated_and_same_name_replacements_are_detected() {
    let source = paired();
    let a = playlist(1, 1);
    let mut b = playlist(1, 1);
    let r = source.compare_playlists(&a, &b).unwrap();
    assert_eq!(r["other_slot_count"], 97);
    assert_eq!(r["issues"][0], "identical_h90_manifest");
    b.manifest = digest(b"later");
    b.saved_hashes.insert(12, digest(b"new settings"));
    let r = source.compare_playlists(&a, &b).unwrap();
    assert_eq!(r["other_saved_files_and_entries_match"], true);
    assert_eq!(r["target_changes"][0], 12);
    b.report.playlist.as_mut().unwrap().slots[91].id = "identity-12".into();
    b.saved_hashes.insert(92, digest(b"new settings"));
    let r = source.compare_playlists(&a, &b).unwrap();
    assert_eq!(r["other_saved_files_and_entries_match"], false);
    assert_eq!(r["other_slot_changes"][0], 92);
    assert_eq!(r["shared_after"][0], 92);
    assert_eq!(r["safe_to_write"], false);
    b.saved_hashes.remove(&90);
    assert!(source.compare_playlists(&a, &b).is_err());
}

#[test]
fn matching_saved_programs_do_not_prove_the_manual_selection_or_recall() {
    let source = paired();
    let q = grid(2);
    let a = playlist(1, 1);
    let mut b = playlist(12, 1);
    let r = source
        .compare_captures(Some(&q), Some(&a), Some(&b), true)
        .unwrap();
    assert_eq!(r["settings_match"], true);
    assert_eq!(r["observation"]["selection_match"], false);
    assert_eq!(r["recall_cause_verified"], false);
    let r = source
        .compare_captures(Some(&q), Some(&a), Some(&b), false)
        .unwrap();
    assert_eq!(r["observation"]["selection_match"], true);
    assert_eq!(r["save_verified"], false);
    b.manifest = digest(b"unrelated");
    assert!(
        source
            .compare_captures(Some(&q), Some(&a), Some(&b), false)
            .is_err()
    );
}
