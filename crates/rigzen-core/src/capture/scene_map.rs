//! Host-assisted pairing or independent observation of a native scene change.
//! Neither operation writes the preset MIDI tables.
use super::{Qc, guard};
mod discovery;
mod native;
use crate::{
    digest,
    h90::install::{Playlist, Selection},
    qc::sweep::{Isolation, check_silent_grid, scene_index},
};
use anyhow::{Context, Result, ensure};
pub use native::{NativeObservation, NativeProbe, check_scene_receipt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::OnceLock};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Program {
    slot: u8,
    name: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SceneMap {
    format: String,
    version: u8,
    preset: String,
    position: u8,
    scenes: BTreeMap<char, Program>,
}

pub struct ScenePlan<'a> {
    reference: &'a Qc,
    prior: &'a Playlist,
    references: BTreeMap<u8, &'a Playlist>,
    selection: Option<Selection<'a>>,
    probe: Option<NativeProbe>,
    target: char,
    isolation: Isolation,
    review: Value,
    issued: OnceLock<()>,
    selected: OnceLock<()>,
}

pub struct ScenePermit<'p, 'a>(pub(crate) &'p ScenePlan<'a>);

impl ScenePermit<'_, '_> {
    pub(crate) fn confirm_qc(self) -> Result<()> {
        ensure!(
            self.0.selected.set(()).is_ok(),
            "QC selection already confirmed"
        );
        Ok(())
    }
}

impl SceneMap {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let map: Self = crate::source::change_document(bytes)?;
        let label = |s: &str| !s.trim().is_empty() && !s.chars().any(char::is_control);
        ensure!(
            map.format == "rigzen.scene-map"
                && map.version == 1
                && label(&map.preset)
                && !map.scenes.is_empty(),
            "expected rigzen.scene-map version 1 with a named preset and scenes"
        );
        for (&letter, program) in &map.scenes {
            scene_index(letter)?;
            ensure!(
                (1..=99).contains(&program.slot) && label(&program.name),
                "invalid H90 scene program"
            );
        }
        Ok(map)
    }

    fn target(&self, position: u8, title: &str, scene: char) -> Result<&Program> {
        ensure!(
            self.position == position && self.preset == title,
            "QC preset position or title differs from the map"
        );
        self.scenes.get(&scene).context("QC scene is not mapped")
    }

    pub fn plan<'a>(
        &self,
        qc: &'a Qc,
        playlist: &'a Playlist,
        scene: Option<char>,
        isolation: Isolation,
    ) -> Result<ScenePlan<'a>> {
        self.plan_with_references(qc, playlist, &[], scene, isolation)
    }

    pub fn plan_with_references<'a>(
        &self,
        qc: &'a Qc,
        playlist: &'a Playlist,
        archives: &'a [Playlist],
        scene: Option<char>,
        isolation: Isolation,
    ) -> Result<ScenePlan<'a>> {
        self.plan_for(qc, playlist, archives, scene, isolation, None)
    }

    pub fn plan_for<'a>(
        &self,
        qc: &'a Qc,
        playlist: &'a Playlist,
        archives: &'a [Playlist],
        scene: Option<char>,
        isolation: Isolation,
        probe: Option<NativeProbe>,
    ) -> Result<ScenePlan<'a>> {
        let (pos, title, active) = qc.clean_local_position()?;
        let target = scene.unwrap_or(active);
        let program = self.target(pos, title, target)?;
        ensure!(
            qc.target.is_some() && qc.state.binding.is_some() && isolation.h90_slot.is_none(),
            "expected a verified QC target without independent MIDI"
        );
        let configured = if probe.is_some() {
            ensure!(
                active != target,
                "choose a different QC scene to observe a transition"
            );
            crate::qc::wire::native_scene_pc(qc.working_grid()?, title, program.slot - 1)?
        } else {
            check_silent_grid(qc.working_grid()?, title)?;
            crate::qc::wire::check_scene_midi(qc.working_grid()?)?;
            None
        };
        let references = playlist.scene_references(archives)?;
        for (&letter, assignment) in &self.scenes {
            ensure!(
                qc.snapshot.scenes.contains_key(&letter),
                "QC scene is absent"
            );
            playlist.scene_program(assignment.slot, &assignment.name, &references)?;
        }
        let (from_slot, playlist_hash) = playlist.scene_state(&references)?;
        let mut source = digest(&serde_json::to_vec(&(self, &qc.fingerprint, target))?);
        if !references.is_empty() {
            source = digest(&serde_json::to_vec(&(
                source,
                Playlist::scene_reference_digest(&references)?,
            ))?);
        }
        let selection = if probe.is_some() {
            ensure!(
                from_slot != program.slot,
                "choose a different H90 program to distinguish a recall"
            );
            None
        } else {
            playlist.scene_selection(program.slot, &program.name, &source, &references)?
        };
        let mut review = json!({
            "format":"rigzen.scene-selection","version":1,"source":"host_scene_map",
            "position":pos,"preset":title,"from_scene":active,"scene":target,
            "from_slot":from_slot,"slot":program.slot,"program":program.name,
            "qc_scene_requests":u8::from(active!=target),"h90_program_changes":u8::from(selection.is_some()),
            "channel":1,"program_change":program.slot-1,"isolation":isolation,
            "qc_directory_records":256,"h90_saved_files":99,"saves":0,
            "automatic_retry":false,"native_qc_midi":false
        });
        if !references.is_empty() {
            review["reference_requirements"] = Playlist::scene_requirements(&references);
        }
        if let Some(config) = &probe {
            review["format"] = "rigzen.native-scene-test".into();
            review["source"] = if config.physical {
                "physical_footswitch"
            } else {
                "qc_scene_request"
            }
            .into();
            review["qc_scene_requests"] = u8::from(!config.physical).into();
            review["native_qc_midi"] = configured.is_some().into();
            review["configured_v2_index"] = json!(configured);
            review["monitor"] =
                json!({"input_sha256":config.input_sha256,"seconds":config.seconds()});
            review["h90_program_changes"] = 0.into();
            review["h90_selection_observation_only"] = true.into();
            review["automatic_return"] = false.into();
            if !references.is_empty() {
                review["reference_requirements"]["notification_pair_required_on_entry_or_exit"] =
                    false.into();
            }
        }
        review["plan_id"] = digest(&serde_json::to_vec(&(&review, source, playlist_hash))?).into();
        Ok(ScenePlan {
            reference: qc,
            prior: playlist,
            references,
            selection,
            probe,
            target,
            isolation,
            review,
            issued: OnceLock::new(),
            selected: OnceLock::new(),
        })
    }
}

impl ScenePlan<'_> {
    pub fn review(&self) -> &Value {
        &self.review
    }

    pub fn selection(&self) -> Option<&Selection<'_>> {
        self.selection.as_ref()
    }

    pub fn check_playlist(&self, fresh: &Playlist) -> Result<()> {
        ensure!(
            self.prior.scene_state(&self.references)? == fresh.scene_state(&self.references)?,
            "H90 selection, working controls or saved files changed"
        );
        Ok(())
    }

    pub fn check_qc(&self, previous: Option<&Qc>, fresh: &Qc, reached: bool) -> Result<()> {
        let last = previous.unwrap_or(self.reference);
        let (Some(reference), Some(observed), Some(_)) = (
            &self.reference.state.binding,
            &fresh.state.binding,
            &last.state.binding,
        ) else {
            anyhow::bail!("missing QC scene identity");
        };
        guard::ordered(&last.state, &fresh.state, true)?;
        let (pos, title, scene) = self.reference.clean_local_position()?;
        ensure!(
            fresh.clean_local_position()?
                == (pos, title, if reached { self.target } else { scene })
                && fresh.working_grid()? == self.reference.working_grid()?
                && fresh.state.directory == self.reference.state.directory
                && observed.device == reference.device
                && observed.setlist == reference.setlist
                && observed.preset == reference.preset
                && observed.directory == reference.directory,
            "QC scene, grid, identity or setlist drift"
        );
        if self.probe.is_some() {
            ensure!(
                observed.records.len() == 256
                    && observed.records == reference.records
                    && observed.blank_records == reference.blank_records,
                "native scene trial requires all 256 unchanged QC directory records"
            );
        }
        Ok(())
    }

    pub(crate) fn isolation(&self) -> Isolation {
        self.isolation
    }
    pub(crate) fn target(&self) -> char {
        self.target
    }
}

impl<'a> ScenePlan<'a> {
    /// Release the bound program change only after the approved QC step.
    pub fn take_selection(&mut self, before: &Qc, reached: &Qc) -> Result<Option<Selection<'a>>> {
        ensure!(
            self.probe.is_none(),
            "no H90 sender in a native observation"
        );
        ensure!(
            self.selected.take().is_some(),
            "missing or consumed QC scene confirmation"
        );
        self.check_qc(None, before, false)?;
        self.check_qc(Some(before), reached, true)?;
        Ok(self.selection.take())
    }

    pub fn approve(
        &self,
        id: &str,
        muted: bool,
        clean: bool,
        pc_map: bool,
    ) -> Result<ScenePermit<'_, 'a>> {
        ensure!(
            self.review["plan_id"] == id && muted && clean && pc_map,
            "approve the exact map, isolated monitoring, clean pedal and channel 1 PC mapping"
        );
        ensure!(
            self.issued.set(()).is_ok(),
            "scene approval already consumed"
        );
        Ok(ScenePermit(self))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    mod native_cases;
    use crate::{
        capture::QcOrigin,
        qc::{
            source::{repository::Repository, tests::neutral_grid},
            wire::{Binding, Directory, Slot},
        },
    };

    fn sample(order: u64, scene: char) -> Result<Qc> {
        let mut qc = Qc::historical(&neutral_grid()?)?;
        qc.fingerprint = digest(&order.to_le_bytes());
        qc.state.origin = QcOrigin::WorkingCapture {
            position: 12,
            active_scene: scene,
            dirty: false,
            read_only: false,
        };
        qc.state.binding = Some(Binding {
            observed_us: order,
            device: digest(b"unit"),
            setlist: digest(b"setlist"),
            preset: digest(b"local"),
            directory: digest(b"listing"),
            blank_records: vec![],
            records: (0..256u32).map(|p| digest(&p.to_le_bytes())).collect(),
        });
        qc.state.directory = Some(Directory {
            name: "Test".into(),
            slots: (0..256)
                .map(|position| Slot {
                    position,
                    name: qc.state.name.clone(),
                    is_readonly: false,
                    has_key: true,
                    has_cloud_id: false,
                })
                .collect(),
        });
        qc.target = Some(crate::capture::install::Target {
            catalog: Repository::read(&crate::qc::source::repository::tests::verification_catalog()),
            listing: vec![],
        });
        Ok(qc)
    }
    #[test]
    fn native_scene_has_no_host_program_permit_and_separates_silent_input() -> Result<()> {
        let qc = sample(1, 'A')?;
        let prior = crate::h90::install::scene_targets()?;
        let map=SceneMap::parse(b"format: rigzen.scene-map\nversion: 1\npreset: Neutral\nposition: 12\nscenes:\n  B: {slot: 1, name: Echo}")?;
        let build = |physical| {
            map.plan_for(
                &qc,
                &prior,
                &[],
                Some('B'),
                Isolation::default(),
                Some(NativeProbe::new("Test", physical)?),
            )
        };
        let mut plan = build(false)?;
        assert!(plan.selection().is_none());
        assert_eq!(plan.review()["h90_program_changes"], 0);
        assert_eq!(plan.review()["qc_scene_requests"], 1);
        let physical = build(true)?;
        assert_eq!(physical.review()["qc_scene_requests"], 0);
        assert_ne!(plan.review()["plan_id"], physical.review()["plan_id"]);
        assert_eq!(plan.review()["configured_v2_index"], Value::Null);
        let before = sample(2, 'A')?;
        let after = sample(3, 'B')?;
        let guard = sample(4, 'B')?;
        let last = sample(5, 'B')?;
        let qc_steps = [&before, &after, &guard, &last];
        let key = plan.review()["plan_id"].as_str().unwrap().to_owned();
        plan.approve(&key, true, true, true)?.confirm_qc()?;
        assert!(plan.take_selection(&before, &after).is_err());
        let mut monitor = crate::monitor::Recorder::new(30)?;
        monitor.receive(10, &[0xc0, 0]);
        let log = monitor.finish()?;
        let result = plan.native_result(&prior, qc_steps, &prior, &log)?;
        assert_eq!(
            result["midi_observation"]["comparison"]["status"],
            "single_expected_pc"
        );
        assert_eq!(result["single_matching_pc_and_transition"], false);
        assert!(
            physical
                .native_result(&prior, qc_steps, &prior, &log)
                .is_err()
        );
        let log = crate::monitor::Recorder::new(30)?.finish()?;
        assert_eq!(
            plan.native_result(&prior, qc_steps, &prior, &log)?["midi_observation"]["comparison"]["status"],
            "no_pc_or_cc"
        );
        assert!(NativeProbe::new(" ", false).is_err());
        Ok(())
    }
    #[test]
    fn mapped_scene_only_changes_the_device_that_needs_it() -> Result<()> {
        let original = sample(1, 'A')?;
        let pedal = crate::h90::install::guarded_target()?;
        let map=SceneMap::parse(b"format: rigzen.scene-map\nversion: 1\npreset: Neutral\nposition: 12\nscenes:\n  A: {slot: 99, name: Existing}\n  B: {slot: 99, name: Existing}")?;
        let noop = map.plan(&original, &pedal, None, Isolation::default())?;
        assert_eq!(noop.review()["qc_scene_requests"], 0);
        assert_eq!(noop.review()["h90_program_changes"], 0);
        let mut plan = map.plan(&original, &pedal, Some('B'), Isolation::default())?;
        assert_eq!(plan.review()["qc_scene_requests"], 1);
        assert_eq!(plan.review()["h90_program_changes"], 0);
        let before = sample(2, 'A')?;
        let after = sample(3, 'B')?;
        assert!(plan.take_selection(&before, &after).is_err());
        assert!(plan.check_qc(Some(&before), &before, false).is_err());
        assert!(plan.check_qc(Some(&before), &after, false).is_err());
        let id = plan.review()["plan_id"].as_str().unwrap().to_owned();
        assert!(plan.approve("stale", true, true, true).is_err());
        assert!(plan.approve(&id, true, true, false).is_err());
        let permit = plan.approve(&id, true, true, true)?;
        assert!(plan.approve(&id, true, true, true).is_err());
        assert!(plan.selected.get().is_none());
        permit.confirm_qc()?;
        assert!(plan.take_selection(&before, &after)?.is_none());
        let mut drift = sample(4, 'B')?;
        drift.state.binding.as_mut().unwrap().preset = digest(b"changed");
        assert!(plan.check_qc(Some(&after), &drift, true).is_err());
        Ok(())
    }
    #[test]
    fn changing_program_requires_completed_scene_and_cannot_repeat() -> Result<()> {
        let original = sample(1, 'A')?;
        let prior = crate::h90::install::scene_targets()?;
        let map = SceneMap::parse(b"format: rigzen.scene-map\nversion: 1\npreset: Neutral\nposition: 12\nscenes:\n  B: {slot: 1, name: Echo}")?;
        let before = sample(2, 'A')?;
        let after = sample(3, 'B')?;
        let build = || map.plan(&original, &prior, Some('B'), Isolation::default());
        let mut stopped = build()?;
        let id = stopped.review()["plan_id"].as_str().unwrap().to_owned();
        stopped.approve(&id, true, true, true)?;
        assert!(stopped.take_selection(&before, &after).is_err());
        let mut plan = build()?;
        assert_eq!(plan.review()["h90_program_changes"], 1);
        plan.approve(&id, true, true, true)?.confirm_qc()?;
        let selection = plan.take_selection(&before, &after)?.unwrap();
        assert_eq!(selection.preview()["slot"], 1);
        assert!(plan.take_selection(&before, &after).is_err());
        Ok(())
    }

    #[test]
    fn reference_bound_scene_keeps_qc_gate_and_requires_a_separate_return() -> Result<()> {
        let (prior, hall) = Playlist::scene_test_samples()?;
        let refs = std::slice::from_ref(&hall);
        let original = sample(1, 'A')?;
        let before = sample(2, 'A')?;
        let reached = sample(3, 'B')?;
        let isolation = Isolation::default();
        let map = SceneMap::parse(b"format: rigzen.scene-map\nversion: 1\npreset: Neutral\nposition: 12\nscenes:\n  A: {slot: 99, name: Existing}\n  B: {slot: 42, name: Hall test}")?;
        let probe = map.plan_for(
            &original,
            &prior,
            refs,
            Some('B'),
            isolation,
            Some(NativeProbe::new("Test", true)?),
        )?;
        let guard = sample(4, 'B')?;
        let last = sample(5, 'B')?;
        let qc_steps = [&before, &reached, &guard, &last];
        let mut monitor = crate::monitor::Recorder::new(20)?;
        monitor.receive(40, &[0xc0, 41]);
        let result = probe.native_result(&prior, qc_steps, &hall, &monitor.finish()?)?;
        assert_eq!(result["single_matching_pc_and_transition"], true);
        assert_eq!(result["native_midi_cause_verified"], false);
        let mut monitor = crate::monitor::Recorder::new(20)?;
        monitor.receive(40, &[0xc0, 41]);
        monitor.receive(50, &[0xc0, 41]);
        let result = probe.native_result(&prior, qc_steps, &hall, &monitor.finish()?)?;
        assert_eq!(result["single_matching_pc_and_transition"], false);
        assert!(map.plan(&original, &prior, Some('B'), isolation).is_err());
        let mut plan = map.plan_with_references(&original, &prior, refs, Some('B'), isolation)?;
        assert_eq!(
            plan.review()["reference_requirements"]["slots"],
            json!([42])
        );
        assert_eq!(plan.review()["h90_program_changes"], 1);
        assert!(plan.check_playlist(&hall).is_err());
        let id = plan.review()["plan_id"].as_str().unwrap().to_owned();
        plan.check_playlist(&prior)?;
        assert!(plan.take_selection(&before, &reached).is_err());
        plan.approve(&id, true, true, true)?.confirm_qc()?;
        let selection = plan.take_selection(&before, &reached)?.unwrap();
        assert_eq!(selection.preview()["slot"], 42);
        assert_eq!(selection.preview()["notification_pair_required"], true);
        assert!(plan.take_selection(&before, &reached).is_err());
        let back = map.plan_with_references(&reached, &hall, refs, Some('A'), isolation)?;
        assert_eq!(back.review()["h90_program_changes"], 1);
        assert!(back.approve(&id, true, true, true).is_err());
        let same = map.plan_with_references(&reached, &hall, refs, None, isolation)?;
        assert_eq!(same.review()["h90_program_changes"], 0);
        same.check_playlist(&hall)?;
        let standard = SceneMap::parse(b"format: rigzen.scene-map\nversion: 1\npreset: Neutral\nposition: 12\nscenes:\n  A: {slot: 99, name: Existing}")?;
        let legacy = standard.plan(&original, &prior, None, isolation)?;
        let again = standard.plan_with_references(&original, &prior, &[], None, isolation)?;
        assert_eq!(legacy.review(), again.review());
        assert!(legacy.review().get("reference_requirements").is_none());
        let extra = standard.plan_with_references(&original, &prior, refs, None, isolation)?;
        assert_ne!(legacy.review()["plan_id"], extra.review()["plan_id"]);
        Ok(())
    }

    const EXAMPLE: &str = "format: rigzen.scene-map\nversion: 1\npreset: Warm\nposition: 12\nscenes:\n  A: {slot: 1, name: Light}\n  H: {slot: 99, name: Echo}\n";
    #[test]
    fn checked_map_selects_exact_roles_and_round_trips() -> Result<()> {
        let map = SceneMap::parse(EXAMPLE.as_bytes())?;
        let json = serde_json::to_vec(&map)?;
        let again = SceneMap::parse(&json)?;
        assert_eq!(again.target(12, "Warm", 'A')?.slot, 1);
        assert_eq!(again.target(12, "Warm", 'H')?.slot, 99);
        assert!(again.target(12, "Warm", 'C').is_err());
        assert!(again.target(11, "Warm", 'A').is_err());
        assert!(again.target(12, "warm", 'A').is_err());
        Ok(())
    }
    #[test]
    fn rejects_duplicate_scene_bad_slot_and_raw_midi() {
        for bad in [
            "  A: {slot: 2, name: Again}",
            "  Z: {slot: 1, name: Test}",
            "  C: {slot: 0, name: Test}",
            "  C: {slot: 100, name: Test}",
            "  C: {slot: 1, name: Test, channel: 2}",
            "program_change: 4",
            "  C: {slot: 2, name: ''}",
        ] {
            assert!(
                SceneMap::parse(format!("{EXAMPLE}{bad}\n").as_bytes()).is_err(),
                "{bad}"
            );
        }
    }
}
