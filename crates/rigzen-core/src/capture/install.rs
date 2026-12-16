//! Bind offline source staging and later independent observations to one
//! full-size QC and setlist. A working grid never establishes saved bytes.
use super::{Qc, guard::endpoint};
use crate::{Rig, digest};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

impl Qc {
    pub(crate) fn installation_baseline(
        self,
        check: &Qc,
        destination: u8,
        name: &str,
        content: &str,
    ) -> Result<Value> {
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
        let rig = Rig::from_captures(vec![self], None, None)?;
        let mut result = rig.destination_check(check, destination.into(), name, &id)?;
        if !same {
            result.blockers.push("directory_record_digests_changed");
        }
        if super::copy::unsafe_native_name(name) {
            result.blockers.push("unsafe_native_filename");
        }
        Ok(json!(result))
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
        Ok(json!({"unrelated_records_unchanged":255,"reload":check,
            "archive_sha256":{"before":self.fingerprint,"after":after.fingerprint,
                "away":away.fingerprint,"recalled":recalled.fingerprint},
            "evidence":"working_grid_and_directory_records","independent_saved_bytes_verified":false,
            "save_verified":false,"hardware_ready":false}))
    }
}
