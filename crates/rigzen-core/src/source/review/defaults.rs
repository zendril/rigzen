//! File-only comparisons. Every template is a complete standalone QC
//! source. Never follow another path or infer a placement from its title.
use super::super::{CollectionReview, Source};
use super::Session;
use crate::qc::source::{Definition, install::Defaults};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::collections::BTreeMap;

fn load(inputs: impl IntoIterator<Item = Result<Vec<u8>>>, rehearse: bool) -> Result<Defaults> {
    let mut bank = if rehearse {
        Defaults::with_placements()
    } else {
        Defaults::default()
    };
    let mut total = 0;
    for (n, item) in inputs.into_iter().enumerate() {
        let bytes = item?;
        total += bytes.len();
        ensure!(
            n < 32 && total <= 64 * 1024 * 1024,
            "use at most 32 QC placements totaling at most 64 MiB"
        );
        let source = Source::parse(&bytes)?;
        ensure!(
            source.h90.is_none() && source.manual_h90.is_none(),
            "QC defaults cannot contain H90 programs"
        );
        let report = source.build()?.report;
        let key = report["definition_sha256"]
            .as_str()
            .context("missing definition ID")?;
        bank.insert(source.qc.as_ref().context("expected a QC placement")?, key)
            .with_context(|| format!("invalid QC defaults input {}", n + 1))?;
    }
    Ok(bank)
}

impl Session {
    pub fn compare_defaults(
        &self,
        inputs: impl IntoIterator<Item = Result<Vec<u8>>>,
    ) -> Result<Value> {
        self.compare_defaults_with_rehearsal(inputs, false)
    }

    pub fn compare_defaults_with_rehearsal(
        &self,
        inputs: impl IntoIterator<Item = Result<Vec<u8>>>,
        rehearse: bool,
    ) -> Result<Value> {
        let preset = self.source.qc.as_ref().context("expected a QC source")?;
        let mut report = load(inputs, rehearse)?.report([("source", preset)])?;
        report["definition_sha256"] = self.report["definition_sha256"].clone();
        Ok(report)
    }
}

impl CollectionReview {
    pub fn compare_defaults(
        &self,
        inputs: impl IntoIterator<Item = Result<Vec<u8>>>,
    ) -> Result<Value> {
        self.compare_defaults_with_rehearsal(inputs, false)
    }

    pub fn compare_defaults_with_rehearsal(
        &self,
        inputs: impl IntoIterator<Item = Result<Vec<u8>>>,
        rehearse: bool,
    ) -> Result<Value> {
        let bank = load(inputs, rehearse)?;
        let mut targets = BTreeMap::new();
        for (key, preset) in self.report["presets"]
            .as_object()
            .context("missing collection presets")?
        {
            let file = preset["candidate"]["file"]
                .as_str()
                .context("missing QC candidate")?;
            let d = Definition::read(self.files.get(file).context("missing compiled QC file")?)?;
            targets.insert(key.as_str(), d);
        }
        let mut report = bank.report(targets.iter().map(|(&k, v)| (k, v)))?;
        report["collection_sha256"] = self.report["collection_sha256"].clone();
        Ok(report)
    }
}
