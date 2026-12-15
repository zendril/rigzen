//! Authorize one native copy of the observed working grid. A local recipe
//! candidate is never a valid input. Recovery only compares observations.
use super::{Qc, guard::endpoint};
use crate::{Rig, digest, qc::wire::Binding};
use anyhow::{Context, Result, ensure};
use prost::encoding::{DecodeContext, WireType, decode_key, skip_field};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Review {
    operation: String,
    capture_id: String,
    check_manifest: String,
    checked_us: u64,
    source: u32,
    source_name: String,
    scene: char,
    working_sha256: String,
    identity_sha256: String,
    destination: u32,
    name: String,
}

#[derive(Serialize)]
pub struct CopyPlan {
    pub copy_id: String,
    review: Review,
    blockers: Vec<&'static str>,
}

pub struct CopyPermit(Review);

fn identity(b: &Binding) -> Result<String> {
    Ok(digest(&serde_json::to_vec(&(
        &b.device,
        &b.setlist,
        &b.preset,
        &b.directory,
    ))?))
}

impl Rig {
    pub fn plan_qc_copy(&self, check: &Qc, destination: u32, name: &str) -> Result<CopyPlan> {
        let checked = self.destination_check(check, destination, name, "native_copy_v1")?;
        let evidence = self.captures.as_ref().context("missing captures")?;
        let binding = check
            .state
            .binding
            .as_ref()
            .context("use a QC check capture with identity evidence")?;
        let mut blockers = checked.blockers;
        // The QC derives a native filename from this label. Avoid path
        // components, extension aliases and ambiguous platform names.
        if !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b' ' | b'-' | b'_'))
            || !name.bytes().any(|b| b.is_ascii_alphanumeric())
            || matches!(
                name.to_ascii_uppercase().as_str(),
                "AUX"
                    | "CON"
                    | "NUL"
                    | "PRN"
                    | "COM1"
                    | "COM2"
                    | "COM3"
                    | "COM4"
                    | "COM5"
                    | "COM6"
                    | "COM7"
                    | "COM8"
                    | "COM9"
                    | "LPT1"
                    | "LPT2"
                    | "LPT3"
                    | "LPT4"
                    | "LPT5"
                    | "LPT6"
                    | "LPT7"
                    | "LPT8"
                    | "LPT9"
            )
        {
            blockers.push("unsafe_native_filename");
        }
        let review = Review {
            operation: "create_from_clean_working_grid_v1".into(),
            capture_id: evidence.capture_id.clone(),
            check_manifest: check.fingerprint.clone(),
            checked_us: binding.observed_us,
            source: checked.source.position,
            source_name: evidence.qc.first().context("missing source")?.name.clone(),
            scene: checked.source.active_scene,
            working_sha256: check.grid_sha256.clone(),
            identity_sha256: identity(binding)?,
            destination,
            name: name.to_owned(),
        };
        let copy_id = digest(&serde_json::to_vec(&review)?);
        Ok(CopyPlan {
            copy_id,
            review,
            blockers,
        })
    }
}

impl CopyPlan {
    pub fn blocked(&self) -> bool {
        !self.blockers.is_empty()
    }
    pub fn authorize(self, id: &str) -> Result<CopyPermit> {
        ensure!(
            !self.blocked(),
            "QC copy blocked: {}",
            self.blockers.join(", ")
        );
        ensure!(
            digest(&serde_json::to_vec(&self.review)?) == id,
            "copy ID mismatch, review the inputs and destination again"
        );
        Ok(CopyPermit(self.review))
    }
}

impl CopyPermit {
    pub fn record(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&self.0)?)
    }
    pub(crate) fn target(&self) -> (u32, &str) {
        (self.0.destination, &self.0.name)
    }
    pub(crate) fn require_source(&self, q: &Qc) -> Result<()> {
        self.0.require_source(q)
    }
    pub(crate) fn assess(&self, before: &Qc, after: &Qc) -> Result<CopyCheck> {
        self.0.assess(before, after)
    }
}

#[derive(Serialize)]
pub struct CopyCheck {
    pub working_copy_observed: bool,
    pub source_record_unchanged: bool,
    pub unchanged_records: usize,
    pub destination: u32,
    pub independent_saved_bytes_verified: bool,
    pub retry_allowed: bool,
}

// Preserve original field order, MIDI and unknown bytes. Native save can
// update the top-level title, hash and timestamp. Reject duplicate scalars.
fn content(mut data: &[u8]) -> Result<Vec<u8>> {
    let mut kept = Vec::new();
    let mut seen = [false; 3];
    while !data.is_empty() {
        let start = data;
        let (tag, wire) = decode_key(&mut data)?;
        skip_field(wire, tag, &mut data, DecodeContext::default())?;
        if (2..=4).contains(&tag) {
            let slot = &mut seen[tag as usize - 2];
            let expected = if tag == 3 {
                WireType::Varint
            } else {
                WireType::LengthDelimited
            };
            ensure!(!*slot && wire == expected, "ambiguous native QC metadata");
            *slot = true;
        } else {
            kept.extend_from_slice(&start[..start.len() - data.len()]);
        }
    }
    ensure!(seen[0], "missing native QC name");
    Ok(kept)
}

fn grid(q: &Qc) -> Result<&[u8]> {
    q.snapshot
        .native
        .as_deref()
        .context("missing exact QC working bytes")
}

impl Review {
    fn require_source(&self, q: &Qc) -> Result<()> {
        let state = endpoint(&q.state)?;
        let b = q.state.binding.as_ref().context("missing QC identity")?;
        ensure!(
            self.operation == "create_from_clean_working_grid_v1"
                && self.source != self.destination
                && self.destination < 256,
            "invalid copy record"
        );
        ensure!(
            b.observed_us > self.checked_us
                && identity(b)? == self.identity_sha256
                && state.position == self.source
                && !state.dirty
                && state.active_scene == self.scene
                && q.state.name == self.source_name
                && q.grid_sha256 == self.working_sha256,
            "QC changed since review or current session is stale"
        );
        ensure!(
            b.records.len() == 256 && b.blank_records.contains(&self.destination),
            "missing record evidence or destination no longer blank"
        );
        let dir = q.state.directory.as_ref().context("missing QC directory")?;
        ensure!(
            !dir.slots
                .iter()
                .any(|s| s.name.trim().eq_ignore_ascii_case(&self.name)),
            "QC name collision"
        );
        content(grid(q)?)?;
        Ok(())
    }

    fn assess(&self, before: &Qc, after: &Qc) -> Result<CopyCheck> {
        self.require_source(before)?;
        let a = before
            .state
            .binding
            .as_ref()
            .context("missing baseline identity")?;
        let b = after
            .state
            .binding
            .as_ref()
            .context("missing later identity")?;
        ensure!(
            a.device == b.device
                && a.setlist == b.setlist
                && b.observed_us > a.observed_us
                && b.records.len() == 256,
            "wrong QC, setlist or readback order"
        );
        let state = endpoint(&after.state)?;
        ensure!(
            !state.dirty && state.active_scene == self.scene,
            "QC scene or dirty state changed"
        );
        let dir = after
            .state
            .directory
            .as_ref()
            .context("missing QC directory")?;
        let old = before
            .state
            .directory
            .as_ref()
            .context("missing original directory")?;
        ensure!(dir.name == old.name, "setlist name changed");
        let target = self.destination as usize;
        let mut unchanged = 0;
        for i in 0..256 {
            if a.records[i] == b.records[i] && old.slots[i] == dir.slots[i] {
                unchanged += 1;
            } else {
                ensure!(i == target, "unrelated QC record changed at position {i}");
            }
        }
        if unchanged == 256 {
            self.require_source(after)?;
        } else {
            let row = &dir.slots[target];
            ensure!(
                state.position == self.destination
                    && a.preset != b.preset
                    && a.directory != b.directory
                    && row.has_key
                    && !row.has_cloud_id
                    && !row.is_readonly
                    && row.name == self.name
                    && after.snapshot.name == self.name,
                "unverified QC copy identity or selection"
            );
            ensure!(
                content(grid(before)?)? == content(grid(after)?)?,
                "QC copy differs outside name, hash or date"
            );
        }
        Ok(CopyCheck {
            working_copy_observed: unchanged == 255,
            source_record_unchanged: true,
            unchanged_records: unchanged,
            destination: self.destination,
            independent_saved_bytes_verified: false,
            retry_allowed: false,
        })
    }
}

/// Inspect a previous attempt. A matching source is not proof that a request
/// was never delivered. Never issue a compensating save or automatic recall.
pub fn check_copy(record: &[u8], id: &str, before: &Qc, after: &Qc) -> Result<CopyCheck> {
    crate::check_size(record)?;
    ensure!(
        digest(record) == id,
        "copy record does not match the reviewed ID"
    );
    serde_json::from_slice::<Review>(record)?.assess(before, after)
}
