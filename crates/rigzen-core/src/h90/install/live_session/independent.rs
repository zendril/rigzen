//! Offline inventory of a complete H90 example. A native save probe
//! alone does not establish that the shared editor can rebuild the pair.
use super::*;
use crate::{h90::tone::PortableProgram, source::Adjustment};

impl LiveSession {
    pub(crate) fn inventory_program(&self, library: &Library, report: &mut Value) -> Result<()> {
        let live = LiveTone::parse(&serde_json::to_vec(&self.tone()?["definition"])?)?;
        let (draft, _) = self.reviewed_draft(library, &live)?;
        // Resolution checks the entire program including the YAML round trip.
        // Unsupported layouts are ordinary inventory gaps. Keep the private
        // definition and all detailed diagnostics out of the report.
        let Ok(resolved) = draft.resolved_program() else {
            report["independent_program"] = json!(false);
            return Ok(());
        };
        let original = PortableProgram::parse(&resolved["definition"])?;
        let mut count = 0;
        for side in ["A", "B"] {
            count += resolved["editable_controls"][side]
                .as_object()
                .context("missing independent H90 side")?
                .len();
        }
        report["independent_program"] = json!(true);
        report["independent_controls"] = json!(count);
        for row in report["controls"]
            .as_array_mut()
            .context("missing H90 controls")?
        {
            if row["save_probe"] != "native_roundtrip" || row["address"][1] != 6 {
                continue;
            }
            let target = self
                .targets
                .iter()
                .find(|t| row["address"] == json!(t.address))
                .context("missing independent H90 target")?;
            row["independent_revision"] =
                json!(self.independent_probe(&live, &original, target).is_ok());
        }
        Ok(())
    }

    // Reuse the exact native probe and the shared editor's reverse mapping.
    // A similarly named knob, a different address, or a rounded no-op cannot pass.
    fn independent_probe(
        &self,
        live: &LiveTone,
        original: &PortableProgram,
        target: &Target,
    ) -> Result<()> {
        let value = target.probe().context("missing H90 probe")?;
        let desired = original.revised(&[Adjustment {
            at: target.side.to_string(),
            control: target
                .draft_control
                .context("missing H90 file control")?
                .to_owned(),
            value: json!(definition::observed(target, value)?.value),
            scene: None,
        }])?;
        let (request, pending) = self.program_request(live, original, &desired)?;
        ensure!(
            pending == json!([])
                && matches!(&request, LiveRequest::Change { changes }
                if matches!(changes.as_slice(), [one] if one.side == target.side
                    && one.control == target.control && one.value as f32 == value)),
            "H90 file edit differs from the native probe"
        );
        let plan = self.plan(&request)?;
        ensure!(
            matches!(plan.steps.as_slice(), [one] if one.address == target.address && one.request.is_some()),
            "expected a single planned H90 change"
        );
        Ok(())
    }
}
