//! Build local derivatives and a review record from the same immutable inputs.
//! No path or transport access. The plan ID is the hash of the complete record.
use crate::{
    Rig, digest, h90, qc,
    recipe::{Plan, Recipe, Status},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Device {
    Qc,
    H90,
}

impl Device {
    pub fn original(self) -> &'static str {
        match self {
            Self::Qc => "original.pb",
            Self::H90 => "original.pgm90",
        }
    }
    pub fn candidate(self) -> &'static str {
        match self {
            Self::Qc => "candidate.pb",
            Self::H90 => "candidate.pgm90",
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    pub source: String,
    pub changes: usize,
    pub original_sha256: String,
    pub candidate_sha256: String,
}

#[derive(Default, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preview {
    pub blocked: Option<String>,
    pub files: BTreeMap<Device, Artifact>,
}

pub struct Pair {
    pub original: Vec<u8>,
    pub candidate: Vec<u8>,
}

pub struct Bundle {
    pub files: BTreeMap<Device, Pair>,
    pub review: Vec<u8>,
}

impl Bundle {
    pub(crate) fn into_h90(mut self) -> Result<Vec<u8>> {
        Ok(self
            .files
            .remove(&Device::H90)
            .context("no pending H90 changes")?
            .candidate)
    }
}

// A saved file can be reviewed independently of a different active program.
// Never silently substitute saved values for divergent working controls.
fn check_working(rig: &Rig) -> Result<()> {
    if let Some(work) = rig.sysex.as_ref().and_then(|s| s.working.as_ref()) {
        if let Some(state) = rig.captures.as_ref().and_then(|c| c.h90.as_ref()) {
            if state.working_is_selected_program == Some(false) {
                return Ok(());
            }
            ensure!(
                state.differing_side_labels.is_empty(),
                "H90 working labels differ"
            );
        }
        ensure!(
            work.edit_marker.is_none_or(|v| v == 0),
            "H90 working edit marker is set"
        );
        ensure!(
            matches!(&rig.h90_comparison,
            Some(h90::comparison::Comparison::Controls{differences,unresolved,performance,..})
                if differences.is_empty() && unresolved.is_empty() && performance.supported_fields_match),
            "H90 working controls differ or comparison is incomplete, including performance settings"
        );
    }
    Ok(())
}

fn build(rig: &Rig, recipe: &Recipe, plan: &Plan) -> Result<(Preview, BTreeMap<Device, Pair>)> {
    ensure!(
        plan.conflicts == 0,
        "resolve conflicting manual edits before staging"
    );
    let mut preview = Preview::default();
    let mut files = BTreeMap::new();
    for (name, device) in [("qc", Device::Qc), ("h90", Device::H90)] {
        let pending = plan
            .differences
            .iter()
            .filter(|r| r.device == name && matches!(r.status, Status::Change))
            .collect::<Vec<_>>();
        if pending.is_empty() {
            continue;
        }
        let (bytes, candidate, source) = match device {
            Device::Qc => {
                let q = rig.qc.as_ref().context("missing QC source")?;
                let data = q
                    .native
                    .as_deref()
                    .context("QC staging requires native binary bytes")?;
                let label = if rig.captures.is_some() {
                    "qc_working_grid"
                } else {
                    "qc_binary_export"
                };
                (data, qc::edit::render(q, &pending)?, label)
            }
            Device::H90 => {
                check_working(rig)?;
                let program = rig.h90.as_ref().context("missing H90 source")?;
                let data = program.native.as_slice();
                let changes = pending
                    .iter()
                    .map(|r| (r.setting.address.clone(), r.setting.value))
                    .collect();
                let candidate = recipe.h90_candidate(data, changes)?;
                let label = if rig.captures.is_some() {
                    "h90_selected_saved_file"
                } else {
                    "h90_program_export"
                };
                (data, candidate, label)
            }
        };
        crate::check_size(&candidate)?;
        ensure!(bytes != candidate, "no native change after rendering");
        preview.files.insert(
            device,
            Artifact {
                source: source.into(),
                changes: pending.len(),
                original_sha256: digest(bytes),
                candidate_sha256: digest(&candidate),
            },
        );
        files.insert(
            device,
            Pair {
                original: bytes.to_vec(),
                candidate,
            },
        );
    }
    ensure!(!files.is_empty(), "no pending changes");
    Ok((preview, files))
}

#[derive(Serialize)]
struct Review<'a> {
    schema: u8,
    source: &'a str,
    inputs: &'a BTreeMap<&'static str, String>,
    recipe: &'a Recipe,
    plan: &'a Plan,
}

pub(crate) fn review(rig: &Rig, recipe: &Recipe, mut plan: Plan) -> Result<(Plan, Option<Bundle>)> {
    let files = match build(rig, recipe, &plan) {
        Ok((preview, files)) => {
            plan.staging = preview;
            Some(files)
        }
        Err(err) => {
            plan.staging.blocked = Some(err.to_string());
            None
        }
    };
    // The plan_id field is omitted until the review is hashed. Store the
    // exact serialized bytes so recovery never depends on reformatting floats.
    let review = serde_json::to_vec(&Review {
        schema: 1,
        source: rig.source,
        inputs: &rig.input_sha256,
        recipe,
        plan: &plan,
    })?;
    crate::check_size(&review)?;
    plan.plan_id = digest(&review);
    Ok((plan, files.map(|files| Bundle { files, review })))
}

impl Preview {
    /// Verify the caller's externally retained ID *before* trusting any hash.
    /// Recovery only needs this record and the original files.
    pub fn verified(review: &[u8], expected_id: &str) -> Result<Self> {
        #[derive(Deserialize)]
        struct Record {
            schema: u8,
            plan: StoredPlan,
        }
        #[derive(Deserialize)]
        struct StoredPlan {
            offline_only: bool,
            conflicts: usize,
            staging: Preview,
        }
        crate::check_size(review)?;
        ensure!(
            digest(review) == expected_id,
            "review does not match the supplied plan ID"
        );
        let record: Record = serde_json::from_slice(review)?;
        let plan = record.plan;
        ensure!(
            record.schema == 1
                && plan.offline_only
                && plan.conflicts == 0
                && plan.staging.blocked.is_none()
                && !plan.staging.files.is_empty(),
            "invalid or blocked staging record"
        );
        Ok(plan.staging)
    }
}
