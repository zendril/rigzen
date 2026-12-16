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

impl Select {
    pub fn run(self) -> Result<()> {
        ensure!(
            self.vacant != self.expect_name.is_some(),
            "specify exactly one target kind"
        );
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
