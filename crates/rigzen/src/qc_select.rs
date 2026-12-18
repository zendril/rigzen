//! Standalone CLI only. Preview and archive verification never open USB.
use crate::{archive, live};
use anyhow::{Context, Result, ensure};
use clap::Args;
use std::path::PathBuf;

#[derive(Args)]
pub struct Select {
    /// First verified QC --target archive on the clean source.
    #[arg(long)]
    before: PathBuf,
    /// Later target archive of the identical clean source.
    #[arg(long)]
    check: PathBuf,
    /// Start on a clean empty position. Both reads need --target --vacant-position.
    #[arg(long)]
    from_vacant: bool,
    /// Zero-based position in the current local setlist.
    #[arg(long)]
    position: u8,
    /// Require an unmarked destination. This does not create a preset.
    #[arg(
        long,
        conflicts_with = "expect_name",
        required_unless_present = "expect_name"
    )]
    vacant: bool,
    /// Require an occupied local destination with this exact name.
    #[arg(long)]
    expect_name: Option<String>,
    /// Send one switch. Loading a preset can trigger its on-load MIDI.
    #[arg(long,requires_all=["out","selection_id"],conflicts_with="verify")]
    execute: bool,
    /// Confirm muted monitoring. Required for --from-vacant --execute.
    #[arg(long, requires_all = ["from_vacant", "execute"])]
    muted: bool,
    /// Complete reviewed selection ID.
    #[arg(long)]
    selection_id: Option<String>,
    /// New private folder for a verified backup, intent and working readback.
    #[arg(long, requires = "execute")]
    out: Option<PathBuf>,
    /// Recheck a run folder offline, without contacting a device.
    #[arg(long, requires = "selection_id")]
    verify: Option<PathBuf>,
}

#[derive(Args)]
pub struct Discard {
    /// Archived unnamed trial whose exact working settings may be lost.
    #[arg(long)]
    trial: PathBuf,
    /// Later QC vacant-position read confirming the identical trial.
    #[arg(long)]
    check: PathBuf,
    /// Zero-based position of a named local preset in the same setlist.
    #[arg(long)]
    position: u8,
    /// Expected title, including case and spaces.
    #[arg(long)]
    expect_name: String,
    /// Lose the reviewed trial and load the named preset including on-load MIDI.
    #[arg(long,requires_all=["out","discard_id","muted"],conflicts_with="verify")]
    execute: bool,
    /// Confirm muted monitoring for the switch.
    #[arg(long, requires = "execute")]
    muted: bool,
    /// Full ID from the discard preview.
    #[arg(long)]
    discard_id: Option<String>,
    /// New folder for the backup, intent and readback.
    #[arg(long, requires = "execute")]
    out: Option<PathBuf>,
    /// Compare archived observations offline.
    #[arg(long, requires = "discard_id")]
    verify: Option<PathBuf>,
}

impl Discard {
    pub fn run(self) -> Result<()> {
        let trial = archive::checked(&self.trial)?.vacant()?;
        let check = archive::checked(&self.check)?.vacant()?;
        let plan = trial.plan_discard(check, self.position, &self.expect_name)?;
        if !self.execute && self.verify.is_none() {
            ensure!(
                self.discard_id.is_none(),
                "use --discard-id with --execute or --verify"
            );
            println!("{}", serde_json::to_string_pretty(&plan)?);
            return Ok(());
        }
        let permit = plan.authorize(self.discard_id.as_deref().context("missing discard ID")?)?;
        let result = if let Some(folder) = self.verify {
            ensure!(
                archive::member(&folder, "discard.json")? == permit.record()?
                    && archive::member(&folder, "intent.json")? == crate::DELIVERY_INTENT,
                "discard review or intent mismatch"
            );
            permit.verify(
                &archive::checked(&folder.join("before"))?.vacant()?,
                &archive::checked(&folder.join("after"))?.qc()?,
            )?
        } else {
            ensure!(self.execute && self.muted, "missing discard authorization");
            live::discard(permit, self.out.as_deref().context("missing run folder")?)?
        };
        println!("{}", serde_json::to_string_pretty(&result)?);
        Ok(())
    }
}

impl Select {
    fn select_from_vacant(self) -> Result<()> {
        ensure!(
            !self.execute || self.muted,
            "--from-vacant --execute requires --muted"
        );
        let source = archive::checked(&self.before)?.vacant()?;
        let check = archive::checked(&self.check)?.vacant()?;
        let plan = source.plan_selection(check, self.position, self.expect_name.as_deref())?;
        if !self.execute && self.verify.is_none() {
            ensure!(
                self.selection_id.is_none(),
                "use --selection-id only for execution or offline verification"
            );
            println!("{}", serde_json::to_string_pretty(&plan)?);
            return Ok(());
        }
        let permit = plan.authorize(
            self.selection_id
                .as_deref()
                .context("missing selection ID")?,
        )?;
        let result = if let Some(folder) = self.verify {
            ensure!(
                archive::member(&folder, "selection.json")? == permit.record()?
                    && archive::member(&folder, "intent.json")? == crate::DELIVERY_INTENT,
                "vacant selection review or intent mismatch"
            );
            let before = archive::checked(&folder.join("before"))?.vacant()?;
            let after = archive::checked(&folder.join("after"))?;
            if permit.vacant() {
                permit.verify_vacant(&before, &after.vacant()?)?
            } else {
                permit.verify_named(&before, &after.qc()?)?
            }
        } else {
            ensure!(self.execute, "missing execution flag");
            live::select_from_vacant(
                permit,
                self.out.as_deref().context("missing run directory")?,
            )?
        };
        println!("{}", serde_json::to_string_pretty(&result)?);
        Ok(())
    }

    pub fn run(self) -> Result<()> {
        ensure!(
            self.vacant != self.expect_name.is_some(),
            "specify exactly one target kind"
        );
        if self.from_vacant {
            return self.select_from_vacant();
        }
        let source = archive::checked(&self.before)?.qc()?;
        let check = archive::checked(&self.check)?.qc()?;
        let plan = source.plan_selection(check, self.position, self.expect_name.as_deref())?;
        if !self.execute && self.verify.is_none() {
            ensure!(
                self.selection_id.is_none(),
                "use --selection-id only for execution or offline verification"
            );
            println!("{}", serde_json::to_string_pretty(&plan)?);
            return Ok(());
        }
        let permit = plan.authorize(
            self.selection_id
                .as_deref()
                .context("missing selection ID")?,
        )?;
        let result = if let Some(folder) = self.verify {
            ensure!(
                archive::member(&folder, "selection.json")? == permit.record()?,
                "selection review differs from this run"
            );
            let before = archive::checked(&folder.join("before"))?.qc()?;
            let after = archive::checked(&folder.join("after"))?;
            if permit.vacant() {
                permit.verify_vacant(&before, &after.vacant()?)?
            } else {
                permit.verify_named(&before, &after.qc()?)?
            }
        } else {
            ensure!(self.execute, "missing execution flag");
            live::select(
                permit,
                self.out.as_deref().context("missing run directory")?,
            )?
        };
        println!("{}", serde_json::to_string_pretty(&result)?);
        Ok(())
    }
}
