//! Live adoption only observes the already-selected position. Archived
//! reads can be checked offline, but cannot create an editing session.
use super::*;
use rigzen_core::tone::catalog_session::Reopened;

#[derive(Args)]
pub struct Adopt {
    /// Catalog from the same full-size QC.
    #[arg(long)]
    catalog: PathBuf,
    /// Matching private QC asset inventory for capture or IR blocks.
    #[arg(long)]
    library: Option<PathBuf>,
    /// Private checked model trials. Repeat for multiple runs.
    #[arg(long)]
    evidence: Vec<PathBuf>,
    /// Expected zero-based position. Never selects a preset.
    #[arg(long)]
    position: u8,
    /// First independent, checked named-grid observation for offline inspection.
    #[arg(long, required_unless_present = "device", conflicts_with_all = ["device","session","xlr_disconnected","headphones_off"])]
    before: Option<PathBuf>,
    /// Second, later named-grid observation for offline inspection.
    #[arg(long, required_unless_present = "device", conflicts_with_all = ["device","session","xlr_disconnected","headphones_off"])]
    check: Option<PathBuf>,
    /// Offline only. Check the preserved load against a full private H90 target.
    #[arg(long,requires_all=["before","check"],conflicts_with="device")]
    paired_h90: Option<PathBuf>,
    /// Verify the current clean selection on Scene A twice, without QC writes.
    #[arg(long, requires = "session")]
    device: bool,
    /// New private editing session. Keep the original tone.yaml inside intact.
    #[arg(long, requires = "device")]
    session: Option<PathBuf>,
    /// Confirm both QC XLR outputs are physically disconnected.
    #[arg(long, requires = "device")]
    xlr_disconnected: bool,
    /// Confirm connected QC headphones cannot play.
    #[arg(long, requires = "device")]
    headphones_off: bool,
}

impl Adopt {
    pub(in crate::tone) fn run(self) -> Result<Value> {
        let catalog =
            verified_snapshot(Some(&self.catalog), self.library.as_deref(), self.evidence)?
                .context("QC adoption requires a catalog")?;
        let mut result = if self.device {
            let dir = self.session.context("supply a new QC editing session")?;
            let name = dir
                .file_name()
                .and_then(|p| p.to_str())
                .context("invalid QC editing directory")?;
            ensure!(
                !dir.try_exists()? && !reopen::is_child(name),
                "use a new dedicated QC adoption directory"
            );
            let isolation = Monitoring {
                xlr_disconnected: self.xlr_disconnected,
                headphones_off: self.headphones_off,
            }
            .declarations();
            let observe = || reopen::observe(self.position, isolation, &catalog);
            let session = Reopened::adopt(&catalog, self.position, observe()?, observe()?)?;
            reopen::record(&dir, &catalog, session.original(), &session, reopen::ADOPT)?
        } else {
            let first = archive::checked(&self.before.context("missing first QC observation")?)?;
            let second = archive::checked(&self.check.context("missing second QC observation")?)?;
            let h90 = self
                .paired_h90
                .as_deref()
                .map(|dir| archive::checked(dir)?.installation_playlist())
                .transpose()?;
            let mut result = if let Ok(before) = first.created() {
                let session = Reopened::adopt(&catalog, self.position, before, second.created()?)?;
                let mut data = session.status()?;
                if let Some(target) = h90 {
                    data["paired_h90"] = session.inspect_paired_load(target)?;
                }
                data
            } else {
                Reopened::inspect_target_pair(
                    &catalog,
                    self.position,
                    [
                        (&first.qc()?, first.qc_catalog()?),
                        (&second.qc()?, second.qc_catalog()?),
                    ],
                    h90,
                )?
            };
            result["device_access"] = false.into();
            result["device_writes"] = 0.into();
            result["preset_switched"] = false.into();
            result["requires_live_check"] = true.into();
            result
        };
        result["session_created"] = self.device.into();
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    #[derive(Parser)]
    struct Input {
        #[command(flatten)]
        args: Adopt,
    }

    #[test]
    fn requires_checked_pair_or_explicit_live_read_into_new_session() {
        let parse = |args: &str| {
            Input::try_parse_from(
                ["test", "--catalog", "cat", "--position", "7"]
                    .into_iter()
                    .chain(args.split_whitespace()),
            )
        };
        assert!(parse("--before pre --check post").is_ok());
        assert!(parse("--before pre --check post --paired-h90 target").is_ok());
        assert!(parse("--device --session new --paired-h90 target").is_err());
        assert!(parse("--device --session new").is_ok());
        for invalid in [
            "",
            "--before pre",
            "--check post",
            "--session old",
            "--device",
            "--device --session dir --before pre --check post",
            "--before pre --check post --session dir",
            "--before pre --check post --headphones-off",
            "--device --session dir --approve anything",
        ] {
            assert!(parse(invalid).is_err(), "{invalid}");
        }
    }
}
