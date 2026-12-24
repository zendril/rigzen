//! Paths, device choice, isolation declarations and the one key are operator
//! inputs. Neither request arguments nor library contents can supply them.
use super::*;
use anyhow::Context;
use rigzen_core::sound::session::{Key, live::Binding};

#[derive(clap::Args)]
pub(super) struct Options {
    /// Permit working edits for this one existing library key.
    #[arg(long, requires = "device")]
    live_key: Option<String>,
    /// Attach one verified session on Windows. No hardware access at startup.
    #[arg(long, requires_all=["live_key","muted","live_target","allow_edits"], conflicts_with="allow_routing")]
    device: bool,
    /// Enable separately reviewed working edits, never device saves.
    #[arg(long, requires = "device")]
    allow_edits: bool,
    /// Confirm monitoring is isolated for all live operations.
    #[arg(long, requires = "device")]
    muted: bool,
    /// Existing applied QC session, including a supported reopened catalog visit.
    #[arg(long, group="live_target", requires_all=["device","approve"])]
    qc_session: Option<PathBuf>,
    /// Exact reviewed QC start_id for this one working session.
    #[arg(long, requires = "qc_session")]
    approve: Option<String>,
    /// Original private QC catalog for a catalog session.
    #[arg(long, requires = "qc_session")]
    catalog: Option<PathBuf>,
    /// Same QC asset inventory as the catalog session.
    #[arg(long, requires = "catalog")]
    qc_library: Option<PathBuf>,
    /// Original QC catalog evidence. Repeat in the same order.
    #[arg(long, requires = "catalog")]
    evidence: Vec<PathBuf>,
    /// Confirm both QC XLR outputs are physically disconnected.
    #[arg(long, requires = "catalog")]
    xlr_disconnected: bool,
    /// Confirm connected QC headphones cannot play.
    #[arg(long, requires = "catalog")]
    headphones_off: bool,
    /// Matching outward H90 selection journal.
    #[arg(long, group="live_target", requires_all=["device","h90_source","h90_library","out"])]
    h90_selection: Option<PathBuf>,
    /// Original pinned H90 draft or matching live tone.
    #[arg(long, requires = "h90_selection")]
    h90_source: Option<PathBuf>,
    /// Verified H90 native reference library for this selection.
    #[arg(long, requires = "h90_selection")]
    h90_library: Option<PathBuf>,
    /// Verified H90 history, including observations. Repeat earliest first.
    #[arg(long, requires = "h90_selection")]
    history: Vec<PathBuf>,
    /// New private folder for the H90 observation and edit journal.
    #[arg(long, requires = "h90_selection")]
    out: Option<PathBuf>,
}

impl Options {
    pub(super) fn attach(self, session: Conversation, ttl: u64) -> Result<Conversation> {
        if !self.device {
            return Ok(session);
        }
        ensure!(
            self.allow_edits && self.muted && cfg!(windows) && ttl <= 3600,
            "live editing requires isolated monitoring on Windows and a lifetime of at most one hour"
        );
        let key = self.live_key.context("missing authorized key")?;
        Key::parse(&key)?;
        let (binding, editor) = match (self.qc_session, self.h90_selection) {
            (Some(dir), None) => crate::tone::sound::attach(
                dir,
                self.approve.context("missing QC start_id")?,
                self.catalog.as_deref(),
                self.qc_library.as_deref(),
                self.evidence,
                rigzen_core::qc::sweep::Isolation {
                    xlr_disconnected: self.xlr_disconnected,
                    headphones_off: self.headphones_off,
                    h90_slot: None,
                },
            )?,
            (None, Some(selection)) => (
                Binding::H90,
                crate::h90_live::attach_sound(
                    self.h90_source
                        .as_deref()
                        .context("missing pinned H90 draft")?,
                    self.h90_library
                        .as_deref()
                        .context("missing native H90 library")?,
                    &selection,
                    &self.history,
                    self.out.context("missing H90 journal")?,
                )?,
            ),
            _ => anyhow::bail!("attach exactly one QC or H90 session"),
        };
        session.attach(&key, binding, editor)
    }
}

#[cfg(test)]
mod tests {
    use crate::Cli;
    use clap::Parser;

    #[test]
    fn sound_startup_requires_a_single_operator_scope() {
        let parse = |options: &[&str]| {
            Cli::try_parse_from(
                ["rigzen", "sound", "--library", "sounds"]
                    .into_iter()
                    .chain(options.iter().copied()),
            )
        };
        let qc = ["--qc-session", "session", "--approve", "start"];
        let h90 = [
            "--h90-selection",
            "selection",
            "--h90-source",
            "source",
            "--h90-library",
            "library",
            "--out",
            "journal",
        ];
        let common = [
            "--live-key",
            "clean",
            "--device",
            "--muted",
            "--allow-edits",
        ];
        assert!(parse(&[]).is_ok());
        assert!(parse(&common).is_err());
        for device in [qc.as_slice(), h90.as_slice()] {
            let args = [common.as_slice(), device].concat();
            assert!(parse(&args).is_ok());
            for flag in ["--device", "--muted", "--allow-edits"] {
                let partial = args
                    .iter()
                    .copied()
                    .filter(|s| *s != flag)
                    .collect::<Vec<_>>();
                assert!(parse(&partial).is_err());
            }
            assert!(parse(&args[2..]).is_err());
            assert!(parse(&args[..args.len() - 2]).is_err());
            assert!(parse(&[args.as_slice(), &["--allow-routing"]].concat()).is_err());
        }
        assert!(parse(&[common.as_slice(), &qc, &h90].concat()).is_err());
        assert!(parse(&[common.as_slice(), &qc, &["--out", "journal"]].concat()).is_err());
    }
}
