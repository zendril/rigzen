//! Alternating, independently closed device sessions. A QC selection may
//! itself cause an H90 recall. Never drive a separate PC or open both devices.
use super::*;
use crate::qc::preset::MidiMessage;

/// Each call owns the device for its duration and closes it before returning.
/// H90 phases are before CREATE, after CREATE, original and variation.
pub trait VariationRig {
    type Qc: Transport;
    fn qc<R: Send>(&mut self, run: impl FnOnce(&mut Self::Qc) -> Result<R> + Send) -> Result<R>;
    fn h90(&mut self, phase: usize) -> Result<Playlist>;
}

pub(super) struct Pair {
    slot: u8,
    target: Playlist,
    fingerprint: String,
}

impl Pair {
    pub(super) fn bind(
        load: Option<MidiMessage>,
        target: Option<Playlist>,
    ) -> Result<Option<Self>> {
        let Some(message) = load else {
            ensure!(
                target.is_none(),
                "a silent QC variation must omit --paired-h90"
            );
            return Ok(None);
        };
        ensure!(
            message.channel == 1 && message.param3 < 99,
            "QC variation needs H90 channel 1 with PC 0..98 mapped to slots 1..99. Keep this preset in place for edits"
        );
        let slot = u8::try_from(message.param3 + 1)?;
        let target = target.with_context(|| format!("loading the QC preset can discard H90 edits. Supply --paired-h90 with a complete target already on slot {slot}"))?;
        target
            .require_alternate(slot)
            .context("a paired QC variation needs a unique supported saved H90 program")?;
        let fingerprint = target.fingerprint()?;
        let pair = Self {
            slot,
            target,
            fingerprint,
        };
        pair.check(&pair.target)?;
        Ok(Some(pair))
    }

    pub(super) fn review(&self) -> Value {
        json!({
            "target_sha256":self.fingerprint,"slot":self.slot,"channel":1,
            "first_pc":0,"program_change":self.slot-1,"bank_select":false,
            "warning":"Loading either QC preset can send this Program Change and discard unsaved H90 changes.",
            "confirm_h90_path_required":true,"requires_only_h90_responder":true,
            "requires_clean_active_slot":true,"full_target_reads":4,
            "direct_midi_events":0,"h90_configuration_writes":0
        })
    }

    fn check(&self, actual: &Playlist) -> Result<()> {
        self.target.check_selection(&self.fingerprint, actual, Some(self.slot))
            .with_context(|| format!("require clean H90 slot {} with the reviewed saved playlist and no working edits", self.slot))?;
        ensure!(
            actual.fingerprint()? == self.fingerprint,
            "H90 target differs from the reviewed full capture"
        );
        Ok(())
    }

    fn read(
        &self,
        rig: &mut impl VariationRig,
        phase: usize,
        after: u64,
    ) -> Result<(u64, Playlist)> {
        let state = rig.h90(phase)?;
        self.check(&state)?;
        let time = now_us()?;
        ensure!(time > after, "stale H90 variation observation");
        Ok((time, state))
    }

    pub(super) fn verify(
        &self,
        current: &CreatedGrid,
        evidence: &VariationEvidence,
        reads: &[(u64, Playlist); 4],
    ) -> Result<Value> {
        let times = reads.each_ref().map(|(time, _)| *time);
        ensure!(
            current.observed_us() < times[0]
                && times[0] < evidence.before.observed_us()
                && evidence.created.observed_us() < times[1]
                && times[1] < evidence.original.observed_us()
                && evidence.original.observed_us() < times[2]
                && times[2] < evidence.recalled.observed_us()
                && evidence.recalled.observed_us() < times[3],
            "out-of-order H90 variation evidence"
        );
        for (_, read) in reads {
            self.check(read)?;
        }
        Ok(
            json!({"target_sha256":self.fingerprint,"slot":self.slot,"channel":1,
            "program_change":self.slot-1,"on_load_preserved":true,"observed_us":times,
            "path_confirmed_by_operator":true,"active_slot_matched":true,"saved_positions_unchanged":99,
            "direct_midi_events":0,"h90_configuration_writes":0,"recall_cause_verified":false,
            "midi_transmission_verified":false,"complete_working_state_verified":false}),
        )
    }
}

impl Reopened {
    /// Check a private target against this exact preserved load. No save
    /// plan, approval, wiring claim or evidence of a triggered recall.
    pub fn inspect_paired_load(&self, target: Playlist) -> Result<Value> {
        let load = self.current().preserved_load(self.name())?;
        let pair = Pair::bind(load, Some(target))?.context("expected a QC preset-load message")?;
        let mut result = pair.review();
        result["archived_target_only"] = true.into();
        result["midi_transmission_verified"] = false.into();
        result["requires_live_preflight"] = true.into();
        Ok(result)
    }
}

impl VariationPlan {
    // Reopen the QC only after releasing the H90. Check the exact prior
    // selection, device, working bytes and directory again before any send.
    fn reconnect(
        &self,
        s: &mut Session<'_, impl Transport>,
        serial: &str,
        start: u64,
        prior: &CreatedGrid,
        outputs: &Outputs,
    ) -> Result<Vec<u8>> {
        let catalog = s.catalog(serial)?;
        unchanged(s, outputs)?;
        inventory(s, serial, &catalog, self.session.library())?;
        let fresh = s.created(serial, start, prior.position(), catalog)?;
        ensure!(
            fresh.device() == prior.device()
                && fresh.scene() == 'A'
                && !fresh.dirty()
                && self.same_target(prior, &fresh)?
                && fresh.working_grid() == prior.working_grid(),
            "QC changed during H90 readback. Leave both devices in place"
        );
        Ok(fresh.catalog)
    }

    /// An approval is consumed even if the first read fails. The caller
    /// records the plan, target, all four H90 checks and each QC intent.
    pub fn save_paired(
        &self,
        rig: &mut impl VariationRig,
        id: &str,
        confirm_h90_path: bool,
        mut journal: impl FnMut(VariationStep<'_>) -> Result<()> + Send,
    ) -> Result<Value> {
        let pair = self
            .pair
            .as_ref()
            .context("missing reviewed H90 variation target")?;
        ensure!(
            confirm_h90_path,
            "confirm only this H90 responds on channel 1 with PC 0 selecting slot 1 and no unsaved edits. Preset loads can discard H90 changes"
        );
        ensure!(
            self.review["save_id"] == id && self.issued.set(()).is_ok(),
            "stale or consumed QC variation approval"
        );
        let before = pair.read(rig, 0, self.session.current().observed_us())?;
        let state = rig.qc(|q| {
            connected(q, |s, serial, start| {
                ensure!(start > before.0, "stale QC variation preflight");
                create(s, serial, start, self, &mut journal)
            })
        })?;

        let created = pair.read(rig, 1, state.created.observed_us())?;
        let via = rig.qc(|q| {
            connected(q, |s, serial, start| {
                ensure!(start > created.0, "stale QC variation departure");
                let catalog = self.reconnect(s, serial, start, &state.created, &state.outputs)?;
                self.select_original(s, serial, &state, catalog, &mut journal)
            })
        })?;

        let original = pair.read(rig, 2, via.0.observed_us())?;
        let mut evidence = rig.qc(|q| {
            connected(q, |s, serial, start| {
                ensure!(start > original.0, "stale QC variation return");
                let catalog = self.reconnect(s, serial, start, &via.0, &state.outputs)?;
                self.select_variation(s, serial, state, via, catalog, &mut journal)
            })
        })?;
        let recalled = pair.read(rig, 3, evidence.recalled.observed_us())?;
        let reads = [before, created, original, recalled];
        journal(VariationStep::H90Times(reads.each_ref().map(|(t, _)| *t)))?;
        evidence.paired_h90 = Some(reads);
        self.verify(&evidence)
    }
}
