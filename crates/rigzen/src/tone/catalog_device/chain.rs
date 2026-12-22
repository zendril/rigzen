//! Offline only. Observations, when supplied, are read from private archives.
use super::*;

#[derive(clap::Args)]
pub struct Chain {
    /// A complete QC catalog tone.
    file: PathBuf,
    /// Catalog bound to this draft.
    #[arg(long)]
    catalog: PathBuf,
    /// Resolve any capture and IR names against the private inventory.
    #[arg(long)]
    library: Option<PathBuf>,
    /// Include private QC model trials in control and default checks.
    #[arg(long)]
    evidence: Vec<PathBuf>,
    /// One YAML or JSON object with operation (insert, move, remove, replace, collapse or unlink), at, and optional to or block.
    #[arg(long)]
    edit: String,
    /// Print only the requested revised YAML. Never overwrites the source.
    #[arg(long, conflicts_with_all = ["before", "after"])]
    yaml: bool,
    /// Also check this pair of existing QC working-grid observations offline.
    #[arg(long, requires = "after")]
    before: Option<PathBuf>,
    #[arg(long, requires = "before")]
    after: Option<PathBuf>,
}

impl Chain {
    pub(in crate::tone) fn run(self) -> Result<()> {
        let catalog = snapshot(Some(&self.catalog), self.library.as_deref())?
            .context("missing QC chain catalog")?;
        let catalog = crate::qc_catalog::with_evidence(catalog, self.evidence)?;
        let draft = Draft::parse(&read(&self.file)?, &catalog)?;
        let edit = Draft::parse_chain_edit(self.edit.as_bytes())?;
        let report = match (self.before, self.after) {
            (Some(before), Some(after)) => {
                draft.analyze_chain(&catalog, &edit, &vacant(&before)?, &vacant(&after)?)?
            }
            (None, None) => draft.chain(&catalog, &edit)?,
            _ => anyhow::bail!("supply both QC working-grid observations"),
        };
        if self.yaml {
            print!("{}", text_key(&report, "yaml")?);
        } else {
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Ok(())
    }
}
