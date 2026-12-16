//! Bind offline source staging and later independent observations to one
//! full-size QC and setlist. A working grid never establishes saved bytes.
use super::{Qc, guard::endpoint};
use crate::{
    Rig, digest,
    qc::source::{Definition, repository::Repository},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

pub(super) struct Target {
    pub(super) catalog: Repository,
    pub(super) listing: Vec<u8>,
}

impl Qc {
    /// Validate a selected setlist and retain its filenames privately.
    /// Catalog layout evidence is private and never grants device access.
    pub fn with_target(mut self, listing: &[u8], catalog: &[u8]) -> Result<Self> {
        ensure!(self.target.is_none(), "QC target already bound");
        crate::check_size(listing)?;
        crate::check_size(catalog)?;
        ensure!(!catalog.is_empty(), "empty QC model repository");
        let selected = endpoint(&self.state)?;
        let binding = self
            .state
            .binding
            .as_ref()
            .context("missing QC target binding")?;
        let (directory, rebuilt) = crate::qc::wire::Directory::read_listing(
            listing,
            selected.position,
            &self.state.name,
            binding.device.clone(),
            binding.observed_us,
        )?;
        ensure!(
            Some(&directory) == self.state.directory.as_ref()
                && &rebuilt == binding
                && binding.records.len() == 256,
            "QC listing disagrees with capture"
        );
        self.target = Some(Target {
            catalog: Repository::read(catalog),
            listing: listing.to_vec(),
        });
        Ok(self)
    }

    pub(crate) fn check_vacant(
        &self,
        observation: &crate::qc::wire::VacantGrid,
        position: u8,
    ) -> Result<Value> {
        let target = self
            .target
            .as_ref()
            .context("a vacant position requires two QC target archives")?;
        let base = self
            .state
            .binding
            .as_ref()
            .context("missing baseline QC binding")?;
        observation.check_against(base, &target.catalog, position)
    }

    fn check_targets(&self, other: &Qc, source: &Definition) -> (Value, Vec<&'static str>) {
        let name = &source.name;
        let mut issues = Vec::new();
        let mut details = Value::Null;
        let mut layouts = Value::Null;
        let mut same = None;
        let both = match (&self.target, &other.target) {
            (None, None) => false,
            (Some(a), Some(b)) => {
                let comparison = a.catalog.compare(&b.catalog);
                same = Some(comparison.bytes_match);
                details = comparison.report;
                if !comparison.compatible {
                    issues.push("model_repository_changed");
                } else if let Some((ok, review)) = a.catalog.requirements(source) {
                    layouts = review;
                    if !ok {
                        issues.push("model_layout_mismatch");
                    }
                }
                if [&a.listing, &b.listing]
                    .into_iter()
                    .any(|raw| crate::qc::wire::check_keys(raw, name).is_err())
                {
                    issues.push("native_filename_collision");
                }
                true
            }
            _ => {
                issues.push("incomplete_qc_target_pair");
                false
            }
        };
        (
            json!({"raw_directories_checked":both,"native_filenames_checked":both,
            "model_repository_bytes_match":same,"repository":details,"source_models":layouts,
            "model_availability_verified":false,"independent_saved_file":false}),
            issues,
        )
    }

    pub(crate) fn installation_baseline(
        self,
        check: &Qc,
        destination: u8,
        source: &Definition,
        content: &str,
    ) -> Result<Value> {
        let name = &source.name;
        let binding = |q: &Qc| {
            q.state
                .binding
                .as_ref()
                .is_some_and(|b| b.records.len() == 256)
        };
        ensure!(
            binding(&self) && binding(check),
            "installation needs two QC archives with complete private record bindings"
        );
        let first = self.state.binding.as_ref().unwrap();
        let second = check.state.binding.as_ref().unwrap();
        let same = first.records == second.records;
        let id = digest(&serde_json::to_vec(&(
            "qc-source-preflight-v1",
            content,
            &self.fingerprint,
        ))?);
        let (targets, issues) = self.check_targets(check, source);
        let rig = Rig::from_captures(vec![self], None, None)?;
        let mut result = rig.destination_check(check, destination.into(), name, &id)?;
        if !same {
            result.blockers.push("directory_record_digests_changed");
        }
        if super::copy::unsafe_native_name(name) {
            result.blockers.push("unsafe_native_filename");
        }
        result.blockers.extend(issues);
        let mut report = json!(result);
        report["target_evidence"] = targets;
        Ok(report)
    }

    /// A directory mirror has no access to hardware or saved preset files.
    pub(crate) fn protected_records(
        &self,
        position: u8,
    ) -> Result<(u8, std::collections::BTreeMap<u8, String>)> {
        let endpoint = endpoint(&self.state)?;
        let selected = u8::try_from(endpoint.position)?;
        let raw = self
            .state
            .binding
            .as_ref()
            .context("unbound QC directory")?;
        ensure!(
            !endpoint.dirty
                && selected != position
                && raw.records.len() == 256
                && raw.blank_records.contains(&u32::from(position))
                && self
                    .state
                    .directory
                    .as_ref()
                    .is_some_and(|d| d.slots[usize::from(position)].unmarked()),
            "the QC simulation needs a clean starting preset and blank destination"
        );
        let protected = (0..=255u8)
            .filter(|&i| i != position)
            .map(|i| (i, raw.records[usize::from(i)].clone()))
            .collect();
        Ok((selected, protected))
    }

    pub(crate) fn observed_us(&self) -> Result<u64> {
        Ok(self
            .state
            .binding
            .as_ref()
            .context("missing QC observation time")?
            .observed_us)
    }

    pub(crate) fn working_grid(&self) -> Result<&[u8]> {
        self.snapshot
            .native
            .as_deref()
            .context("missing native QC observation")
    }

    pub(crate) fn check_install_observations(
        &self,
        after: &Qc,
        away: &Qc,
        recalled: &Qc,
        destination: u8,
        name: &str,
        scene: char,
    ) -> Result<Value> {
        let a = self
            .state
            .binding
            .as_ref()
            .context("missing QC baseline binding")?;
        let b = after
            .state
            .binding
            .as_ref()
            .context("missing QC post-save binding")?;
        let dir = self
            .state
            .directory
            .as_ref()
            .context("missing QC baseline directory")?;
        let next = after
            .state
            .directory
            .as_ref()
            .context("missing QC after directory")?;
        let pos = usize::from(destination);
        let initial = endpoint(&self.state)?;
        let mut comparisons = Vec::new();
        for observed in [after, away, recalled] {
            match (&self.target, &observed.target) {
                (None, None) => {}
                (Some(a), Some(b)) => {
                    let comparison = a.catalog.compare(&b.catalog);
                    ensure!(
                        comparison.compatible,
                        "QC target evidence missing or model repository changed"
                    );
                    comparisons.push(comparison.report);
                }
                _ => anyhow::bail!("QC target evidence missing or model repository changed"),
            }
        }
        if let Some(target) = &self.target {
            crate::qc::wire::check_keys(&target.listing, name)?;
        }
        ensure!(
            !initial.dirty && initial.position != u32::from(destination),
            "expected a clean starting preset at a different QC position"
        );
        let observed = endpoint(&after.state)?;
        ensure!(
            a.device == b.device
                && a.setlist == b.setlist
                && a.observed_us < b.observed_us
                && a.directory != b.directory
                && dir.name == next.name
                && a.preset != b.preset,
            "inconsistent QC installation identity, directory or order"
        );
        ensure!(
            a.records.len() == 256
                && b.records.len() == 256
                && dir.slots[pos].unmarked()
                && a.blank_records.contains(&u32::from(destination)),
            "unverified QC destination or record digests"
        );
        for i in 0..256 {
            if i == pos {
                let target = &next.slots[i];
                ensure!(
                    a.records[i] != b.records[i]
                        && target.has_key
                        && !target.has_cloud_id
                        && !target.is_readonly
                        && target.name == name
                        && observed.position == u32::from(destination)
                        && after.snapshot.name == name
                        && !observed.dirty
                        && observed.active_scene == scene,
                    "unexpected QC result at destination"
                );
            } else {
                ensure!(
                    a.records[i] == b.records[i] && dir.slots[i] == next.slots[i],
                    "unrelated QC record changed at position {i}"
                );
            }
        }
        let check = after.reload_check(away, recalled)?;
        ensure!(
            check.ordered_identity_matches
                && check.working_bytes_match
                && check.endpoint_scenes_match
                && check.all_clean,
            "QC reload observations disagree"
        );
        for q in [away, recalled] {
            let current = q
                .state
                .binding
                .as_ref()
                .context("missing QC reload bindings")?;
            ensure!(
                current.records == b.records,
                "QC record digests changed during reload"
            );
        }
        Ok(
            json!({"unrelated_records_unchanged":255,"reload":check,"repository_comparisons":comparisons,
            "archive_sha256":{"before":self.fingerprint,"after":after.fingerprint,
                "away":away.fingerprint,"recalled":recalled.fingerprint},
            "evidence":"working_grid_and_directory_records","independent_saved_bytes_verified":false,
            "save_verified":false,"hardware_ready":false}),
        )
    }
}
