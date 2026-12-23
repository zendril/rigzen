//! Startup-only selection and offline profile tooling. No MCP tool can
//! choose a path, change the active selection, install a file or edit a tone.
use crate::{Command, tone, write_new};
use anyhow::{Context, Result, ensure};
use clap::{Args, Subcommand};
use rigzen_core::device_profile::{self as data, DeviceProfile};
use rigzen_core::inventory::profile::qualification;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

mod assistant;
mod deployment;
pub(crate) use deployment::member as deployment_member;
mod recovery;
mod restore;
mod store;

#[derive(Args)]
pub(crate) struct Selection {
    /// Use one full JSON device profile. Repeat for the other device.
    #[arg(
        long,
        global = true,
        value_name = "FILE",
        conflicts_with = "profile_dir"
    )]
    device_profile: Vec<PathBuf>,
    /// Use explicitly installed profiles from this local directory.
    #[arg(long, global = true, value_name = "DIR")]
    profile_dir: Option<PathBuf>,
    /// Rebuild operation evidence for one pending profile from this inventory manifest.
    #[arg(
        long,
        global = true,
        value_name = "MANIFEST",
        requires = "qualification_sha256"
    )]
    qualify_with: Option<PathBuf>,
    /// Approval for the exact offline result of profiles qualify.
    #[arg(long, global = true, value_name = "DIGEST", requires = "qualify_with")]
    qualification_sha256: Option<String>,
}

fn read(path: &Path) -> Result<Vec<u8>> {
    ensure!(
        std::fs::symlink_metadata(path)
            .with_context(|| format!("checking {}", path.display()))?
            .is_file(),
        "expected a regular file for profile review"
    );
    crate::read(path)
}

fn load(path: &Path) -> Result<DeviceProfile> {
    data::parse(&read(path)?).with_context(|| format!("invalid device profile {}", path.display()))
}

impl Selection {
    pub(crate) fn activate(&self, command: &Command) -> Result<()> {
        ensure!(
            self.device_profile.len() <= 2,
            "specify at most one profile for each device"
        );
        let profiles = if let Some(dir) = &self.profile_dir {
            store::load(dir)?
        } else {
            self.device_profile
                .iter()
                .map(|path| load(path))
                .collect::<Result<_>>()?
        };
        data::activate(profiles)?;
        if let Some(path) = self.qualify_with.as_ref() {
            let status = data::status()?;
            let mut pending = status["profiles"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|p| p["requires_offline"] == true);
            let device = pending
                .next()
                .and_then(|p| p["device"].as_str())
                .context("no pending device profile")?;
            ensure!(
                pending.next().is_none(),
                "qualify one pending device profile at a time"
            );
            let digest = self
                .qualification_sha256
                .as_deref()
                .context("missing profile qualification approval")?;
            qualification::activate(&crate::inventory::from_manifest(path)?, device, digest)?;
        }
        // No session recording, inventory claims, or approval previews from
        // changed declarations. Guard the transport boundary independently.
        let offline = match command {
            Command::Profiles(_)
            | Command::Sound(_)
            | Command::Models { .. }
            | Command::Inspect(_)
            | Command::Summary(_)
            | Command::Diff { .. }
            | Command::Mcp(_)
            | Command::McpConfig { .. } => true,
            Command::Source(action) => matches!(
                **action,
                crate::source::Action::Mcp { .. } | crate::source::Action::McpConfig { .. }
            ),
            Command::Tone(action) => matches!(
                **action,
                tone::Action::Models { .. }
                    | tone::Action::H90Draft { .. }
                    | tone::Action::H90Regression { .. }
                    | tone::Action::Example { .. }
                    | tone::Action::Check { .. }
                    | tone::Action::Adjust(_)
                    | tone::Action::Mcp { device: false, .. }
            ),
            Command::QcCatalog(crate::qc_catalog::Action::Regression { .. }) => true,
            _ => false,
        };
        if !offline {
            data::require_live()?;
        }
        Ok(())
    }

    pub(crate) fn config_args(self) -> Result<Vec<String>> {
        let mut args = Vec::new();
        for (flag, path) in self
            .device_profile
            .into_iter()
            .map(|p| ("--device-profile", p))
            .chain(self.profile_dir.map(|p| ("--profile-dir", p)))
            .chain(self.qualify_with.map(|p| ("--qualify-with", p)))
        {
            args.push(flag.to_owned());
            args.push(
                std::path::absolute(path)?
                    .to_str()
                    .context("MCP profile paths must be UTF-8")?
                    .to_owned(),
            );
        }
        if let Some(digest) = self.qualification_sha256 {
            args.extend(["--qualification-sha256".into(), digest]);
        }
        Ok(args)
    }
}

/// Pending targets are usable for analysis only. The startup loader, local
/// store and validation command require a plain, complete profile instead.
fn target(path: &Path) -> Result<DeviceProfile> {
    let bytes = read(path)?;
    let value = data::strict_json(&bytes)?;
    if value["format"] == "rigzen.device-profile-candidate" {
        data::compare::candidate_profile(&value)
    } else {
        data::parse(&bytes)
    }
}

#[derive(Args)]
struct Captures {
    /// QC catalog or H90 discovery JSON corresponding to the source profile.
    #[arg(long, requires = "after")]
    before: Option<PathBuf>,
    /// Matching observation from the proposed firmware.
    #[arg(long, requires = "before")]
    after: Option<PathBuf>,
}

impl Captures {
    fn attach(self, mut result: Value, from: &DeviceProfile, to: &DeviceProfile) -> Result<Value> {
        if let Some((a, b)) = self.before.zip(self.after) {
            result["observations"] = data::compare::observations(from, to, &read(&a)?, &read(&b)?)?;
        }
        Ok(result)
    }
}

struct Plan {
    report: rigzen_core::inventory::Inventory,
    from: DeviceProfile,
    to: Option<DeviceProfile>,
}

impl Plan {
    fn page(&self, filter: Option<&crate::inventory::Filter>) -> Result<Value> {
        rigzen_core::inventory::profile::plan(
            &self.report,
            &self.from,
            self.to.as_ref(),
            filter.map(crate::inventory::Filter::options),
        )
    }
}

#[derive(Args)]
pub(crate) struct Inputs {
    /// Write JSON to a new file and print its identity.
    #[arg(long, global = true, conflicts_with = "mcp")]
    out: Option<PathBuf>,
    /// Serve the same fixed result read-only over stdio.
    #[arg(long, global = true)]
    mcp: bool,
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Show the effective QC and H90 profile identities and runtime restrictions.
    Status,
    /// Print the envelope JSON Schema for qc or h90.
    Schema { device: String },
    /// Export an entire embedded profile, or the current selection with --active.
    Export {
        device: String,
        #[arg(long)]
        active: bool,
    },
    /// Check a full file, including typed tables, references and firmware.
    Validate { file: PathBuf },
    /// Install a checked local profile using an independently obtained content digest.
    Install {
        file: PathBuf,
        #[arg(long)]
        store: PathBuf,
        #[arg(long)]
        expect_sha256: String,
    },
    /// Revert the named device to the preceding selection, checking its current identity.
    Rollback {
        device: String,
        #[arg(long)]
        store: PathBuf,
        #[arg(long)]
        current_sha256: String,
    },
    /// Verify and list active and previous revisions in a local store.
    History {
        #[arg(long)]
        store: PathBuf,
    },
    /// Compare two complete profiles. --to also accepts a pending candidate.
    Diff {
        #[arg(long)]
        from: PathBuf,
        #[arg(long)]
        to: PathBuf,
        #[command(flatten)]
        captures: Captures,
    },
    /// Generate an offline review candidate. Copied declarations are unverified.
    Candidate {
        #[arg(long)]
        from: PathBuf,
        #[arg(long)]
        firmware: String,
        /// Complete target profile or JSON object of full replacement sections.
        #[arg(long)]
        replacement: Option<PathBuf>,
        #[command(flatten)]
        captures: Captures,
    },
    /// Plan verification from replayed evidence. Never opens the devices.
    Tests {
        device: String,
        /// Same private input manifest as inventory. A report is never proof.
        #[arg(long)]
        manifest: Option<PathBuf>,
        /// Check what must be reverified for a different profile or pending candidate.
        #[arg(long)]
        to: Option<PathBuf>,
        /// Export every case instead of one 40-row page.
        #[arg(long, conflicts_with = "mcp")]
        all: bool,
        #[command(flatten)]
        filter: crate::inventory::Filter,
    },
    /// Recheck a selected profile's additional operations against original local evidence.
    Qualify {
        device: String,
        #[arg(long)]
        manifest: PathBuf,
        /// Request qualified QC copy edits or exact H90 measured display input.
        #[arg(long, requires = "out", conflicts_with = "mcp")]
        propose: bool,
    },
    /// Check the dependencies of a sound or collection and propose offline migrations.
    Recovery(Box<recovery::Inputs>),
    /// Show configuration capabilities or review a layout and its manual requirements.
    Coverage(Box<deployment::Coverage>),
    /// Exercise an entire deployment against empty and replacement simulators offline.
    Acceptance(Box<deployment::Acceptance>),
    /// Compare a versioned rig layout with archived targets or a simulation offline.
    Deployment(Box<deployment::Inputs>),
    /// Rehearse recovery using private simulated receivers and a durable journal.
    Restore(Box<restore::Inputs>),
    /// Revalidate a tone across two pinned profiles. Defaults to preview only.
    Migrate {
        #[arg(long)]
        from: PathBuf,
        #[arg(long)]
        to: PathBuf,
        #[arg(long)]
        tone: PathBuf,
        #[arg(long)]
        mapping: Option<PathBuf>,
        #[arg(long, requires = "to_catalog")]
        from_catalog: Option<PathBuf>,
        #[arg(long, requires = "from_catalog")]
        to_catalog: Option<PathBuf>,
        /// Create a new YAML file only after approving the exact preview.
        #[arg(long,requires="approve", conflicts_with_all=["out","mcp"])]
        write_yaml: Option<PathBuf>,
        #[arg(long, requires = "write_yaml")]
        approve: Option<String>,
    },
}

impl Inputs {
    pub(crate) fn run(self) -> Result<()> {
        let report = match self.action {
            Action::Recovery(inputs) => inputs.review()?,
            Action::Coverage(inputs) => inputs.review()?,
            Action::Acceptance(inputs) => inputs.review()?,
            Action::Deployment(inputs) => inputs.review()?,
            Action::Restore(inputs) => inputs.run()?,
            Action::Diff { from, to, captures } => {
                let (from, to) = (load(&from)?, target(&to)?);
                captures.attach(data::compare::diff(&from, &to)?, &from, &to)?
            }
            Action::Candidate {
                from,
                firmware,
                replacement,
                captures,
            } => {
                let from = load(&from)?;
                let sections = replacement
                    .map(|path| data::strict_json(&read(&path)?))
                    .transpose()?;
                let result = data::compare::candidate(&from, &firmware, sections.as_ref())?;
                let to = data::compare::candidate_profile(&result)?;
                captures.attach(result, &from, &to)?
            }
            Action::Tests {
                device,
                manifest,
                to,
                all,
                filter,
            } => {
                data::require_live()?;
                ensure!(!all || !filter.requested(), "choose filters or --all");
                let from = data::current(&device)?;
                let to = to.as_deref().map(target).transpose()?;
                let report = match manifest {
                    Some(path) => crate::inventory::from_manifest(&path)?,
                    None => rigzen_core::inventory::Builder::new(None)?.finish()?,
                };
                let inputs = Plan { from, to, report };
                let page = inputs.page((!all).then_some(&filter))?;
                if self.mcp {
                    return assistant::serve(page, Some(inputs));
                }
                page
            }
            Action::Qualify {
                device,
                manifest,
                propose,
            } => {
                let inputs = crate::inventory::from_manifest(&manifest)?;
                if propose {
                    ensure!(self.out.is_some() && !self.mcp, "use --propose with --out");
                    serde_json::to_value(qualification::propose_for(&inputs, &device)?)?
                } else {
                    qualification::review(&inputs, &device)?
                }
            }
            Action::Status => data::status()?,
            Action::Install {
                file,
                store,
                expect_sha256,
            } => {
                ensure!(
                    !self.mcp && self.out.is_none(),
                    "install is a local action and prints its own receipt"
                );
                store::install(&store, &read(&file)?, &expect_sha256)?
            }
            Action::Rollback {
                device,
                store,
                current_sha256,
            } => {
                ensure!(
                    !self.mcp && self.out.is_none(),
                    "rollback is a local action and prints its own receipt"
                );
                store::rollback(&store, &device, &current_sha256)?
            }
            Action::History { store } => store::history(&store)?,
            Action::Schema { device } => data::schema(&device)?,
            Action::Export { device, active } => {
                let p = if active {
                    data::current(&device)?
                } else {
                    data::embedded(&device)?
                };
                p.validate()?;
                serde_json::to_value(p)?
            }
            Action::Validate { file } => load(&file)?.summary()?,
            Action::Migrate {
                from,
                to,
                tone,
                mapping,
                from_catalog,
                to_catalog,
                write_yaml,
                approve,
            } => {
                let mapping = mapping.as_deref().map(read).transpose()?;
                let catalogs = from_catalog
                    .zip(to_catalog)
                    .map(|(a, b)| -> Result<_> { Ok((read(&a)?, read(&b)?)) })
                    .transpose()?;
                let report = data::migrate::preview(
                    &load(&from)?,
                    &target(&to)?,
                    &read(&tone)?,
                    mapping.as_deref(),
                    catalogs.as_ref().map(|(a, b)| (a.as_slice(), b.as_slice())),
                )?;
                if let Some(path) = write_yaml {
                    let review = report["review_sha256"]
                        .as_str()
                        .context("no migration review")?;
                    ensure!(
                        approve.as_deref() == Some(review),
                        "migration approval mismatch"
                    );
                    write_new(
                        &path,
                        report["yaml"]
                            .as_str()
                            .context("missing checked tone")?
                            .as_bytes(),
                    )?;
                }
                report
            }
        };
        if self.mcp {
            return assistant::serve(report, None);
        }
        if let Some(path) = self.out {
            let bytes = serde_json::to_vec_pretty(&report)?;
            let profile_sha = if report["format"] == "rigzen.device-profile" {
                Some(data::parse(&bytes)?.sha256())
            } else {
                None
            };
            write_new(&path, &bytes)?;
            println!(
                "{}",
                json!({"file_sha256":rigzen_core::digest(&bytes),"profile_sha256":profile_sha,"device_writes":0})
            );
        } else {
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Ok(())
    }
}
