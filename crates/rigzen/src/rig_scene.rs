//! Host-directed, one-shot scene and program selection.
use crate::{archive, rig_install};
use anyhow::{Context, Result, ensure};
use rigzen_core::{
    capture::{Qc, SceneMap, ScenePlan},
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

fn verify(plan: &ScenePlan<'_>, dir: &Path) -> Result<Value> {
    ensure!(
        archive::member(dir, "scene.json")? == serde_json::to_vec_pretty(plan.review())?,
        "scene intent differs from the plan"
    );
    plan.check_playlist(&h90(dir, "prior")?)?;
    let before = qc(dir, "qc-before")?;
    let reached = qc(dir, "qc-selected")?;
    let guard = qc(dir, "qc-guard")?;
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
    plan.check_qc(Some(&guard), &qc(dir, "qc-final")?, true)?;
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
            let build =
                || map.plan_with_references(&target, &pedal, &references, self.scene, isolation);
            let plan = build()?;
            if let Some(run) = &self.verify {
                let verified = verify(&plan, run)?;
                ensure!(
                    archive::member(run, "pair.json")? == serde_json::to_vec_pretty(&verified)?,
                    "scene receipt changed"
                );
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
        let outputs = live::exclusive_session(|transport| {
            rigzen_core::qc::wire::select_mapped_scene(transport, permit, |after, sample| {
                live::save_qc(
                    sample,
                    &out.join(if after { "qc-selected" } else { "qc-before" }),
                    !after,
                )
            })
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
    use clap::Parser;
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
