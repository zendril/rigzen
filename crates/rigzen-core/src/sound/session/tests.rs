use super::*;
use std::cell::{Cell, RefCell};

mod attached;

#[derive(Default)]
struct Memory {
    file: RefCell<Option<Stored>>,
    writes: Cell<usize>,
    fail_before: Cell<bool>,
    fail_after: Cell<bool>,
    unreadable: Cell<bool>,
}

impl Library for Memory {
    fn read(&self, _: &Key) -> Result<Option<Stored>> {
        ensure!(!self.unreadable.get(), "read failed");
        Ok(self.file.borrow().clone())
    }
    fn publish(&self, _: &Key, expected: Option<&Stored>, next: &Stored) -> Result<()> {
        ensure!(self.file.borrow().as_ref() == expected, "lost update");
        ensure!(!self.fail_before.replace(false), "interrupted");
        self.file.replace(Some(next.clone()));
        self.writes.set(self.writes.get() + 1);
        ensure!(!self.fail_after.replace(false), "interrupted after rename");
        Ok(())
    }
}

type Conversation = Session<Memory>;

fn edit(at: &str, control: &str, value: Value) -> Adjustment {
    Adjustment {
        at: at.to_owned(),
        control: control.to_owned(),
        value,
        scene: None,
    }
}
fn id(report: &Value, field: &str) -> String {
    report[field].as_str().unwrap().to_owned()
}
fn audition(session: &mut Conversation, operations: usize) -> Result<String> {
    let report = session.preview()?;
    assert_eq!(report["simulated_operations"], operations);
    let ticket = id(&report, "preview_id");
    let result = session.audition(&ticket)?;
    assert_eq!(result["simulated_readback_matches"], true);
    assert_eq!(result["status"]["device_writes"], 0);
    assert!(session.audition(&ticket).is_err());
    Ok(id(&result, "audition_id"))
}
fn prepare_save(session: &mut Conversation, operations: usize) -> Result<String> {
    let ticket = audition(session, operations)?;
    assert_eq!(session.accept(&ticket)?["library_writes"], 0);
    Ok(id(&session.save_preview()?, "save_preview_id"))
}

#[test]
fn qc_revisions_preserve_manual_turns_and_reopen_without_a_journal() -> Result<()> {
    let mut s = Session::new(Memory::default(), 3600, true, false)?;
    let draft = s.create("clean", crate::tone::example()?.as_bytes())?;
    assert_eq!(draft["status"]["origin"]["synthetic_defaults"], true);
    s.dependencies()?;
    let initial = audition(&mut s, 1)?;
    let turn = s.simulate_turn(edit("R1C2", "BASS", json!(6.25)))?;
    let (path, change) = turn["manual"].as_object().unwrap().iter().next().unwrap();
    assert!(s.accept(&initial).is_err());
    s.adjust(&[edit("R1C2", "BASS", json!(2))])?;
    let conflict = s.preview()?;
    assert_eq!(conflict["status"]["phase"], "conflict");
    assert!(conflict.get("preview_id").is_none());
    assert_eq!(conflict["conflicts"][path]["working"], change["to"]);
    assert_eq!(s.refresh(true)?["adopted"], false);
    s.adjust(&[edit("R1C2", "BASS", change["from"].clone())])?;
    for (at, key, value) in [
        ("R1C2", "GAIN", 4.1),
        ("R1C2", "TREBLE", 4.5),
        ("R1C5", "MIX (%)", 18.0),
    ] {
        s.adjust(&[edit(at, key, json!(value))])?;
        let result = audition(&mut s, 1)?;
        assert_eq!(s.status()["pending_manual_changes"][0], *path);
        assert!(s.accept(&result).is_err());
    }
    assert_eq!(s.refresh(true)?["adopted"], true);
    let save = prepare_save(&mut s, 0)?;
    assert_eq!(s.library.writes.get(), 0);
    assert_eq!(s.save(&save)?["file_readback_verified"], true);
    assert!(s.save(&save).is_err());
    let recall = s.recall()?;
    assert_eq!(recall["status"]["library_recall_verified"], true);
    assert_eq!(recall["status"]["recall_verified"], false);
    let revision = s.status()["revision"].clone();
    s.close();
    let mut reopened = Session::new(s.library, 3600, true, false)?;
    let opened = reopened.open("clean")?;
    assert_eq!(opened["status"]["revision"], revision);
    assert_eq!(opened["draft"].pointer(path), Some(&change["to"]));
    let unchanged = prepare_save(&mut reopened, 1)?;
    assert_eq!(reopened.save(&unchanged)?["library_writes"], 0);
    assert_eq!(reopened.library.writes.get(), 1);
    reopened.adjust(&[edit("R1C2", "GAIN", json!(5))])?;
    let decision = prepare_save(&mut reopened, 1)?;
    reopened.save(&decision)?;
    assert_eq!(reopened.library.writes.get(), 2);
    reopened.close();
    assert_eq!(
        reopened.open("clean")?["draft"].pointer(path),
        Some(&change["to"])
    );
    Ok(())
}

fn program(write: bool) -> Result<Conversation> {
    let mut s = Session::new(Memory::default(), 3600, write, false)?;
    s.create("room", crate::h90::tone::EXAMPLE.as_bytes())?;
    assert!(s.status()["hardware_limitation"].is_string());
    Ok(s)
}

#[test]
fn program_edit_and_restart_preserve_fractional_native_gains() -> Result<()> {
    use crate::h90::tone::{EXAMPLE, resolve_program};
    let example = EXAMPLE.replace(
        "routing: series",
        "routing: series\nprogram: {output_gain_db: -0.7}",
    );
    let full = resolve_program(example.as_bytes(), None, false)?;
    let key = Key::parse("room")?;
    let doc = Document::canonical(&key, full["yaml"].as_str().unwrap().as_bytes())?;
    let revised = doc.adjust(&key, &[edit("A", "Mix", json!(25))])?;
    assert!(!doc.same(&revised));
    assert_eq!(doc.fields["program"], revised.fields["program"]);
    for format in [Format::Json, Format::Yaml] {
        let reopened = Document::canonical(&key, &revised.encode(format)?)?;
        assert!(reopened.same(&revised));
        assert_eq!(reopened.fields, revised.fields);
        let restored = reopened.adjust(&key, &[edit("A", "Mix", json!(24))])?;
        assert!(doc.same(&restored));
    }
    Ok(())
}

#[test]
fn reopened_controller_assignments_are_inspectable_and_protected_in_sessions() -> Result<()> {
    use crate::h90::tone::{EXAMPLE, resolve_program, resolve_revision};
    let original = resolve_program(EXAMPLE.as_bytes(), None, false)?;
    let edits = [edit(
        "a.assignments",
        "Mix",
        json!({
            "expected":"unassigned","set":{"midi_cc":21,"range":[1,0]}
        }),
    )];
    let revised = resolve_revision(
        original["yaml"].as_str().unwrap().as_bytes(),
        None,
        false,
        Some(&edits),
    )?;
    let lib = Memory::default();
    lib.file.replace(Some(Stored {
        format: Format::Yaml,
        bytes: revised["yaml"].as_str().unwrap().as_bytes().to_vec(),
    }));
    let mut session = Session::new(lib, 3600, true, true)?;
    let opened = session.open("room")?;
    assert_eq!(
        opened["controller_assignments"],
        revised["controller_assignments"]
    );
    let prior = opened["status"]["revision"].clone();
    let denied = edit(
        "a.assignments",
        "Mix",
        json!({
            "expected":{"midi_cc":21,"range":[1,0]},"set":"unassigned"
        }),
    );
    assert!(session.adjust(&[denied]).is_err());
    assert!(session.adjust(&[edit("A", "Mix", json!(40))]).is_err());
    assert_eq!(session.status()["revision"], prior);
    assert_eq!(session.library.writes.get(), 0);
    Ok(())
}

#[test]
fn scene_adjustments_are_atomic_and_invalidate_the_previous_review() -> Result<()> {
    let mut s = Session::new(Memory::default(), 3600, false, false)?;
    let models = s.discover("qc", None, None)?;
    let example = models["example_yaml"].as_str().unwrap();
    s.create("clean", example.as_bytes())?;
    let original = s.status()["revision"].clone();
    let stale = id(&s.preview()?, "preview_id");
    let shared = edit("R1C2", "GAIN", json!(4));
    let a = Adjustment {
        scene: Some('A'),
        ..shared.clone()
    };
    let b = Adjustment {
        scene: Some('B'),
        value: json!(5),
        ..a.clone()
    };
    assert!(s.adjust(&[a.clone(), a.clone()]).is_err());
    assert!(s.adjust(&[shared.clone(), a.clone()]).is_err());
    assert!(s.adjust(&[b.clone(), shared]).is_err());
    assert!(
        s.adjust(&[a.clone(), edit("R1C2", "BASS", json!({"A":1}))])
            .is_err()
    );
    assert_eq!(s.status()["revision"], original);
    assert!(s.audition(&stale).is_err());
    let changes = s.adjust(&[a, b])?;
    assert_eq!(changes["changes"].as_object().unwrap().len(), 1);
    let ticket = audition(&mut s, 1)?;
    s.accept(&ticket)?;
    Ok(())
}

#[test]
fn only_independent_sounds_enter_the_library_and_routing_needs_a_grant() -> Result<()> {
    let mut s = Session::new(Memory::default(), 3600, true, true)?;
    for bytes in [
        crate::h90::tone::WORKING.as_bytes(),
        crate::source::example_yaml()?.as_bytes(),
        br#"{"format":"rigzen.tone.session","version":1}"#,
    ] {
        assert!(s.create("example", bytes).is_err());
        assert_eq!(s.status()["phase"], "empty");
    }
    s.create("example", crate::h90::tone::EXAMPLE.as_bytes())?;
    audition(&mut s, 1)?;
    s.adjust(&[edit("layout", "routing", json!("parallel"))])?;
    let approved = prepare_save(&mut s, 1)?;
    s.save(&approved)?;
    let mut file = s.library.file.take().unwrap();
    file.bytes
        .splice(..0, b"# keep my comments\n".iter().copied());
    s.library.file.replace(Some(file.clone()));
    s.close();
    assert_eq!(s.open("example")?["draft"]["routing"], "parallel");
    let review = prepare_save(&mut s, 1)?;
    assert_eq!(s.save(&review)?["library_writes"], 0);
    assert!(s.library.file.take() == Some(file));
    Ok(())
}

#[test]
fn h90_guarded_batch_permissions_and_fresh_decisions() -> Result<()> {
    let mut s = program(false)?;
    let old = s.status()["revision"].clone();
    let first = id(&s.preview()?, "preview_id");
    let mix = edit("A", "Mix", json!(22));
    assert!(s.adjust(&[mix.clone(), mix.clone()]).is_err());
    assert!(
        s.adjust(&[mix.clone(), edit("A", "unknown", json!(1))])
            .is_err()
    );
    assert!(
        s.adjust(&[edit("layout", "routing", json!("parallel"))])
            .is_err()
    );
    assert_eq!(s.status()["revision"], old);
    assert!(s.audition(&first).is_err());
    audition(&mut s, 1)?;
    s.adjust(&[mix])?;
    let ticket = audition(&mut s, 1)?;
    assert!(s.save_preview().is_err());
    let accepted = s.accept(&ticket)?;
    assert!(
        accepted["yaml"]
            .as_str()
            .unwrap()
            .contains("rigzen.h90.program")
    );
    assert!(s.save_preview()?.get("save_preview_id").is_none());
    assert!(s.save(&ticket).is_err());
    assert_eq!(s.library.writes.get(), 0);
    Ok(())
}

#[test]
fn grants_expire_and_cross_session_or_stale_confirmations_cannot_publish() -> Result<()> {
    for key in [
        "", "../x", "a.yaml", "a/b", "D:foo", "nul", "COM1", "lpt0", "A", "-a",
    ] {
        assert!(Key::parse(key).is_err());
    }
    assert!(Session::new(Memory::default(), 0, true, true).is_err());
    let mut s = program(true)?;
    let mut other = program(true)?;
    let wrong = prepare_save(&mut other, 1)?;
    let stale = prepare_save(&mut s, 1)?;
    assert!(s.save(&wrong).is_err());
    assert!(s.save(&stale).is_err());
    let new = prepare_save(&mut s, 0)?;
    s.authority.started -= Duration::from_secs(3601);
    assert!(s.save(&new).is_err());
    assert_eq!(s.status()["phase"], "expired");
    assert_eq!(s.status()["permissions"]["library_write"], false);
    assert_eq!(s.library.writes.get(), 0);
    Ok(())
}

#[test]
fn uncertain_publication_recovers_by_exact_readback_without_replaying() -> Result<()> {
    let mut s = program(true)?;
    let decision = prepare_save(&mut s, 1)?;
    s.library.fail_before.set(true);
    assert!(s.save(&decision).is_err());
    assert_eq!(s.status()["phase"], "verification_incomplete");
    assert!(s.preview().is_err());
    assert!(s.refresh(false).is_err());
    assert_eq!(s.status()["phase"], "interrupted");
    s.refresh(false)?;
    let retry = prepare_save(&mut s, 0)?;
    s.library.fail_after.set(true);
    assert!(s.save(&retry).is_err());
    s.library.unreadable.set(true);
    assert!(s.refresh(false).is_err());
    assert!(s.save(&retry).is_err());
    s.library.unreadable.set(false);
    assert_eq!(s.refresh(false)?["publication_rechecked"], true);
    assert_eq!(s.recall()?["status"]["library_recall_verified"], true);
    assert_eq!(s.library.writes.get(), 1);
    let save = prepare_save(&mut s, 0)?;
    s.library
        .file
        .borrow_mut()
        .as_mut()
        .unwrap()
        .bytes
        .push(b'\n');
    assert!(s.save(&save).is_err());
    assert_eq!(s.status()["phase"], "library_conflict");
    assert!(s.refresh(true).is_err());
    assert_eq!(s.library.writes.get(), 1);
    Ok(())
}
