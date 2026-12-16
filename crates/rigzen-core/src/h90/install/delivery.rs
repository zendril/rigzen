//! Exactly one reviewed H90 creation. Only an explicit CLI action can
//! supply a device session. The source, target and stage must agree before
//! opening it. This type deliberately offers no save-over or recall action.
use super::{Plan, Playlist, Staged, catalog, codes, packet, transaction::Receiver};
use crate::digest;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CaptureStep {
    Before,
    Check,
    After,
}

/// Only the guarded core constructs this single-use request. An adapter
/// must submit it once, even when it thinks the reply was lost.
pub struct Submission<'a> {
    frame: &'a [u8],
}

impl<'a> Submission<'a> {
    pub fn into_bytes(self) -> &'a [u8] {
        self.frame
    }
}

pub trait Delivery {
    /// Save and reread the before and after archives. Compare the final
    /// preflight directly with the complete in-memory baseline.
    fn observe(&mut self, step: CaptureStep) -> Result<Playlist>;
    /// Persist the attempt before submitting. A journal error stops delivery.
    fn journal(&mut self, intent: &Value) -> Result<()>;
    fn submit(&mut self, request: Submission<'_>) -> Result<Vec<u8>>;
}

pub struct Creation {
    plan: Plan,
    stage: Staged,
    preview: Value,
}

pub struct Permit(Creation);

impl Plan {
    pub fn creation(self, stage: Staged) -> Result<Creation> {
        let stage_id = self.stage_id(&stage)?;
        ensure!(
            self.before.profile.is_some() && self.before.manifest.is_some(),
            "H90 creation requires a device-bound target capture"
        );
        let active = self
            .before
            .working
            .context("missing H90 working selection")?;
        ensure!(
            self.before.working_controls.is_some() && self.before.edit_marker.is_none(),
            "H90 working controls or edit state not verified"
        );
        let slot = self.only_create()?;
        let item = &self.create[&slot];
        ensure!(
            self.review["actions"]
                .as_object()
                .is_some_and(|a| a.len() == 1),
            "use a single standalone H90 source"
        );
        ensure!(
            codes(item) == [catalog::ROOM, 0] && item.routing == "series",
            "the experimental H90 create path requires Room v3 into Thru in series"
        );
        let mut preview = json!({
            "format":"rigzen.h90-create","version":1,"experimental":true,
            "source_sha256":self.review["source_sha256"],"plan_id":self.review["plan_id"],
            "stage_id":stage_id,"firmware":crate::firmware::H90,"target_sha256":self.before.fingerprint()?,
            "slot":slot,"program":item.name,"routing":item.routing,"dependencies":item.dependencies(),
            "candidate":stage.report["programs"][slot.to_string()],
            "previous":self.review["actions"][slot.to_string()],
            "working_slot":active,"working_controls_matched":self.before.working_controls,
            "operation":"one_persistent_import","requires_clean_working_confirmation":true,
            "auto_retry":false,"auto_recall":false,"auto_restore":false,
            "preserve_other_slots":98,"hardware_acceptance_passed":false,
        });
        preview["create_id"] = digest(&serde_json::to_vec(&preview)?).into();
        Ok(Creation {
            plan: self,
            stage,
            preview,
        })
    }
}

impl Creation {
    pub fn preview(&self) -> &Value {
        &self.preview
    }

    /// Consumes the reviewed candidate. This never opens a port.
    pub fn authorize(self, expected_id: &str, idle_and_clean: bool) -> Result<Permit> {
        ensure!(
            idle_and_clean,
            "close other clients and check for unsaved edits"
        );
        ensure!(
            self.preview["create_id"] == expected_id,
            "stale H90 creation review"
        );
        Ok(Permit(self))
    }
}

impl Permit {
    pub fn record(&self) -> &Value {
        &self.0.preview
    }

    /// Consume the permit even if the destination or transport changes.
    pub fn deliver(self, session: &mut impl Delivery) -> Result<Value> {
        let Creation {
            plan,
            stage,
            preview,
        } = self.0;
        let mut adapter = Adapter {
            session,
            plan: &plan,
            stage: &stage,
            preview: &preview,
            phase: Phase::Start,
        };
        let mut receipt = plan.execute(
            &stage,
            preview["stage_id"].as_str().context("missing stage ID")?,
            &mut adapter,
        )?;
        ensure!(
            adapter.phase == Phase::Observed,
            "missing H90 post-import verification"
        );
        receipt["format"] = "rigzen.h90-create-result".into();
        receipt["create_id"] = preview["create_id"].clone();
        receipt["offline_only"] = false.into();
        receipt["simulated"] = false.into();
        receipt["transmitted"] = true.into();
        receipt["saved_readback_verified"] = true.into();
        receipt["hardware_acceptance_passed"] = false.into();
        Ok(receipt)
    }
}

#[derive(PartialEq)]
enum Phase {
    Start,
    Before,
    Recorded,
    Checked,
    Submitted,
    Observed,
}

struct Adapter<'a, T> {
    session: &'a mut T,
    plan: &'a Plan,
    stage: &'a Staged,
    preview: &'a Value,
    phase: Phase,
}

impl<T: Delivery> Receiver for Adapter<'_, T> {
    fn read(&mut self) -> Result<Playlist> {
        let (step, next) = match self.phase {
            Phase::Start => (CaptureStep::Before, Phase::Before),
            Phase::Recorded => (CaptureStep::Check, Phase::Checked),
            Phase::Submitted => (CaptureStep::After, Phase::Observed),
            _ => anyhow::bail!("unexpected H90 read phase"),
        };
        let observation = self.session.observe(step)?;
        ensure!(
            observation.profile.is_some() && observation.manifest.is_some(),
            "device-bound archive required at each H90 check"
        );
        self.phase = next;
        Ok(observation)
    }

    fn record(&mut self, intent: &Value) -> Result<()> {
        ensure!(self.phase == Phase::Before, "unexpected H90 intent");
        self.session.journal(
            &json!({"create_id":self.preview["create_id"],"operation":intent,
            "delivery":"unknown","automatic_retry":false}),
        )?;
        self.phase = Phase::Recorded;
        Ok(())
    }

    fn import_once(&mut self, slot: u8, frame: &[u8]) -> Result<Vec<u8>> {
        ensure!(
            self.phase == Phase::Checked
                && self.preview["slot"] == slot
                && self.preview["candidate"]["compressed_frame_sha256"] == digest(frame),
            "unreviewed H90 request"
        );
        let data = packet::decode(frame, &self.plan.before.list, slot)?;
        ensure!(
            self.stage.programs.get(&slot) == Some(&data),
            "H90 payload changed"
        );
        self.phase = Phase::Submitted;
        self.session.submit(Submission { frame })
    }
}
