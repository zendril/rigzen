//! A private, self-checking installation session. It can be prepared and
//! reopened offline. Every executable operation is derived again from the
//! supplied source, verified archives and the exact two staged candidates.
mod run;
pub(crate) use run::{recorded_library, recorded_recall, recorded_trial};
mod status;

use crate::{
    archive::{self, Checked},
    source::install::{Input, QcInputs, read_slots, write_stage},
};
use anyhow::{Context, Result, ensure};
use clap::Args;
use rigzen_core::{
    h90::install::{Policy, Staged},
    source::{Installer, RigPlan, RigTargets},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[derive(Args)]
pub(crate) struct Prepare {
    #[command(flatten)]
    input: Input,
    /// First clean, device-bound QC capture.
    #[arg(long)]
    before: PathBuf,
    /// Later matching QC capture at the same original preset.
    #[arg(long)]
    check: PathBuf,
    /// Zero-based vacant QC destination.
    #[arg(long)]
    position: u8,
    /// Original, occupied zero-based QC position for the return test.
    #[arg(long)]
    via: u8,
    /// H90 target archive including identity, effect list and all saved files.
    #[arg(long)]
    playlist: PathBuf,
    /// Repeat exactly twice, for the two H90 role destinations.
    #[arg(long,required=true,value_parser=clap::value_parser!(u8).range(1..=99))]
    allow_slot: Vec<u8>,
    /// Reviewed INIT SHA-256, or two slot=SHA entries in ascending order separated by a comma.
    #[arg(long)]
    init_sha256: String,
    /// Permit a trial when similar or unresolved sounds exist elsewhere. Never permits overwrite.
    #[arg(long)]
    allow_existing_sounds: bool,
    /// New private folder for the target copies, stage, review and subsequent observations.
    #[arg(long)]
    out: PathBuf,
}

#[derive(Args)]
pub(crate) struct Install {
    #[command(flatten)]
    input: Input,
    /// Private rig-prepare folder.
    #[arg(long)]
    session: PathBuf,
    /// Windows only. Create and check two H90 programs, recall them and install one QC preset.
    #[arg(long,requires_all=["rig_id","muted","confirm_clean","confirm_pc_map"],conflicts_with_all=["verify","status"])]
    execute: bool,
    /// Exact ID from an eligible combined review.
    #[arg(long, requires = "execute")]
    rig_id: Option<String>,
    /// Confirm external monitoring stays muted.
    #[arg(long, requires = "execute")]
    muted: bool,
    /// Confirm both devices are idle, clean and reserved for this operation.
    #[arg(long, requires = "execute")]
    confirm_clean: bool,
    /// Confirm channel 1, PC 0 for H90 program 1, and the reviewed MIDI path.
    #[arg(long, requires = "execute")]
    confirm_pc_map: bool,
    /// Recompute all checks from completed observations without opening either device.
    #[arg(long, conflicts_with = "status")]
    verify: bool,
    /// List recorded journals and missing steps offline. Never resume.
    #[arg(long)]
    status: bool,
    /// Inspect a missing H90 recall readback against a separate recorded rig-survey. Offline only.
    #[arg(long,value_name="SURVEY",conflicts_with_all=["execute","status","verify"])]
    check_recall: Option<PathBuf>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    version: u8,
    position: u8,
    via: u8,
    slots: [u8; 2],
    init_sha256: String,
    allow_existing_sounds: bool,
}

const REQUEST: &str = "request.json";
const REVIEW: &str = "rig-plan.json";
const EVIDENCE: &str = "rig-evidence.json";
const ATTEMPT: &str = "rig-attempt.json";
const STAGE: &str = "h90-stage";
const PAIR: &str = "h90-pair";
const QC: &str = "qc-install";

fn persist(dir: &Path, name: &str, record: &impl Serialize) -> Result<()> {
    let data = serde_json::to_vec_pretty(record)?;
    crate::write_new(&dir.join(name), &data)?;
    ensure!(
        archive::member(dir, name)? == data,
        "session readback changed for {name}"
    );
    Ok(())
}

struct Inventory {
    before: Checked,
    check: Checked,
    playlist: Checked,
}

impl Inventory {
    fn open(before: &Path, check: &Path, playlist: &Path) -> Result<Self> {
        Ok(Self {
            before: archive::checked(before)?,
            check: archive::checked(check)?,
            playlist: archive::checked(playlist)?,
        })
    }
    fn plan(&self, request: &Request, installer: &Installer, stage: Staged) -> Result<RigPlan> {
        let targets = RigTargets {
            selection: self.before.qc()?.plan_selection(
                self.check.qc()?,
                request.position,
                None,
            )?,
            before: self.before.qc()?,
            check: self.check.qc()?,
            position: request.position,
            via: request.via,
            allow_existing_sounds: request.allow_existing_sounds,
        };
        installer.rig_plan(
            targets,
            &self.playlist.installation_playlist()?,
            &request.policy(),
            stage,
        )
    }
}

impl Request {
    fn policy(&self) -> Policy {
        Policy {
            allowed: self.slots.into(),
            init_sha256: Some(self.init_sha256.clone()),
        }
    }
    fn evidence(&self) -> Value {
        json!({"format":"rigzen.rig-evidence","version":1,
            "h90":{"playlist":"h90-before","init_sha256":self.init_sha256,
                "creation":{"mode":"paired","stage":STAGE,"run":PAIR},
                "load_working":"recall-load/after","manual_working":"recall-manual/after"},
            "qc":{"before":"qc-before","check":"qc-check","position":self.position,"via":self.via,
                "installation":{"mode":"combined","run":QC}}
        })
    }

    fn qc_inputs(&self, dir: &Path, input: Input) -> QcInputs {
        QcInputs {
            input,
            before: dir.join("qc-before"),
            check: dir.join("qc-check"),
            position: self.position,
            name: None,
            existing_h90: false,
            installed_playlist: Some(
                dir.join(PAIR)
                    .join(format!("slot-{:02}", self.slots[1]))
                    .join("after"),
            ),
            load_working: Some(dir.join("recall-load/after")),
            manual_working: Some(dir.join("recall-manual/after")),
        }
    }
    fn role(&self, slot: u8) -> Result<&'static str> {
        if slot == self.slots[0] {
            Ok("recall-load")
        } else {
            ensure!(slot == self.slots[1], "unreviewed H90 slot");
            Ok("recall-manual")
        }
    }
}

impl Prepare {
    pub(crate) fn run(self) -> Result<Value> {
        let installer = self.input.open()?;
        let slots = installer.h90_pair_order()?;
        ensure!(
            self.allow_slot.len() == 2 && slots.iter().all(|s| self.allow_slot.contains(s)),
            "allow exactly the two H90 programs specified by this source"
        );
        let request = Request {
            version: 1,
            position: self.position,
            via: self.via,
            slots,
            init_sha256: self.init_sha256,
            allow_existing_sounds: self.allow_existing_sounds,
        };
        let inventory = Inventory::open(&self.before, &self.check, &self.playlist)?;
        let playlist = inventory.playlist.installation_playlist()?;
        let plan = installer.h90_plan(&playlist, &request.policy())?;
        let stage = plan.stage(
            &playlist,
            plan.report()["plan_id"]
                .as_str()
                .context("missing H90 plan ID")?,
        )?;
        let prepared = inventory.plan(
            &request,
            &installer,
            Staged {
                report: stage.report.clone(),
                programs: stage.programs.clone(),
            },
        )?;
        // Generate fresh identities once, only for an exact pair of new INIT
        // destinations. Record the combined review last.
        let dir = &self.out;
        crate::stage::create(dir)?;
        inventory.before.duplicate(&dir.join("qc-before"))?;
        inventory.check.duplicate(&dir.join("qc-check"))?;
        inventory.playlist.duplicate(&dir.join("h90-before"))?;
        write_stage(&dir.join(STAGE), &stage)?;
        persist(dir, REQUEST, &request)?;
        persist(dir, EVIDENCE, &request.evidence())?;
        persist(dir, REVIEW, prepared.review())?;
        let checked = Session::open(dir, &self.input)?;
        ensure!(
            prepared.review() == checked.plan.review(),
            "installation inputs changed during preparation"
        );
        checked.preview()
    }
}

struct Session<'a> {
    root: &'a Path,
    request: Request,
    plan: RigPlan,
}

impl<'a> Session<'a> {
    fn open(root: &'a Path, input: &Input) -> Result<Self> {
        ensure!(
            root.symlink_metadata()?.is_dir(),
            "expected a private installation session directory"
        );
        let bytes = archive::member(root, REQUEST)?;
        let request: Request = serde_json::from_slice(&bytes)?;
        let installer = input.open()?;
        ensure!(
            request.version == 1
                && request.slots == installer.h90_pair_order()?
                && bytes == serde_json::to_vec_pretty(&request)?,
            "installation request changed or unsupported"
        );
        ensure!(
            archive::member(root, EVIDENCE)? == serde_json::to_vec_pretty(&request.evidence())?,
            "unexpected installation evidence paths"
        );
        let inventory = Inventory::open(
            &root.join("qc-before"),
            &root.join("qc-check"),
            &root.join("h90-before"),
        )?;
        let plan = inventory.plan(
            &request,
            &installer,
            read_slots(&root.join(STAGE), &request.slots)?,
        )?;
        ensure!(
            archive::member(root, REVIEW)? == serde_json::to_vec_pretty(plan.review())?,
            "combined review changed. Check the original source, target archives and stage"
        );
        Ok(Self {
            root,
            request,
            plan,
        })
    }

    fn preview(&self) -> Result<Value> {
        let mut data = self.plan.review().clone();
        let attempted = self.root.join(ATTEMPT).try_exists()?;
        data["offline_only"] = true.into();
        data["attempt_record_present"] = attempted.into();
        data["device_write_allowed"] = false.into();
        Ok(data)
    }
}

impl Install {
    pub(crate) fn run(self) -> Result<Value> {
        let session = Session::open(&self.session, &self.input)?;
        if let Some(dir) = self.check_recall {
            return session.inspect_recall(&dir);
        }
        if self.status {
            return session.status();
        }
        if self.execute {
            return session.execute(
                self.input,
                self.rig_id.as_deref().context("missing rig ID")?,
                self.muted,
                self.confirm_clean,
                self.confirm_pc_map,
            );
        }
        if self.verify {
            return session.verify(self.input);
        }
        session.preview()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn preparation_and_audit_have_no_implicit_delivery_mode() {
        let parse = |args: &[&str]| {
            crate::Cli::try_parse_from(
                [
                    "rigzen",
                    "rig-install",
                    "collection.json",
                    "--preset",
                    "example",
                    "--session",
                    "example",
                ]
                .into_iter()
                .chain(args.iter().copied()),
            )
        };
        for mode in [&[][..], &["--status"], &["--verify"]] {
            assert!(parse(mode).is_ok());
        }
        let live = [
            "--execute",
            "--muted",
            "--confirm-clean",
            "--confirm-pc-map",
            "--rig-id",
            "example",
        ];
        assert!(parse(&live).is_ok());
        for i in 0..live.len() {
            let mut absent = live.to_vec();
            absent.remove(i);
            assert!(parse(&absent).is_err());
        }
        for other in [
            "--status",
            "--verify",
            "--allow-existing-sounds",
            "--resume",
            "--force",
        ] {
            let mut args = live.to_vec();
            args.push(other);
            assert!(parse(&args).is_err());
        }
        assert!(parse(&["--verify", "--status"]).is_err());
        assert!(parse(&["--check-recall", "survey"]).is_ok());
        for mode in [
            &live[..],
            &["--verify"],
            &["--status"],
            &["--confirm-clean"],
            &["--resume"],
        ] {
            let mut flags = vec!["--check-recall", "survey"];
            flags.extend_from_slice(mode);
            assert!(parse(&flags).is_err());
        }
    }

    #[test]
    fn evidence_index_uses_the_role_order_even_if_the_manual_slot_is_lower() -> Result<()> {
        let order = Request {
            version: 1,
            position: 7,
            via: 0,
            slots: [17, 1],
            init_sha256: "example".into(),
            allow_existing_sounds: false,
        };
        let data = order.evidence();
        assert_eq!(order.role(17)?, "recall-load");
        assert_eq!(order.role(1)?, "recall-manual");
        assert!(order.role(2).is_err());
        assert_eq!(data["h90"]["manual_working"], "recall-manual/after");
        assert_eq!(data["qc"]["via"], 0);
        assert_eq!(data["qc"]["installation"]["mode"], "combined");
        assert!(
            serde_json::from_value::<Request>(json!({
                "version":1,"position":7,"via":0,"slots":[17,1],"init_sha256":"example",
                "allow_existing_sounds":false,"execute":true
            }))
            .is_err()
        );
        Ok(())
    }
}
