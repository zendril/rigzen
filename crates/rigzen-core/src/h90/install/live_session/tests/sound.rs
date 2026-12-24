//! A single-key conversation against a synthetic recalled H90, with real
//! revision planning, fresh selection checks, readback and acceptance.
use super::*;
use crate::sound::session::{
    self, Format, Key, Session, Stored,
    live::{Binding, Editor, Intent, Preview},
};
use std::time::Instant;

struct EntryFile(Vec<u8>);
impl session::Library for EntryFile {
    fn read(&self, key: &Key) -> Result<Option<Stored>> {
        ensure!(key.as_str() == "room", "wrong key");
        Ok(Some(Stored {
            format: Format::Yaml,
            bytes: self.0.clone(),
        }))
    }
    fn publish(&self, _: &Key, _: Option<&Stored>, _: &Stored) -> Result<()> {
        panic!("live acceptance may not publish a file")
    }
}
struct Pedal {
    rig: Rig,
    session: LiveSession,
    pending: Option<LiveRequest>,
    working: Option<Vec<u8>>,
    drift: bool,
}

impl Pedal {
    fn observed(&self) -> Result<WorkingObservation> {
        match &self.working {
            Some(bytes) => self.rig.read(bytes),
            None => self.rig.clean(),
        }
    }
    fn tone(&self) -> Result<LiveTone> {
        LiveTone::parse(self.session.tone()?["yaml"].as_str().unwrap().as_bytes())
    }
}

impl Editor for Pedal {
    fn preview(&mut self, intent: Intent<'_>) -> Result<Preview> {
        let observed = self.observed()?;
        let refresh = Some(self.session.refresh(observed)?);
        let (request, pending_manual_changes) =
            intent.h90_request(&self.session, &self.rig.library)?;
        let plan = self
            .session
            .plan(&request)?
            .preview_with_saving(&self.session, &self.rig.library)?;
        self.pending = Some(request);
        Ok(Preview {
            plan,
            refresh,
            pending_manual_changes,
        })
    }
    fn apply(&mut self, id: &str, _: Instant) -> Result<Value> {
        let mut plan = self.session.plan(&self.pending.take().unwrap())?;
        plan.authorize(&self.session, id, &self.observed()?)?;
        if plan.is_empty() {
            let mut checked = plan.review().clone();
            checked["current_observation_verified"] = true.into();
            return Ok(checked);
        }
        assert_eq!(plan.len(), 1);
        assert_eq!(plan.review()["steps"][0]["control"], "Mix");
        let _ = plan.next_write()?;
        let bytes = self.rig.marked(&[(MIX, 21.)])?;
        plan.observe(&self.rig.events(MIX, 21), &bytes, None)?;
        self.working = Some(bytes);
        let verified = self.observed()?;
        plan.finish(&mut self.session, verified)
    }
    fn program_review(&self) -> Result<Value> {
        self.session
            .resolve_program(&self.rig.library, &self.tone()?, None)
    }
    fn accept(&mut self, review_id: Option<&str>) -> Result<String> {
        let tone = self.tone()?;
        let observation = if self.drift {
            self.rig.read(&self.rig.marked(&[(MIX, 22.)])?)?
        } else {
            self.observed()?
        };
        self.session.refresh(observation)?;
        let confirmed = self
            .session
            .resolve_program(&self.rig.library, &tone, review_id)?;
        assert_eq!(confirmed["unchanged_refresh"], true);
        Ok(confirmed["yaml"].as_str().unwrap().into())
    }
}

#[test]
fn independent_inventory_maps_a_single_revision_without_granting_a_save() -> Result<()> {
    let rig = Rig::new()?;
    let session = rig.session()?;
    let mut report = session.controls_with_saving(&rig.library)?;
    session.inventory_program(&rig.library, &mut report)?;
    assert_eq!(report["independent_program"], true);
    assert!(report["independent_controls"].as_u64().unwrap() > 0);
    let mix = report["controls"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["control"] == "Mix" && r["side"] == "A")
        .unwrap();
    assert_eq!(mix["independent_revision"], true);
    assert_eq!(report["device_writes"], 0);
    assert!(report.get("definition").is_none());
    Ok(())
}

#[test]
fn sound_key_uses_fresh_program_again_for_h90_acceptance() -> Result<()> {
    for drift in [false, true] {
        let rig = Rig::new()?;
        let entry = EntryFile(
            rig.draft.resolved_program()?["yaml"]
                .as_str()
                .unwrap()
                .as_bytes()
                .to_vec(),
        );
        let editor = Pedal {
            session: rig.session()?,
            rig,
            pending: None,
            working: None,
            drift,
        };
        let mut s = Session::new(entry, 3600, true, false)?.attach(
            "room",
            Binding::H90,
            Box::new(editor),
        )?;
        s.open("room")?;
        s.adjust(&[crate::source::Adjustment {
            at: "A".into(),
            control: "Mix".into(),
            value: json!(21),
            scene: None,
        }])?;
        let mut token = String::new();
        for expected in [1, 0] {
            let preview = s.live_preview()?;
            assert_eq!(preview["planned_device_writes"], expected);
            let result = s.live_apply(preview["preview_id"].as_str().unwrap())?;
            assert_eq!(result["device_writes"], expected);
            assert_eq!(
                result["program_review"]["proposed"]["a"]["controls"]["mmix"],
                21.
            );
            token = result["audition_id"].as_str().unwrap().to_owned();
        }
        assert!(s.save_preview().is_err());
        if drift {
            assert!(s.live_accept(&token).is_err());
            assert!(s.save_preview().is_err());
        } else {
            assert_eq!(s.live_accept(&token)?["unchanged_h90_refresh"], true);
            assert_eq!(s.save_preview()?["library_writes"], 1);
        }
    }
    Ok(())
}
