//! Create and review a complete new standalone source for an explicit
//! serial placement. Neither input can grant device access.
use super::super::{RevisionSnapshot, Source, compare};
use super::Session;
use crate::{digest, qc::source::install};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

pub struct Adaptation {
    pub report: Value,
    pub yaml: String,
}

impl Session {
    pub fn adapt_qc(&self, layout: &[u8], name: &str) -> Result<Adaptation> {
        self.adapt_qc_with_notify(layout, name, &[])
    }

    pub fn adapt_qc_with_notify(
        &self,
        layout: &[u8],
        name: &str,
        keep_notify: &[String],
    ) -> Result<Adaptation> {
        self.prepare_adaptation(layout, name, keep_notify, false)
    }

    /// Keep the original four port pairs on a separate, working-only
    /// source. Never infer switches or inherit a template's settings.
    pub fn adapt_qc_stored_ports(
        &self,
        layout: &[u8],
        name: &str,
        keep_notify: &[String],
    ) -> Result<Adaptation> {
        self.prepare_adaptation(layout, name, keep_notify, true)
    }

    fn prepare_adaptation(
        &self,
        layout: &[u8],
        name: &str,
        keep_notify: &[String],
        stored: bool,
    ) -> Result<Adaptation> {
        let base = &self.source;
        let original = base.qc.as_ref().context("expected a QC source")?;
        let template = Source::parse(layout)?;
        let placement = template
            .qc
            .as_ref()
            .context("expected a standalone QC placement")?;
        ensure!(
            template.h90.is_none() && template.manual_h90.is_none(),
            "placement must be QC-only"
        );
        let prior = base.build()?;
        let layout_check = template.build()?;
        let (q, mut placement_review) = install::adapt(original, placement, name, keep_notify)?;
        let projection = install::checkpoint(&q, &placement.encode()?)?;
        let mut baseline = projection.report;
        if let Some(projected) = projection.projected {
            baseline["remaining"] = compare::qc_migration(&q, &projected)?;
        }
        let q = if stored {
            ensure!(
                base.h90.is_none() && base.manual_h90.is_none() && base.pairings.is_none(),
                "stored port trial requires a QC-only source"
            );
            baseline["scope"] = json!("serial_stage_before_final_ports");
            install::retain_stored_ports(original, &q, &mut placement_review)?
        } else {
            q
        };
        let result = Source::assemble(
            Some(q),
            base.h90.clone(),
            base.manual_h90.clone(),
            base.pairings.as_ref().map(|p| p.on_preset_load),
            base.pairings.as_ref().and_then(|p| p.manual),
        )?;
        let built = result.build()?;
        let mut expected = prior.report["dependencies"].clone();
        expected["qc"]["firmware"] = json!(placement.firmware);
        ensure!(
            expected == built.report["dependencies"]
                && prior.report["pairings"] == built.report["pairings"],
            "changed a model, asset or program dependency"
        );
        for file in ["h90-offline.pgm90", "manual-h90-offline.pgm90"] {
            ensure!(
                prior.files.get(file) == built.files.get(file),
                "adaptation changed an H90 program"
            );
        }
        let yaml = result.yaml()?;
        let next = Source::from_yaml(yaml.as_bytes())?.build()?;
        ensure!(
            next.files == built.files
                && next.report["definition_sha256"] == built.report["definition_sha256"],
            "QC adaptation changed during YAML round trip"
        );
        let diff = RevisionSnapshot::source(base.json()?)?
            .diff(&RevisionSnapshot::source(yaml.as_bytes().to_vec())?)?;
        let report = json!({"format":"rigzen.qc-adaptation","version":1,
            "original_sha256":prior.report["definition_sha256"],"placement_sha256":layout_check.report["definition_sha256"],
            "result_sha256":built.report["definition_sha256"],"yaml_sha256":digest(yaml.as_bytes()),
            "original_name":original.name,"placement_name":placement.name,"name":name,"diff":diff,
            "placement":placement_review,"checkpoint":baseline,"dependencies":built.report["dependencies"],
            "pairings_preserved":true,"h90_settings_preserved":true,
            "offline_only":true,"device_write_allowed":false,"hardware_ready":false,"save_verified":false});
        Ok(Adaptation { report, yaml })
    }
}
