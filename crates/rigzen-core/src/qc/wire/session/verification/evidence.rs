//! Offline evidence only. Recreate the pinned plan and check the insertion
//! snapshots and per-control journal in sequence. A stopped batch contributes
//! only the complete prefix that returned to verified blank grids.
use super::*;
use crate::qc::{Catalog, source::repository::Measurement};
use std::collections::BTreeMap;

impl Catalog {
    pub fn with_trials(
        mut self,
        source: VacantGrid,
        preview: &[u8],
        journal: &[u8],
        mut read_grid: impl FnMut(usize) -> Result<Vec<u8>>,
    ) -> Result<Self> {
        crate::check_size(preview)?;
        ensure!(journal.len() <= 16 * 1024 * 1024, "oversized QC journal");
        let review: Value = serde_json::from_slice(preview)?;
        ensure!(
            review["format"] == "rigzen.qc.verification",
            "expected a model trial plan"
        );
        let plan = VerificationPlan::for_schema(
            source,
            serde_json::from_value(review["alternate"].clone())?,
            &serde_json::from_value::<Vec<u32>>(review["model_ids"].clone())?,
            serde_json::from_value(review["per_model"].clone())?,
            serde_json::from_value(review["discard_existing"].clone())?,
            serde_json::from_value(review["isolation"].clone())?,
            serde_json::from_value(review["version"].clone())?,
        )?;
        ensure!(
            review["plan_id"] == plan.approval,
            "QC trial and backup differ"
        );
        let mut events = Vec::new();
        for line in journal.split(|&b| b == b'\n').filter(|l| !l.is_empty()) {
            let row: Value = serde_json::from_slice(line)?;
            ensure!(
                events.len() < 65536 && row["sequence"] == events.len() + 1,
                "invalid QC journal sequence"
            );
            events.push(row);
        }
        ensure!(
            events.first().is_some_and(|e| e["observed"] == "before"
                && e["sha256"] == crate::digest(plan.source.working_grid())),
            "QC starting grid differs"
        );
        let mut current = if plan.source.dirty() {
            ensure!(
                events
                    .get(2)
                    .is_some_and(|e| e["observed"] == "clean_blank" && e["position"] == plan.spare),
                "missing clean starting observation"
            );
            3
        } else {
            1
        };
        let mut rows = BTreeMap::new();
        for t in &plan.trials {
            let Some(last) = events[current..]
                .iter()
                .position(|e| e["observed"] == "clean_blank")
            else {
                break;
            };
            let step = &events[current..=current + last];
            ensure!(
                step.len() >= 5
                    && step[0]["intent"] == "insert"
                    && step[0]["model"] == t.id
                    && step[1]["observed"] == "insertion_readback"
                    && step[1]["model"] == t.id,
                "missing QC insertion record for {}",
                t.id
            );
            let grid = read_grid(current + 2)?;
            let hash = crate::digest(&grid);
            ensure!(step[1]["sha256"] == hash, "QC insertion evidence differs");
            let actual = crate::qc::decode_binary(&grid)?;
            ensure!(
                actual
                    .chains
                    .get(2)
                    .and_then(|r| r.models.first())
                    .is_some_and(|c| c.hash == t.id && c.params.len() == t.count + 1),
                "wrong QC insertion or layout"
            );
            let mut settings = BTreeMap::new();
            let mut at = 2;
            for p in &t.probes {
                let e = step.get(at).context("truncated QC evidence")?;
                ensure!(e["model"] == t.id, "mismatched QC evidence");
                if e["skipped"].is_string() {
                    ensure!(e["index"] == p.index, "mismatched skipped QC index");
                    at += 1;
                    continue;
                }
                let (from, edited) = compare::scalar(&grid, t.id, p.index, p.target)?;
                let entries = step
                    .get(at..at + 3)
                    .context("missing QC reversal evidence")?;
                let restore = &entries[1];
                let done = &entries[2];
                ensure!(
                    e["intent"] == "probe"
                        && e["from_bits"] == from.to_bits()
                        && e["probe"]["index"] == p.index
                        && e["probe"]["key"] == p.key
                        && e["probe"]["target"]
                            .as_f64()
                            .is_some_and(|x| (x as f32).to_bits() == p.target.to_bits())
                        && (from - p.expected).abs() <= 0.000002
                        && from != p.target
                        && restore["intent"] == "restore"
                        && restore["model"] == t.id
                        && restore["index"] == p.index
                        && restore["observed_sha256"] == crate::digest(&edited)
                        && done["verified"] == "shared_scalar"
                        && done["model"] == t.id
                        && done["insertion_bits"] == from.to_bits()
                        && done["probe"] == e["probe"]
                        && done["restored_sha256"] == hash,
                    "inconsistent QC evidence for {} {}",
                    t.id,
                    p.key
                );
                settings.insert(p.key.clone(),json!({"index":p.index,"unit":p.unit,
                    "insertion_normalized":from,"tested_display":p.display,"tested_normalized":p.target}));
                at += 3;
            }
            if t.bypass_test {
                let log = step
                    .get(at..at + 3)
                    .context("missing shared bypass checks")?;
                let (from, changed) = compare::bypass(&grid, 0, t.id)?;
                ensure!(
                    log.iter().all(|e| e["model"] == t.id)
                        && log[0]["intent"] == "bypass"
                        && log[0]["value"] == !from
                        && log[0]["before"] == hash
                        && log[1]["intent"] == "bypass"
                        && log[1]["value"] == from
                        && log[1]["before"] == crate::digest(&changed)
                        && log[2]["verified"] == "shared_bypass"
                        && log[2]["initial"] == from
                        && log[2]["restored_sha256"] == hash,
                    "invalid QC shared bypass evidence"
                );
                at += 3;
            }
            ensure!(
                at + 3 == step.len()
                    && step[at]["verified"] == "model"
                    && step[at]["model"] == t.id
                    && step[at]["tested"] == settings.len()
                    && step[at + 1]["intent"] == "select_verified_blank"
                    && step[at + 1]["from_sha256"] == hash
                    && step[at + 1]["position"] == step[at + 2]["position"],
                "missing completed QC trial"
            );
            // A single insertion can expose many additional defaults.
            // These are observations only, even when the values agree.
            let all = self.trial(t.id)?;
            let mut defaults = BTreeMap::new();
            for p in all.probes {
                if let Ok((actual, _)) = compare::scalar(&grid, t.id, p.index, p.target) {
                    defaults.insert(
                        p.key,
                        json!({"index":p.index,"unit":p.unit,
                        "declared_display":p.declared,"expected_normalized":p.expected,
                        "insertion_normalized":actual,
                        "matches_declaration":(actual-p.expected).abs()<=0.000002}),
                    );
                }
            }
            rows.insert(
                t.id,
                Measurement {
                    settings,
                    defaults,
                    bypass: t.bypass_test,
                },
            );
            current += step.len();
        }
        ensure!(!rows.is_empty(), "no completed QC model trials in journal");
        self.add_observations(
            plan.review()["catalog_sha256"]
                .as_str()
                .context("missing QC digest")?,
            plan.source.device(),
            rows,
        )?;
        Ok(self)
    }
}
