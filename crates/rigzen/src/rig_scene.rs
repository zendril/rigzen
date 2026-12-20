//! One host-directed selection or a monitored native QC scene trial.
use crate::{archive, rig_install};
use anyhow::{Context, Result, ensure};
use rigzen_core::{
    capture::{NativeProbe, Qc, SceneMap, ScenePlan},
    h90::install::Playlist,
    qc::sweep::Isolation,
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

mod mcp;

#[derive(clap::Args)]
pub(crate) struct Args {
    /// Clean, named QC preset from read qc --target.
    #[arg(long)]
    qc: PathBuf,
    /// Complete read h90 --playlist --target archive.
    #[arg(long)]
    playlist: PathBuf,
    /// Clean H90 target archive for a supported saved library program. Repeat for more slots.
    #[arg(long, value_name = "ARCHIVE")]
    reference: Vec<PathBuf>,
    /// Private rigzen.scene-map YAML or JSON. Omit to discover eligible saved programs.
    #[arg(long)]
    map: Option<PathBuf>,
    /// Requested QC scene (A-H). Defaults to following the already selected scene.
    #[arg(long, requires = "map")]
    scene: Option<char>,
    /// Test one QC-only transition and monitor this exact MIDI input. No H90 Program Change.
    #[arg(long,requires_all=["map","scene"])]
    probe_input: Option<String>,
    /// Observe a physical scene switch instead of issuing a QC scene request.
    #[arg(long, requires = "probe_input")]
    footswitch: bool,
    /// Both XLR outputs are physically disconnected.
    #[arg(long)]
    xlr_disconnected: bool,
    /// Headphones cannot produce sound.
    #[arg(long)]
    headphones_off: bool,
    /// Offline scene-map preview tools over stdio.
    #[arg(long, conflicts_with_all=["execute","verify","map"])]
    mcp: bool,
    /// Apply one exact plan to both devices. No saves or automatic return.
    #[arg(long,requires_all=["map","approve","muted","confirm_clean","confirm_pc_map","out"],conflicts_with="verify")]
    execute: bool,
    #[arg(long, requires = "execute")]
    approve: Option<String>,
    /// Confirm all monitoring isolated and no other editor or controller active.
    #[arg(long, requires = "execute")]
    muted: bool,
    /// Confirm the working programs have no unsaved edits.
    #[arg(long, requires = "execute")]
    confirm_clean: bool,
    /// Confirm isolated H90 channel 1 mapping with PC 0 for slot 1.
    #[arg(long, requires = "execute")]
    confirm_pc_map: bool,
    #[arg(long, requires = "execute")]
    out: Option<PathBuf>,
    /// Verify one completed run offline.
    #[arg(long, requires = "map")]
    verify: Option<PathBuf>,
}

fn qc(dir: &Path, name: &str) -> Result<Qc> {
    archive::checked(&dir.join(name))?.qc()
}

fn h90(dir: &Path, name: &str) -> Result<Playlist> {
    archive::checked(&dir.join(name))?.installation_playlist()
}

fn check_native_journal(dir: &Path) -> Result<()> {
    ensure!(
        dir.symlink_metadata()?.is_dir(),
        "expected a regular trial directory"
    );
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let kind = entry.file_type()?;
        let allowed = match name.to_str() {
            Some("scene.json" | "midi.json" | "pair.json") => kind.is_file(),
            Some("prior" | "observed" | "qc-before" | "qc-selected" | "qc-guard" | "qc-final") => {
                kind.is_dir()
            }
            _ => false,
        };
        ensure!(
            allowed,
            "unexpected host selection or extra evidence in native trial"
        );
    }
    Ok(())
}

fn check_receipt(verified: &Value, receipt: &[u8]) -> Result<()> {
    if receipt == serde_json::to_vec_pretty(verified)? {
        return Ok(());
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
            eprintln!(
                "Earlier native trial receipt. Rechecked observations, but the original receipt did not bind the exact MIDI event times or capture hashes."
            );
            return Ok(());
        }
    }
    anyhow::bail!("scene receipt changed")
}

fn verify(plan: &ScenePlan<'_>, dir: &Path) -> Result<Value> {
    ensure!(
        archive::member(dir, "scene.json")? == serde_json::to_vec_pretty(plan.review())?,
        "scene intent differs from the plan"
    );
    let prior = h90(dir, "prior")?;
    let before = qc(dir, "qc-before")?;
    let reached = qc(dir, "qc-selected")?;
    let guard = qc(dir, "qc-guard")?;
    let last = qc(dir, "qc-final")?;
    if plan.probe().is_some() {
        check_native_journal(dir)?;
        let log = rigzen_core::monitor::Log::parse(&archive::member(dir, "midi.json")?)?;
        return plan.native_result(
            &prior,
            [&before, &reached, &guard, &last],
            &h90(dir, "observed")?,
            &log,
        );
    }
    ensure!(
        !dir.join("midi.json").try_exists()? && !dir.join("observed").try_exists()?,
        "unexpected native trial evidence in host selection"
    );
    plan.check_playlist(&prior)?;
    plan.check_qc(None, &before, false)?;
    plan.check_qc(Some(&before), &reached, true)?;
    plan.check_qc(Some(&reached), &guard, true)?;
    let slot = u8::try_from(
        plan.review()["slot"]
            .as_u64()
            .context("invalid mapped program")?,
    )?;
    let mut result = plan.review().clone();
    let recorded = dir.join("recall");
    if let Some(selection) = plan.selection() {
        ensure!(
            !dir.join("unchanged").try_exists()?,
            "unexpected no-op evidence"
        );
        ensure!(
            archive::member(dir, "recall.attempt")? == archive::member(&recorded, "intent.json")?,
            "H90 scene selection attempt differs from its intent"
        );
        let (log, feedback) = rig_install::recorded_recall(&recorded, slot)?;
        let checked = if selection.preview()["notification_pair_required"] == true {
            let checked = selection.verify_referenced_scene(
                &log,
                &archive::member(&recorded.join("after"), "snapshot.syx")?,
                &archive::member(&recorded, "events.syx")?,
            )?;
            ensure!(
                checked["feedback"] == feedback,
                "H90 scene recall feedback changed"
            );
            checked
        } else {
            selection.verify(&log)?
        };
        result["working_controls_matched"] = checked["working_controls_matched"].clone();
        result["notification_checked"] = (!feedback.is_null()).into();
    } else {
        ensure!(
            !recorded.try_exists()? && !dir.join("recall.attempt").try_exists()?,
            "unexpected H90 selection"
        );
        plan.check_playlist(&h90(dir, "unchanged")?)?;
    }
    plan.check_qc(Some(&guard), &last, true)?;
    result["qc_grid_unchanged"] = true.into();
    result["qc_directory_unchanged"] = true.into();
    result["h90_saved_files_unchanged"] = true.into();
    result["working_pair_verified"] = true.into();
    result["native_midi_cause_verified"] = false.into();
    Ok(result)
}

#[cfg(windows)]
fn observe_qc(dir: &Path, name: &str, outputs: &rigzen_core::qc::wire::SceneOutputs) -> Result<Qc> {
    let sample = crate::live::exclusive_session(|transport| outputs.observe(transport))?;
    crate::live::save_qc(&sample, &dir.join(name), false)?;
    qc(dir, name)
}

impl Args {
    pub(crate) fn dispatch(self) -> Result<()> {
        let target = archive::checked(&self.qc)?.qc()?;
        let pedal = archive::checked(&self.playlist)?.installation_playlist()?;
        ensure!(self.reference.len() <= 99, "too many H90 scene references");
        let references = self
            .reference
            .iter()
            .map(|path| archive::checked(path)?.installation_playlist())
            .collect::<Result<Vec<_>>>()?;
        let isolation = Isolation {
            xlr_disconnected: self.xlr_disconnected,
            headphones_off: self.headphones_off,
            h90_slot: None,
        };
        if self.mcp {
            return mcp::serve(target, pedal, references, isolation);
        }
        let result = if let Some(file) = &self.map {
            let map = SceneMap::parse(&crate::read(file)?)?;
            let build = || {
                let probe = NativeProbe::requested(
                    self.probe_input.as_deref(),
                    self.footswitch,
                    self.scene,
                )?;
                map.plan_for(&target, &pedal, &references, self.scene, isolation, probe)
            };
            let plan = build()?;
            if let Some(run) = &self.verify {
                let verified = verify(&plan, run)?;
                check_receipt(&verified, &archive::member(run, "pair.json")?)?;
                verified
            } else if self.execute {
                #[cfg(windows)]
                {
                    self.run(plan)?;
                    let completed = build()?;
                    let run = self.out.as_deref().context("missing run folder")?;
                    let verified = verify(&completed, run)?;
                    crate::write_new(
                        &run.join("pair.json"),
                        &serde_json::to_vec_pretty(&verified)?,
                    )?;
                    verified
                }
                #[cfg(not(windows))]
                anyhow::bail!("live scene selection requires Windows")
            } else {
                plan.review().clone()
            }
        } else {
            json!({"h90":pedal.scene_programs_with_references(&references)?,"device_access":false})
        };
        println!("{}", serde_json::to_string_pretty(&result)?);
        Ok(())
    }

    #[cfg(windows)]
    fn run(&self, mut plan: ScenePlan<'_>) -> Result<()> {
        use crate::{Device, live, stage, write_new};
        let id = self.approve.as_deref().context("missing scene approval")?;
        let permit = plan.approve(id, self.muted, self.confirm_clean, self.confirm_pc_map)?;
        let out = self.out.as_deref().context("missing scene journal")?;
        stage::create(out)?;
        let intent = serde_json::to_vec_pretty(plan.review())?;
        let parent = out.parent().context("invalid run path")?;
        write_new(&parent.join(format!("scene-{id}.attempt.json")), &intent)
            .context("cannot claim this scene plan. Check previous attempts without retrying")?;
        write_new(&out.join("scene.json"), &intent)?;
        live::read(Device::H90, Some(&out.join("prior")), true, true, None)?;
        plan.check_playlist(&h90(out, "prior")?)?;
        let record = |after: bool, sample: &rigzen_core::qc::wire::LiveSnapshot| {
            live::save_qc(
                sample,
                &out.join(if after { "qc-selected" } else { "qc-before" }),
                !after,
            )
        };
        if let Some(probe) = plan.probe() {
            let name = self
                .probe_input
                .as_deref()
                .context("missing native MIDI input")?;
            let (outputs, log) = live::monitor_during(name, probe.seconds(), |arm| {
                live::exclusive_session(|transport| {
                    permit.observe_native_scene(transport, name, |physical| {
                        arm()?;
                        if physical {
                            eprintln!("Press the QC switch for scene {} once now. Leave the H90 untouched.", plan.review()["scene"]);
                        }
                        Ok(())
                    }, record)
                })
            })?;
            write_new(&out.join("midi.json"), &serde_json::to_vec_pretty(&log)?)?;
            let reached = qc(out, "qc-selected")?;
            let guard = observe_qc(out, "qc-guard", &outputs)?;
            plan.check_qc(Some(&reached), &guard, true)?;
            live::read(Device::H90, Some(&out.join("observed")), true, true, None)?;
            let last = observe_qc(out, "qc-final", &outputs)?;
            return plan.check_qc(Some(&guard), &last, true);
        }
        let outputs = live::exclusive_session(|transport| {
            rigzen_core::qc::wire::select_mapped_scene(transport, permit, record)
        })?;
        let before = qc(out, "qc-before")?;
        let reached = qc(out, "qc-selected")?;
        let selection = plan.take_selection(&before, &reached)?;
        let guard = || {
            plan.check_qc(
                Some(&reached),
                &observe_qc(out, "qc-guard", &outputs)?,
                true,
            )
        };
        if let Some(selection) = selection {
            let key = selection.preview()["selection_id"]
                .as_str()
                .context("missing role approval")?
                .to_string();
            selection.deliver(
                &key,
                self.muted,
                self.confirm_clean,
                self.confirm_pc_map,
                |p| {
                    live::guarded_h90_role(
                        p,
                        &out.join("recall"),
                        &out.join("recall.attempt"),
                        guard,
                    )
                },
            )?;
        } else {
            guard()?;
            live::read(Device::H90, Some(&out.join("unchanged")), true, true, None)?;
            plan.check_playlist(&h90(out, "unchanged")?)?;
        }
        let last = observe_qc(out, "qc-final", &outputs)?;
        plan.check_qc(Some(&qc(out, "qc-guard")?), &last, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn replay_refuses_modified_digests_and_mixed_evidence() -> Result<()> {
        let previous = json!({"format":"rigzen.native-scene-test","observed_slot":2});
        let receipt = serde_json::to_vec_pretty(&previous)?;
        let mut trial = previous.clone();
        trial["observation_sha256"] = "calculated".into();
        check_receipt(&trial, &receipt)?;
        let current = serde_json::to_vec_pretty(&trial)?;
        check_receipt(&trial, &current)?;
        trial["observation_sha256"] = "different".into();
        assert!(check_receipt(&trial, &current).is_err());
        trial["observed_slot"] = 3.into();
        assert!(check_receipt(&trial, &receipt).is_err());
        let dir = std::env::temp_dir().join(format!(
            "rigzen-native-scene-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        std::fs::create_dir(&dir)?;
        std::fs::write(dir.join("midi.json"), b"{}")?;
        std::fs::create_dir(dir.join("observed"))?;
        check_native_journal(&dir)?;
        for name in [
            "recall.attempt",
            "recall",
            "unchanged",
            "edit.json",
            "events.syx",
        ] {
            let file = dir.join(name);
            std::fs::write(&file, b"{}")?;
            assert!(check_native_journal(&dir).is_err());
            std::fs::remove_file(file)?;
        }
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn native_trial_needs_an_input_and_explicit_scene() {
        let mut args = vec![
            "rigzen",
            "rig-scene",
            "--qc",
            "qc",
            "--playlist",
            "h90",
            "--map",
            "map",
            "--footswitch",
        ];
        assert!(crate::Cli::try_parse_from(&args).is_err());
        args.extend(["--probe-input", "Control"]);
        assert!(crate::Cli::try_parse_from(&args).is_err());
        args.extend(["--scene", "B"]);
        assert!(crate::Cli::try_parse_from(&args).is_ok());
        args.push("--execute");
        assert!(crate::Cli::try_parse_from(&args).is_err());
    }
    #[test]
    fn cannot_send_without_full_consent_or_from_mcp() {
        let mut args = vec![
            "rigzen",
            "rig-scene",
            "--qc",
            "qc",
            "--playlist",
            "h90",
            "--map",
            "map",
            "--scene",
            "C",
        ];
        assert!(crate::Cli::try_parse_from(&args).is_ok());
        args.extend(["--reference", "first", "--reference", "second"]);
        assert!(crate::Cli::try_parse_from(&args).is_ok());
        args.extend([
            "--execute",
            "--muted",
            "--confirm-clean",
            "--approve",
            "id",
            "--out",
            "dir",
        ]);
        assert!(crate::Cli::try_parse_from(&args).is_err());
        args.push("--confirm-pc-map");
        assert!(crate::Cli::try_parse_from(&args).is_ok());
        args.push("--mcp");
        assert!(crate::Cli::try_parse_from(&args).is_err());
    }
}
