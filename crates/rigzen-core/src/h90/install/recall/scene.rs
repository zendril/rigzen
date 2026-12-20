//! Only a scene-bound selection may cross between a validated library reference
//! and another independently comparable saved slot. No library edit or return.
use super::*;

pub(super) const FORMAT: &str = "rigzen.h90-scene-selection";

pub(super) struct Proof {
    pub(super) origin: bool,
    target: Option<String>,
}

impl Transition<'_> {
    pub(super) fn scene_target(&self) -> Option<&str> {
        self.scene.as_ref()?.target.as_deref()
    }
}

impl<'a> Selection<'a> {
    /// A referenced transition requires both notifications in addition to
    /// the exact intent, complete preflight and independent working read.
    pub fn verify_referenced_scene(
        &self,
        log: &RecallObservation,
        snapshot: &[u8],
        events: &[u8],
    ) -> Result<Value> {
        ensure!(
            self.transition.scene.is_some(),
            "expected a referenced H90 scene selection"
        );
        let mut checked = self.verify_log(log)?;
        self.scene_feedback(log, snapshot, events, &mut checked)?;
        Ok(checked)
    }

    fn scene_feedback(
        &self,
        log: &RecallObservation,
        snapshot: &[u8],
        events: &[u8],
        checked: &mut Value,
    ) -> Result<()> {
        let slot = self.transition.slot;
        checked["feedback"] = if self.transition.scene_target().is_some() {
            log.after.check_library_events(slot, snapshot, events)?
        } else {
            log.after.check_recall_events(slot, snapshot, events)?
        };
        require_pair(checked)
    }

    pub(in crate::h90::install) fn scene_reference(
        prior: &'a Playlist,
        slot: u8,
        source: &str,
        origin: Option<&Playlist>,
        destination: Option<&Playlist>,
    ) -> Result<Self> {
        let from = prior.working.context("missing H90 scene origin")?;
        ensure!(
            (1..=99).contains(&slot) && from != slot && (origin.is_some() || destination.is_some()),
            "expected one H90 selection to or from a scene reference"
        );
        let identity = prior.fingerprint()?;
        if let Some(start) = origin {
            prior.check_scene_reference(start, from)?;
            ensure!(
                start.fingerprint()? == identity,
                "H90 scene origin differs from its reference"
            );
        } else {
            prior.require_known_start()?;
            prior.require_alternate(from)?;
        }
        let (target, controls) = if let Some(end) = destination {
            let checked = prior.check_scene_reference(end, slot)?;
            let controls =
                serde_json::from_value::<usize>(checked["working_controls_matched"].clone())?;
            (Some(end.fingerprint()?), controls)
        } else {
            prior.require_alternate(slot)?;
            let saved = crate::h90::parse_native(&prior.entries[&slot].raw)?;
            let count = crate::h90::comparison::recall_fields(&saved)
                .context("unsupported H90 recall layout")?
                .iter()
                .map(|(_, fields)| fields.len())
                .sum::<usize>();
            (None, count)
        };
        let mut preview = json!({"format":FORMAT,"version":1,"before_sha256":identity,
            "source_sha256":source,"saved_sha256":crate::digest(&prior.entries[&slot].raw),
            "from_slot":from,"slot":slot,"channel":1,"program_change":slot-1,
            "referenced_start":origin.is_some(),"target_reference_sha256":target,
            "working_controls_expected":controls,"notification_pair_required":true,
            "saved_programs_to_preserve":99,"max_messages":1,"persistent_write":false,
            "automatic_retry":false,"automatic_return":false});
        preview["selection_id"] = crate::digest(&serde_json::to_vec(&preview)?).into();
        let transition = Transition {
            prior,
            slot,
            identity,
            intent: preview.clone(),
            trial: None,
            scene: Some(Proof {
                origin: origin.is_some(),
                target,
            }),
        };
        transition.before(prior)?;
        Ok(Self {
            transition,
            preview,
        })
    }
}

pub(super) fn require_pair(receipt: &Value) -> Result<()> {
    let feedback = &receipt["feedback"];
    ensure!(
        feedback["format"] == "rigzen.h90-recall-events"
            && feedback["version"] == 1
            && feedback["slot"] == receipt["slot"]
            && feedback["notification_types"] == json!(["17", "19"])
            && feedback["working_body_match"] == true
            && feedback["property_value_match"] == true,
        "H90 referenced scene transition requires both matching recall notifications"
    );
    Ok(())
}

impl RecallObservation {
    // Rebuild the transport receipt from the two archives. The enclosing
    // ScenePlan separately checks this exact intent against the pinned
    // source, references and destination, including the full fingerprint.
    pub(super) fn scene_receipt(
        &self,
        slot: u8,
        intent: &Value,
        notifications: Option<(&[u8], &[u8])>,
    ) -> Result<Value> {
        let (snapshot, events) = notifications.context("missing H90 scene recall notifications")?;
        let destination = intent["target_reference_sha256"].is_string();
        let selection = Selection::scene_reference(
            &self.before,
            slot,
            intent["source_sha256"]
                .as_str()
                .context("missing H90 scene source")?,
            (intent["referenced_start"] == true).then_some(&self.before),
            destination.then_some(&self.after),
        )?;
        let mut checked = selection.transition.verify(self)?;
        selection.scene_feedback(self, snapshot, events, &mut checked)?;
        Ok(checked)
    }
}
