//! One private, file-only evidence index. Only the selected source supplies
//! settings. Proof paths describe observations and never command a device.
mod observe;
use crate::{
    archive, h90_pair, qc_build,
    source::install::{Input, QcInputs, playlist_capture, read_slots},
};
use anyhow::{Context, Result, ensure};
use clap::Args;
pub(crate) use observe::{Observe, inventory};
use rigzen_core::{
    digest,
    h90::install::{PairInput, PairReceipt, Playlist, Policy},
    source::{Installer, ManualAnchor},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[derive(Args)]
pub(crate) struct Inputs {
    #[command(flatten)]
    input: Input,
    /// Private rigzen.rig-evidence JSON index. All child folders are relative to its parent.
    #[arg(long)]
    evidence: PathBuf,
}

#[derive(Args)]
pub(crate) struct Audit {
    #[command(flatten)]
    files: Inputs,
    /// Compare a separate native QC file. Does not authenticate its origin.
    #[arg(long)]
    saved_qc: Option<PathBuf>,
    /// Original collection index from which this detached trial was derived.
    #[arg(long, requires = "origin_preset", value_name = "INDEX")]
    origin: Option<PathBuf>,
    /// Preset key in the original collection. Used only for the separate source check.
    #[arg(long, requires = "origin", value_name = "KEY")]
    origin_preset: Option<String>,
    /// Optional later manual observation run.
    #[arg(long)]
    manual: Option<PathBuf>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Index {
    format: String,
    version: u8,
    h90: Pedal,
    qc: Cortex,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pedal {
    playlist: String,
    init_sha256: String,
    creation: Creation,
    load_working: String,
    manual_working: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, tag = "mode", rename_all = "snake_case")]
enum Creation {
    Separate {
        load_stage: String,
        load_run: String,
        manual_stage: String,
        manual_run: String,
    },
    Paired {
        stage: String,
        run: String,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Cortex {
    before: String,
    check: String,
    position: u8,
    via: u8,
    installation: Installation,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, tag = "mode", rename_all = "snake_case")]
enum Installation {
    Separate { phases: String, finish_root: String },
    Combined { run: String },
}

struct Root(PathBuf);

impl Root {
    fn open(file: &Path) -> Result<(Self, Index)> {
        ensure!(
            file.symlink_metadata()?.is_file(),
            "expected a private rig evidence index"
        );
        let index: Index = serde_json::from_slice(&crate::read(file)?)?;
        ensure!(
            index.format == "rigzen.rig-evidence" && index.version == 1,
            "unsupported rig evidence index"
        );
        Ok((
            Self(
                file.canonicalize()?
                    .parent()
                    .context("missing evidence parent")?
                    .to_owned(),
            ),
            index,
        ))
    }
    fn folder(&self, name: &str) -> Result<PathBuf> {
        let mut path = self.0.clone();
        for part in name.split('/') {
            ensure!(
                !part.is_empty()
                    && !matches!(part, "." | "..")
                    && !part.ends_with([' ', '.'])
                    && !part.contains(['\\', ':'])
                    && !part.chars().any(char::is_control),
                "expected a child folder using forward slashes"
            );
            path.push(part);
            ensure!(
                path.symlink_metadata()?.is_dir() && path.canonicalize()?.starts_with(&self.0),
                "rig evidence folder is missing, linked or outside its root"
            );
        }
        Ok(path)
    }
}

struct Imports {
    checked: PairReceipt,
    initial: Playlist,
    saved: PathBuf,
    load: PathBuf,
    manual: PathBuf,
}

impl Pedal {
    fn verify(self, root: &Root, installer: &Installer, slots: [u8; 2]) -> Result<Imports> {
        let initial = playlist_capture(&root.folder(&self.playlist)?)?;
        let policy = Policy {
            allowed: slots.into(),
            init_sha256: Some(self.init_sha256),
        };
        let (input, runs, record) = match self.creation {
            Creation::Separate {
                load_stage,
                load_run,
                manual_stage,
                manual_run,
            } => {
                let stages = [
                    read_slots(&root.folder(&load_stage)?, &slots[..1])?,
                    read_slots(&root.folder(&manual_stage)?, &slots[1..])?,
                ];
                (
                    PairInput::Historical(stages),
                    [root.folder(&load_run)?, root.folder(&manual_run)?],
                    None,
                )
            }
            Creation::Paired { stage, run } => {
                let folder = root.folder(&run)?;
                let prior = archive::member(&folder, "pair.json")?;
                let stages = read_slots(&root.folder(&stage)?, &slots)?;
                (
                    PairInput::Joint(stages),
                    slots.map(|s| folder.join(format!("slot-{s:02}"))),
                    Some(prior),
                )
            }
        };
        let pair = installer.h90_pair(&initial, &policy, input)?;
        if let Some(record) = record {
            ensure!(
                record == serde_json::to_vec_pretty(pair.review())?,
                "H90 pair review changed"
            );
        }
        let load = root.folder(&self.load_working)?;
        let manual = root.folder(&self.manual_working)?;
        let checked = pair
            .verify(|slot| h90_pair::observation(&runs[usize::from(slot == slots[1])]))?
            .with_recalls(&playlist_capture(&load)?, &playlist_capture(&manual)?)?;
        Ok(Imports {
            initial,
            checked,
            saved: runs[1].join("after"),
            load,
            manual,
        })
    }
}

pub(crate) struct Verified {
    pub(crate) anchor: ManualAnchor,
    report: Value,
}

impl Inputs {
    /// Rebuild the original source and verify the independent observations.
    /// A serialized result, including a previous audit, cannot supply the anchor.
    pub(crate) fn deployment_anchor(
        source: PathBuf,
        preset: String,
        evidence: PathBuf,
    ) -> Result<ManualAnchor> {
        let inputs = Self {
            input: Input::paired(source, preset),
            evidence,
        };
        Ok(inputs.verify(None)?.anchor)
    }

    pub(crate) fn check_session(input: Input, evidence: PathBuf) -> Result<Value> {
        Ok(Self { input, evidence }.verify(None)?.report)
    }

    pub(crate) fn verify(self, candidate: Option<&Path>) -> Result<Verified> {
        self.verify_against(candidate, None)
    }

    fn verify_against(
        self,
        candidate: Option<&Path>,
        origin: Option<rigzen_core::source::Session>,
    ) -> Result<Verified> {
        let source = self.input.open()?;
        let lineage = origin
            .as_ref()
            .map(|original| source.trial_origin(original))
            .transpose()?;
        drop(origin);
        let slots = source.h90_pair_order()?;
        let (root, Index { h90, qc, .. }) = Root::open(&self.evidence)?;
        // Rebuild in empty simulated stores before consulting either
        // hardware inventory. The replay never accepts the simulated files.
        let built = source.rehearse(Some(qc.position))?.report;
        ensure!(
            built["simulation"]["complete"] == true,
            "source rehearsal incomplete"
        );
        let programs = h90
            .verify(&root, &source, slots)
            .context("H90 creation and active observations")?;
        let inputs = QcInputs {
            input: self.input,
            before: root.folder(&qc.before)?,
            check: root.folder(&qc.check)?,
            position: qc.position,
            name: None,
            existing_h90: false,
            installed_playlist: Some(programs.saved),
            load_working: Some(programs.load),
            manual_working: Some(programs.manual),
        };
        let (journals, finish) = match qc.installation {
            Installation::Combined { run } => (root.folder(&run)?, None),
            Installation::Separate {
                phases,
                finish_root,
            } => (root.folder(&phases)?, Some(root.folder(&finish_root)?)),
        };
        let earlier = archive::checked(&inputs.check)?.qc()?;
        let start = archive::checked(&journals.join("switch/after"))?.vacant()?;
        let review = source.readiness(Some(&earlier), Some(&programs.initial), Some(&start))?;
        let plan = inputs.plan_from(&source)?;
        plan.check_pair_receipt(&programs.checked)?;
        let file = candidate
            .map(|path| plan.compare_stored_candidate(&crate::read(path)?))
            .transpose()?;
        let location = finish.as_deref().unwrap_or(&journals);
        let recall = if finish.is_some() && location.join("paired").try_exists()? {
            location.join("paired")
        } else {
            location.join("finish")
        };
        let saved = inputs.installed()?;
        let anchor = plan.manual_anchor(
            archive::checked(&recall.join("return/after"))?.qc()?,
            &saved,
            &playlist_capture(&recall.join("h90-return"))?,
        )?;
        let result =
            qc_build::Install::audit_files(inputs, plan, slots[0], qc.via, journals, finish)
                .context("QC installation, preserved directory and paired recall")?;
        ensure!(
            result["build_verified"] == true
                && result["finish"]["round_trip_checked"] == true
                && result["finish"]["qc"]["working_sha256"]
                    == anchor.review()["returned_working_sha256"]
                && result["finish"]["h90"]["returned"] == anchor.review()["returned_h90"]
                && result["review"]["installation_plan_id"] == anchor.review()["qc_plan_id"],
            "QC and H90 observations changed while checking the journals"
        );
        let mut report = assemble(
            &built,
            &review,
            programs.checked.report(),
            &result,
            anchor.review(),
            file,
        )?;
        if let Some(mut proof) = lineage {
            ensure!(
                proof["trial_definition_sha256"] == report["source_sha256"],
                "trial source changed"
            );
            proof["programs"] = source.verify_program_sources(&programs.initial, &saved)?;
            report["origin"] = proof;
            report["verified"]["derived_from_declared_original"] = true.into();
            report["verified"]["h90_files_rebuilt_without_prior_sounds"] = true.into();
        }
        Ok(Verified { anchor, report })
    }
}

fn assemble(
    built: &Value,
    review: &Value,
    pedal: &Value,
    qc: &Value,
    anchor: &Value,
    file: Option<Value>,
) -> Result<Value> {
    ensure!(
        built["source_sha256"] == review["source_sha256"]
            && built["source_sha256"] == pedal["source_sha256"]
            && built["source_sha256"] == anchor["source_sha256"],
        "different sources in rig evidence"
    );
    let preset = review["presets"]
        .as_object()
        .and_then(|m| m.values().next())
        .context("missing QC source")?;
    let mut existing = Vec::new();
    if preset["working_comparison"]["settings_match"] == true {
        existing.push(json!({"device":"qc","match":preset["working_comparison"]}));
    }
    for (slot, item) in review["programs"]
        .as_object()
        .context("missing H90 sources")?
    {
        for known in item["saved_comparison"]["settings_matches"]
            .as_array()
            .context("missing H90 comparison")?
        {
            existing.push(json!({"device":"h90","requested_slot":slot,"match":known}));
        }
    }
    let mut gaps = vec![
        "clean_checkout_provenance_unverified",
        "independent_qc_stored_file_unverified",
        "manual_pairing_unobserved",
        "physical_selection_cause_unverified",
    ];
    gaps.push(if existing.is_empty() {
        "device_wide_absence_unproven"
    } else {
        "prior_matching_settings_observed"
    });
    if review["summary"]["presets_with_creation_blockers"] != 0 {
        gaps.push("creation_blockers");
    }
    Ok(
        json!({"format":"rigzen.rig-audit","version":1,"offline_only":true,
            "source_sha256":built["source_sha256"],"collection_selection":built["collection_selection"],
            "source_rehearsal":{"id":built["rehearsal_id"],"empty_stores":built["simulation"],"outputs":built["files"]},
            "readiness":review,"h90":pedal,"qc":qc,"prior_matches":existing,
            "stored_qc_candidate":file,"manual_review":anchor,"manual_observations":null,
            "verified":{"source_rebuilt_in_memory":true,"ordered_h90_creations":true,
                "both_h90_active_observations":true,"unrelated_h90_programs":pedal["saved"]["other_slots_unchanged"],
                "qc_working_requests":qc["working_requests_verified"],
                "source_settings_after_qc_recall":qc["finish"]["qc"]["working_settings_match"],
                "unrelated_qc_records":qc["finish"]["qc"]["preservation"]["unrelated_records_unchanged"],
                "observed_return_program":qc["finish"]["h90"]["returned"]["slot"],
                "manual_endpoints_checked":false},
            "limitations":gaps,"physical_midi_delivery_proven":false,"device_write_allowed":false,
            "independent_saved_qc_bytes_verified":false,"hardware_acceptance_passed":false,"audio_verified":false
        }),
    )
}

impl Audit {
    pub(crate) fn run(self) -> Result<Value> {
        let original = self
            .origin
            .zip(self.origin_preset)
            .map(|(path, key)| crate::source::Selection::original(path, key))
            .transpose()?;
        let Verified { anchor, mut report } = self
            .files
            .verify_against(self.saved_qc.as_deref(), original)?;
        if let Some(dir) = self.manual {
            report["manual_observations"] = observe::check_manual(anchor, &dir, false)?;
            report["verified"]["manual_endpoints_checked"] = true.into();
            report["limitations"]
                .as_array_mut()
                .context("missing limitations")?
                .retain(|v| v != "manual_pairing_unobserved");
        }
        report["audit_id"] = digest(&serde_json::to_vec(&report)?).into();
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn evidence_is_a_strict_local_index_without_writes_or_extra_inputs() -> Result<()> {
        use clap::Parser;
        let base = [
            "rigzen",
            "rig-audit",
            "collection.json",
            "--preset",
            "sample",
            "--evidence",
            "run.json",
        ];
        assert!(crate::Cli::try_parse_from(base).is_ok());
        for option in ["--origin", "--origin-preset"] {
            assert!(
                crate::Cli::try_parse_from(base.into_iter().chain([option, "original"])).is_err()
            );
        }
        assert!(
            crate::Cli::try_parse_from(base.into_iter().chain([
                "--origin",
                "original.json",
                "--origin-preset",
                "example"
            ]))
            .is_ok()
        );
        for arg in ["--execute", "--muted", "--install-id", "--out", "--command"] {
            assert!(crate::Cli::try_parse_from(base.into_iter().chain([arg])).is_err());
        }
        let root = Root(std::env::current_dir()?.canonicalize()?);
        for path in ["", "..", "/x", "./x", "C:/x", "a\\b", "abc:stream", ".. /a"] {
            assert!(root.folder(path).is_err());
        }
        assert!(
            serde_json::from_value::<Installation>(json!({"mode":"combined","run":"x","extra":1}))
                .is_err()
        );
        assert!(
            serde_json::from_str::<Installation>(r#"{"mode":"combined","run":"one","run":"two"}"#)
                .is_err()
        );
        Ok(())
    }
}
