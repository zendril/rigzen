//! A QC-only scene request or one physical switch window, with passive
//! observation of a separate MIDI input. Never exposes an H90 permit.
use super::*;
use crate::monitor::Log;

/// The port is operator-selected. Do not put machine-specific names into reports.
#[derive(Clone, Serialize)]
pub struct NativeProbe {
    pub(super) input_sha256: String,
    pub(super) physical: bool,
}

/// A complete, checked scene transition. A previously printed JSON summary
/// cannot be substituted for the individual observations.
pub struct NativeObservation(Value);

impl NativeObservation {
    pub fn into_result(self) -> Value {
        self.0
    }

    pub(crate) fn report(&self) -> &Value {
        &self.0
    }
}

pub fn check_scene_receipt(verified: &Value, receipt: &[u8]) -> Result<bool> {
    if receipt == serde_json::to_vec_pretty(verified)? {
        return Ok(true);
    }
    // The first private pilot kept only counts and program numbers in
    // pair.json. Recompute every field it did record and flag that limit.
    if verified["format"] == "rigzen.native-scene-test" {
        let mut legacy = verified.clone();
        legacy
            .as_object_mut()
            .context("expected an object receipt")?
            .remove("observation_sha256");
        if receipt == serde_json::to_vec_pretty(&legacy)? {
            return Ok(false);
        }
    }
    anyhow::bail!("scene receipt changed")
}

impl NativeProbe {
    /// Validate both command-line and offline MCP native trial requests.
    pub fn requested(
        input: Option<&str>,
        physical: bool,
        scene: Option<char>,
    ) -> Result<Option<Self>> {
        let Some(input) = input else {
            ensure!(
                !physical,
                "supply an exact MIDI input with a footswitch trial"
            );
            return Ok(None);
        };
        ensure!(
            scene.is_some(),
            "request a specific scene for a native observation"
        );
        Self::new(input, physical).map(Some)
    }

    pub fn new(input: &str, physical: bool) -> Result<Self> {
        ensure!(
            !input.trim().is_empty() && input.len() <= 512 && !input.chars().any(char::is_control),
            "specify one exact MIDI input"
        );
        Ok(Self {
            input_sha256: digest(input.as_bytes()),
            physical,
        })
    }

    pub fn seconds(&self) -> u8 {
        if self.physical { 20 } else { 30 }
    }

    pub(crate) fn check_input(&self, input: &str) -> Result<()> {
        ensure!(
            self.input_sha256 == digest(input.as_bytes()),
            "MIDI input differs from the approved trial"
        );
        Ok(())
    }
}

impl ScenePlan<'_> {
    pub fn probe(&self) -> Option<&NativeProbe> {
        self.probe.as_ref()
    }

    pub(crate) fn physical_switch(&self) -> bool {
        self.probe().is_some_and(|p| p.physical)
    }

    /// Require independent QC, H90 and MIDI observations. A PC on a USB
    /// monitor cannot prove what traversed a separate DIN cable.
    pub fn native_result(
        &self,
        prior: &Playlist,
        [before, reached, guard, final_qc]: [&Qc; 4],
        after: &Playlist,
        log: &Log,
    ) -> Result<Value> {
        Ok(self
            .native_observation(prior, [before, reached, guard, final_qc], after, log)?
            .into_result())
    }

    pub fn native_observation(
        &self,
        prior: &Playlist,
        [before, reached, guard, final_qc]: [&Qc; 4],
        after: &Playlist,
        log: &Log,
    ) -> Result<NativeObservation> {
        let config = self.probe().context("expected a native QC scene trial")?;
        ensure!(
            before.target.is_some(),
            "expected a full QC preflight archive"
        );
        self.check_playlist(prior)?;
        self.check_qc(None, before, false)?;
        self.check_qc(Some(before), reached, true)?;
        self.check_qc(Some(reached), guard, true)?;
        self.check_qc(Some(guard), final_qc, true)?;
        // Log also implements Deserialize. Enforce the same bounds and
        // event ordering for callers that didn't use the archive reader.
        let log = Log::parse(&serde_json::to_vec(log)?)?;
        ensure!(
            log.duration_ms() == u32::from(config.seconds()) * 1000,
            "MIDI window duration differs"
        );
        let (from, initial_identity) = prior.scene_state(&self.references)?;
        let expected = u8::try_from(
            self.review["slot"]
                .as_u64()
                .context("missing destination")?,
        )?;
        let (slot, final_identity) = after.scene_state(&self.references)?;
        ensure!(
            slot == from || slot == expected,
            "unexpected H90 position during native QC trial"
        );
        if slot == from {
            self.check_playlist(after)?;
        } else {
            self.prior
                .check_native_scene(after, slot, &self.references)?;
        }
        let activity = log.activity();
        let comparison = activity.compare(1, u32::from(expected - 1));
        let single = comparison["status"] == "single_expected_pc";
        let moved = slot == expected && from != slot;
        let mut result = self.review.clone();
        result["observation_sha256"] = digest(&serde_json::to_vec(&(
            &self.review["plan_id"],
            initial_identity,
            [
                &before.fingerprint,
                &reached.fingerprint,
                &guard.fingerprint,
                &final_qc.fingerprint,
            ],
            &log,
            final_identity,
        ))?)
        .into();
        result["observed_slot"] = slot.into();
        result["h90_changed_to_target"] = moved.into();
        result["single_matching_pc_and_transition"] = (single && moved).into();
        result["midi_observation"] = json!({"activity":activity,"comparison":comparison});
        result["qc_grid_unchanged"] = true.into();
        result["qc_directory_unchanged"] = true.into();
        result["h90_saved_files_unchanged"] = true.into();
        result["native_midi_cause_verified"] = false.into();
        result["din_path_verified"] = false.into();
        Ok(NativeObservation(result))
    }
}
