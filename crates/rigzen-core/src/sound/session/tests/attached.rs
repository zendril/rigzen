//! Use the existing synthetic QC receiver to exercise the same typed edits,
//! native conversions, manual reconciliation and receipt checks end to end.
use super::*;
use crate::tone::{self, Simulation, Tone};
use live::{Binding, Editor, Intent, Preview};
use std::sync::Mutex;

#[derive(Default)]
struct Grid {
    receiver: Simulation,
    deliveries: usize,
    lost_receipt: bool,
}

struct Adapter {
    grid: Arc<Mutex<Grid>>,
    next: Option<Tone>,
}
impl Editor for Adapter {
    fn preview(&mut self, intent: Intent<'_>) -> Result<Preview> {
        let Intent::Qc(edits) = intent else {
            anyhow::bail!("wrong device")
        };
        let g = self.grid.lock().unwrap();
        let prior = g.receiver.current()?;
        let next = if edits.is_empty() {
            prior.clone()
        } else {
            prior.revise_working(&edits)?
        };
        let mut plan = g.receiver.preview(&next)?;
        assert_eq!(plan["insertions"], 0);
        plan["phase"] = json!(if edits.is_empty() {
            "inspect"
        } else {
            "settings"
        });
        self.next = Some(next);
        Ok(Preview::qc(plan))
    }

    fn apply(&mut self, id: &str, expires: Instant) -> Result<Value> {
        ensure!(Instant::now() < expires, "expired");
        let mut g = self.grid.lock().unwrap();
        let mut report = g.receiver.apply(&self.next.take().unwrap(), Some(id))?;
        g.deliveries += report["request_count"].as_u64().unwrap() as usize;
        if g.lost_receipt {
            report["working_sha256"] = Value::Null;
        }
        Ok(report)
    }

    fn accept(&mut self, review_id: Option<&str>) -> Result<String> {
        assert!(review_id.is_none());
        let g = self.grid.lock().unwrap();
        Ok(g.receiver
            .resolve_sound(&g.receiver.current()?.id()?)?
            .yaml
            .unwrap())
    }
}

fn setup() -> Result<(Conversation, Arc<Mutex<Grid>>)> {
    let mut g = Grid::default();
    let prior = Tone::parse(tone::example()?.as_bytes())?;
    g.receiver.apply(&prior, None)?;
    let grid = Arc::new(Mutex::new(g));
    let mut adapter = Adapter {
        grid: grid.clone(),
        next: None,
    };
    let yaml = adapter.accept(None)?;
    let library = Memory::default();
    library.file.replace(Some(Stored {
        format: Format::Yaml,
        bytes: yaml.as_bytes().to_vec(),
    }));
    let session = Session::new(library, 3600, true, false)?.attach(
        "clean",
        Binding::Qc(yaml),
        Box::new(adapter),
    )?;
    Ok((session, grid))
}
fn apply(s: &mut Conversation, n: usize) -> Result<Value> {
    let p = s.live_preview()?;
    assert_eq!(p["planned_device_writes"], n);
    let token = id(&p, "preview_id");
    assert_ne!(p["preview_id"], p["review"]["preview_id"]);
    let receipt = s.live_apply(&token)?;
    assert_eq!(receipt["device_writes"], n);
    assert_eq!(receipt["working_readback_verified"], true);
    assert!(s.live_apply(&token).is_err());
    Ok(receipt)
}

#[test]
fn attached_key_controls_one_grid_with_separate_acceptance_and_publication() -> Result<()> {
    let (mut s, grid) = setup()?;
    assert!(s.open("different").is_err());
    assert!(s.create("clean", tone::example()?.as_bytes()).is_err());
    let status = s.open("clean")?["status"].clone();
    assert_eq!(status["mode"], "live_working_session");
    assert_eq!(status["permissions"]["device_save"], false);
    assert!(s.preview().is_err());
    assert!(s.simulate_turn(edit("R1C2", "GAIN", json!(2))).is_err());
    apply(&mut s, 0)?;
    let stale = id(&s.live_preview()?, "preview_id");
    s.adjust(&[edit("R1C2", "GAIN", json!(4.1))])?;
    assert!(s.live_apply(&stale).is_err());
    apply(&mut s, 1)?;
    grid.lock()
        .unwrap()
        .receiver
        .simulate_turn("R1C2", "BASS", None, json!(6.25))?;
    s.adjust(&[edit("R1C2", "BASS", json!(3))])?;
    let conflict = s.live_preview()?;
    assert!(conflict.get("preview_id").is_none());
    assert_eq!(conflict["status"]["phase"], "conflict");
    s.adjust(&[
        edit("R1C2", "BASS", json!(4)),
        edit("R1C5", "MIX (%)", json!(18)),
    ])?;
    let p = apply(&mut s, 1)?;
    assert!(p.get("audition_id").is_none());
    assert_eq!(p["pending_manual_changes"][0]["control"], "R1C2.BASS");
    assert!(s.save_preview().is_err());
    s.adjust(&[edit("R1C2", "BASS", json!(6.25))])?;
    apply(&mut s, 0)?;
    let ticket = id(&apply(&mut s, 0)?, "audition_id");
    assert!(s.accept(&ticket).is_err());
    let accepted = s.live_accept(&ticket)?;
    assert_eq!(accepted["library_writes"], 0);
    assert!(s.live_accept(&ticket).is_err());
    let save = s.save_preview()?;
    assert_eq!(s.library.writes.get(), 0);
    s.save(&id(&save, "save_preview_id"))?;
    assert_eq!(s.library.writes.get(), 1);
    assert_eq!(s.recall()?["status"]["saved_on_device"], false);
    assert_eq!(grid.lock().unwrap().deliveries, 2);
    Ok(())
}

#[test]
fn changed_key_or_stale_id_never_reaches_the_editor() -> Result<()> {
    let (mut s, grid) = setup()?;
    s.open("clean")?;
    s.adjust(&[edit("R1C2", "GAIN", json!(4))])?;
    let first = id(&s.live_preview()?, "preview_id");
    let second = id(&s.live_preview()?, "preview_id");
    assert!(s.live_apply(&first).is_err());
    assert!(s.live_apply(&second).is_err());
    let token = id(&s.live_preview()?, "preview_id");
    s.library
        .file
        .borrow_mut()
        .as_mut()
        .unwrap()
        .bytes
        .push(b'\n');
    assert!(s.live_apply(&token).is_err());
    assert_eq!(s.status()["phase"], "library_conflict");
    assert_eq!(grid.lock().unwrap().deliveries, 0);
    Ok(())
}

#[test]
fn expired_live_review_cannot_reach_the_editor() -> Result<()> {
    let (mut s, grid) = setup()?;
    s.open("clean")?;
    s.adjust(&[edit("R1C2", "TREBLE", json!(4.5))])?;
    let ticket = id(&s.live_preview()?, "preview_id");
    s.authority.started -= Duration::from_secs(3601);
    assert!(s.live_apply(&ticket).is_err());
    assert_eq!(s.status()["device_write_allowed"], false);
    assert_eq!(s.status()["permissions"]["device_operations"], json!([]));
    assert_eq!(grid.lock().unwrap().deliveries, 0);
    Ok(())
}

#[test]
fn opened_revision_and_scene_edits_use_the_one_verified_grid() -> Result<()> {
    let (mut s, grid) = setup()?;
    let key = Key::parse("clean")?;
    let baseline = s.library.read(&key)?.unwrap();
    let changed = Document::canonical(&key, &baseline.bytes)?
        .adjust(&key, &[edit("R1C2", "GAIN", json!(4))])?;
    s.library.file.replace(Some(Stored {
        format: Format::Json,
        bytes: changed.encode(Format::Json)?,
    }));
    s.open("clean")?;
    let outer = s.live_preview()?;
    assert!(s.live_apply(&id(&outer["review"], "preview_id")).is_err());
    apply(&mut s, 1)?;
    let mut gain = edit("R1C2", "GAIN", json!(5));
    gain.scene = Some('B');
    s.adjust(&[gain])?;
    let review = s.live_preview()?;
    assert!(review["planned_device_writes"].as_u64().unwrap() > 0);
    let result = s.live_apply(&id(&review, "preview_id"))?;
    s.live_accept(&id(&result, "audition_id"))?;
    apply(&mut s, 0)?;
    assert_eq!(grid.lock().unwrap().receiver.snapshot()?["saved"], false);
    assert_eq!(s.library.writes.get(), 0);
    Ok(())
}

#[test]
fn uncertainty_or_manual_drift_stops_editor_without_retries() -> Result<()> {
    for lost in [true, false] {
        let (mut s, grid) = setup()?;
        s.open("clean")?;
        s.adjust(&[edit("R1C2", "GAIN", json!(4))])?;
        let token = id(&s.live_preview()?, "preview_id");
        if lost {
            grid.lock().unwrap().lost_receipt = true;
        } else {
            grid.lock()
                .unwrap()
                .receiver
                .simulate_turn("R1C2", "GAIN", None, json!(3.9))?;
        }
        assert!(s.live_apply(&token).is_err());
        assert_eq!(s.status()["live_stopped"], true);
        assert!(s.status()["device_writes"].is_null());
        assert!(s.refresh(false).is_err());
        assert!(s.live_apply(&token).is_err());
        s.close();
        assert!(s.open("clean").is_err());
        assert_eq!(grid.lock().unwrap().deliveries, usize::from(lost));
        assert_eq!(s.library.writes.get(), 0);
    }
    Ok(())
}

#[test]
fn live_mode_refuses_different_layouts_and_simulated_placements() -> Result<()> {
    let (mut s, grid) = setup()?;
    let bytes = tone::example()?.replace("Copper Bloom", "Another");
    s.library.file.borrow_mut().as_mut().unwrap().bytes = bytes.as_bytes().to_vec();
    assert!(s.open("clean").is_err());
    let independent = Document::prepare(&Key::parse("clean")?, bytes.as_bytes())?.0;
    s.library.file.borrow_mut().as_mut().unwrap().bytes = independent.encode(Format::Yaml)?;
    s.open("clean")?;
    assert!(s.live_preview().is_err());
    assert_eq!(grid.lock().unwrap().deliveries, 0);
    Ok(())
}
