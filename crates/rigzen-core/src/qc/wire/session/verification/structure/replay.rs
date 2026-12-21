//! Structural evidence has no usable partial prefix. Recreate every
//! packet, replay every transition and require the final blank receipt.
use super::*;

/// Only this module can attest to a complete, independently replayed run.
pub(in crate::qc) struct Completion<'a>(&'a str, &'a str, StructuralTest, bool);

impl<'a> Completion<'a> {
    pub(in crate::qc) fn binding(self) -> (&'a str, &'a str, StructuralTest, bool) {
        (self.0, self.1, self.2, self.3)
    }
}

pub(in crate::qc::wire::session::verification) fn replay(
    catalog: &mut crate::qc::Catalog,
    source: VacantGrid,
    preview: &Value,
    journal: &[u8],
    read: impl FnMut(usize) -> Result<Vec<u8>>,
) -> Result<()> {
    let kind = serde_json::from_value(preview["operation"].clone())?;
    let parallel = preview["version"] == 2;
    let make = if parallel {
        VerificationPlan::parallel_structure
    } else {
        VerificationPlan::structure
    };
    let plan = make(
        source,
        serde_json::from_value(preview["alternate"].clone())?,
        kind,
        serde_json::from_value(preview["isolation"].clone())?,
    )?;
    let mut record = strict::Replay::new(&plan, preview, journal, read)?;
    let result = exercise(&plan, |task, position, before, dirty| {
        record.step(task, position, before, dirty)
    })?;
    record.finish(result)?;
    catalog.accept_structure(Completion(
        preview["catalog_sha256"]
            .as_str()
            .context("missing QC declaration digest")?,
        plan.source.device(),
        kind,
        parallel,
    ))
}
