//! A target archive checks directory records and model metadata. Its
//! selected working grid cannot establish the contents of a saved file.
use super::{Qc, guard::endpoint};
use crate::{qc, sound::deployment::Finding};
use anyhow::{Context, Result, ensure};
use std::collections::BTreeSet;

impl Qc {
    pub(crate) fn deployment_binding(&self) -> Result<(&str, &str, &str, &str)> {
        let listing = self
            .state
            .directory
            .as_ref()
            .context("missing QC directory")?;
        let binding = self
            .state
            .binding
            .as_ref()
            .context("missing QC target binding")?;
        ensure!(
            self.target.is_some()
                && binding.records.len() == 256
                && !listing.name.trim().is_empty(),
            "expected a complete named QC target archive"
        );
        Ok((
            &listing.name,
            &binding.device,
            &binding.setlist,
            &self.fingerprint,
        ))
    }

    pub(crate) fn deployment_position(
        &self,
        position: u8,
        goal: &qc::source::Definition,
        key: &str,
        blockers: &mut BTreeSet<String>,
    ) -> Result<Finding> {
        let list = self
            .state
            .directory
            .as_ref()
            .context("missing QC directory")?;
        let binding = self
            .state
            .binding
            .as_ref()
            .context("missing QC target binding")?;
        let target = self.target.as_ref().context("missing QC catalog")?;
        let row = &list.slots[usize::from(position)];
        let active = endpoint(&self.state)?;
        if active.dirty {
            blockers.insert(format!("{key}: QC working state is dirty"));
        }
        match target.catalog.requirements(goal) {
            Some((true, report)) => {
                if report["plugin_model_ids"]
                    .as_array()
                    .is_some_and(|items| !items.is_empty())
                {
                    blockers.insert(format!(
                        "{key}: verify required QC plugin licenses before use"
                    ));
                }
            }
            _ => {
                blockers.insert(format!(
                    "{key}: QC target model layouts missing or incompatible"
                ));
            }
        }
        if row.is_readonly || row.has_cloud_id {
            return Ok(Finding::Protected);
        }
        if row.has_key && !row.name.trim().is_empty() {
            if list
                .slots
                .iter()
                .filter(|s| s.name.eq_ignore_ascii_case(&row.name))
                .count()
                > 1
            {
                return Ok(Finding::Ambiguous);
            }
            return Ok(Finding::OccupiedUnverified);
        }
        if !row.unmarked() || !binding.blank_records.contains(&row.position) {
            return Ok(Finding::Unreadable);
        }
        if super::copy::unsafe_native_name(&goal.name)
            || list
                .slots
                .iter()
                .any(|s| s.name.eq_ignore_ascii_case(&goal.name))
            || qc::wire::check_keys(&target.listing, &goal.name).is_err()
        {
            blockers.insert(format!("{key}: unsafe or conflicting QC file name"));
        }
        Ok(Finding::Vacant)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{digest, firmware};
    use prost::Message;
    use serde_json::json;

    #[test]
    fn deployment_never_equates_a_working_capture_with_a_saved_qc_preset() -> Result<()> {
        #[derive(Message)]
        struct Folder {
            #[prost(string, tag = "1")]
            key: String,
            #[prost(string, tag = "3")]
            name: String,
            #[prost(bytes = "vec", repeated, tag = "7")]
            slots: Vec<Vec<u8>>,
        }
        let mut slots = vec![vec![]; 256];
        slots[0] = b"\x0a\x03one\x1a\x05Prior".to_vec();
        slots[2] = b"\x98\x01\x01".to_vec(); // read only
        slots[3] = b"\x40\x01".to_vec(); // unrecognized metadata
        let raw = Folder {
            key: "key".into(),
            name: "Live".into(),
            slots,
        }
        .encode_to_vec();
        let (directory, binding) =
            qc::wire::Directory::read_listing(&raw, 0, "Prior", digest(b"synthetic"), 1)?;
        let grid = qc::source::tests::install_grid("Prior");
        let mut snapshot = qc::parse_binary(&grid)?;
        snapshot.firmware = Some(firmware::COROS.into());
        snapshot.active_scene = Some('A');
        let report = serde_json::to_vec(&json!({"source":"live_working_grid","qc":snapshot,
            "session":{"device":"Quad Cortex","firmware":firmware::COROS,"position":0,"active_scene":0,
                "dirty":false,"directory":directory,"binding":binding}}))?;
        let capture = Qc::decode(digest(&report), &report, &grid)?;
        assert!(capture.deployment_binding().is_err());
        let full = capture.with_target(&raw, b"unsupported catalog")?;
        assert_eq!(full.deployment_binding()?.0, "Live");
        let definition = qc::source::Definition::read(&grid)?;
        let mut blockers = BTreeSet::new();
        for (position, expected) in [
            (0, Finding::OccupiedUnverified),
            (1, Finding::Vacant),
            (2, Finding::Protected),
            (3, Finding::Unreadable),
        ] {
            assert_eq!(
                full.deployment_position(position, &definition, "demo", &mut blockers)?,
                expected
            );
        }
        assert!(blockers.iter().any(|b| b.contains("model layouts")));
        assert!(blockers.iter().any(|b| b.contains("file name")));
        Ok(())
    }
}
