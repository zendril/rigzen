//! Structural evidence has no usable partial prefix. Recreate every
//! packet, replay every transition and require the final blank receipt.
use super::*;

/// Only this module can attest to a complete, independently replayed run.
pub(in crate::qc) struct Completion<'a>(&'a str, &'a str, StructuralTest);

impl<'a> Completion<'a> {
    pub(in crate::qc) fn binding(self) -> (&'a str, &'a str, StructuralTest) {
        (self.0, self.1, self.2)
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
    let plan = VerificationPlan::structure(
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
    ))
}
