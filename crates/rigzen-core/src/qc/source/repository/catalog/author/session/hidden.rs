//! Keep the two measured endpoints separate from an ordinary numeric range
//! or menu. A shared reversal is a prerequisite for a new isolated scene
//! trial, never a scene grant by itself.
use super::*;
use crate::qc::source::repository::catalog::HiddenTrial;

impl Catalog {
    pub(in crate::qc) fn record_hidden_trials(
        &mut self,
        version: u8,
        approval: &str,
        trials: &[Trial],
    ) {
        for t in trials {
            self.6.hidden.entry(t.id).or_insert_with(|| HiddenTrial {
                version,
                approval: approval.into(),
                scenes: false,
            });
        }
    }

    pub(in super::super) fn room_verified(&self, id: u32) -> bool {
        self.6.hidden.get(&id).is_some_and(|p| p.version == 17)
    }

    pub(in super::super) fn effects_verified(&self, id: u32) -> bool {
        self.6.hidden.get(&id).is_some_and(|p| p.version == 19)
    }

    pub(in crate::qc) fn hidden_scene_probes(&self, trial: &mut Trial, room: bool) -> Result<&str> {
        let id = trial.id;
        let parent = self
            .6
            .hidden
            .get(&id)
            .filter(|p| p.version == if room { 17 } else { 19 })
            .context("require a complete matching hidden room or effects trial")?;
        let scope = self.session_controls(trial)?;
        // Re-run the full profile checks, including inheritance, dependency
        // edges and the exact normalized positions from the shared trial.
        let hidden = if room {
            self.room_trial(id)?
        } else {
            self.effects_trial(id)?
        };
        ensure!(
            hidden.assets.is_empty() && hidden.count == trial.count && !hidden.probes.is_empty(),
            "invalid QC hidden trial layout"
        );
        for p in &hidden.probes {
            let measured = scope
                .numeric
                .get(&p.key)
                .context("missing QC hidden reversal")?;
            ensure!(
                p.gate.is_none()
                    && p.second_gate.is_none()
                    && p.extended.as_ref().is_some_and(|e| e.mode.is_none())
                    && p.measured_start.map(f32::to_bits) == Some(p.expected.to_bits())
                    && p.target != p.expected
                    && measured.verified_edit
                    && measured.index == p.index
                    && measured.observed.map(f32::to_bits) == Some(p.expected.to_bits())
                    && measured.extended == p.extended,
                "QC hidden reversal differs for {id} {}",
                p.key
            );
        }
        *trial = hidden;
        Ok(&parent.approval)
    }

    pub(in crate::qc) fn record_hidden_scenes(&mut self, trial: &Trial) -> Result<()> {
        ensure!(
            trial
                .probes
                .iter()
                .all(|p| self.scene_trial(trial.id, p.index)),
            "missing QC hidden scene address"
        );
        self.6
            .hidden
            .get_mut(&trial.id)
            .context("missing QC shared trial")?
            .scenes = true;
        Ok(())
    }
}
