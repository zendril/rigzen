//! Bind proposals to all original members and the selected rig. A revision
//! exports only the index and single-device sources into a fresh directory.
use super::{Session, Source};
use crate::{digest, source::resolve_collection};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

mod isolate;
pub(super) mod remap;

type Files = BTreeMap<String, Vec<u8>>;

pub enum Revision {
    Source(Vec<u8>),
    Collection { files: Files, review: Value },
}

pub(super) struct Binding {
    key: String,
    index_name: String,
    originals: Files,
    report: Value,
    input_sha256: String,
}

fn set_digest(files: &Files) -> Result<String> {
    let digests: BTreeMap<_, _> = files
        .iter()
        .map(|(name, bytes)| (name, digest(bytes)))
        .collect();
    Ok(digest(&serde_json::to_vec(&digests)?))
}

impl Session {
    /// Cache a bounded immutable snapshot. Do not accept another path from
    /// an AI tool, or reload a partially changed collection during review.
    pub fn from_collection(
        name: &str,
        index: &[u8],
        key: &str,
        manual: bool,
        mut read: impl FnMut(&str) -> Result<Vec<u8>>,
    ) -> Result<Self> {
        super::super::collection::filename(name)?;
        ensure!(name.ends_with(".json"), "expected a JSON index");
        let mut originals = BTreeMap::new();
        let mut total = index.len();
        let review = resolve_collection(index, Some(key), |file| {
            ensure!(
                !name.eq_ignore_ascii_case(file),
                "collection cannot include its own index"
            );
            let data = read(file)?;
            crate::check_size(&data)?;
            total += data.len();
            ensure!(
                total <= 64 * 1024 * 1024,
                "collection session exceeds 64 MiB"
            );
            originals.insert(file.to_owned(), data.clone());
            Ok(data)
        })?;
        originals.insert(name.to_owned(), index.to_vec());
        let mut session = review
            .selected
            .context("missing selected preset")?
            .session(manual)?;
        session.collection = Some(Box::new(Binding {
            key: key.into(),
            index_name: name.into(),
            input_sha256: set_digest(&originals)?,
            originals,
            report: review.report,
        }));
        Ok(session)
    }
}

impl Binding {
    pub(super) fn reserve_trial_destinations(
        &self,
        qc_name: &str,
        slots: &mut BTreeSet<u8>,
        names: &mut BTreeSet<String>,
    ) -> Result<()> {
        for slot in self.report["programs"]
            .as_object()
            .context("missing program list")?
            .keys()
        {
            slots.insert(slot.parse()?);
        }
        for (file, data) in &self.originals {
            if file == &self.index_name {
                continue;
            }
            let member = Source::parse(data)?;
            if let Some(qc) = member.qc {
                ensure!(
                    qc.name.trim().to_lowercase() != qc_name.to_lowercase(),
                    "trial QC name already used in the collection"
                );
            }
            if let Some(h) = member.h90 {
                names.insert(h.name.trim().to_lowercase());
            }
        }
        Ok(())
    }

    pub(super) fn info(&self) -> Value {
        let rig = &self.report["presets"][&self.key];
        let usage = |kind: &str| {
            rig["pairings"][kind]["slot"].as_u64().map(|slot|{
                let entry=&self.report["programs"][slot.to_string()];
                json!({"slot":slot,"file":entry["file"],"shared":entry["shared"],"users":entry["users"]})
            })
        };
        json!({"preset":self.key,"file":rig["file"],"collection_sha256":self.report["collection_sha256"],
            "input_sha256":self.input_sha256,
            "on_preset_load":usage("on_preset_load"),"manual":usage("manual")})
    }

    /// Split only changed components. Preserve original bytes for every
    /// other member, including alternate spellings of omitted defaults.
    pub(super) fn revision(&self, bytes: &[u8], manual: bool) -> Result<Revision> {
        let next = Source::parse(bytes)?;
        let expected = digest(&serde_json::to_vec(&next)?);
        let mut files = self.originals.clone();
        let mut replace = |file: &Value, component: Source| -> Result<()> {
            let name = file.as_str().context("missing collection file")?;
            let original = files.get_mut(name).context("missing collection source")?;
            let before = Source::parse(original)?;
            if serde_json::to_vec(&before)? != serde_json::to_vec(&component)? {
                *original = component.member(name)?;
            }
            Ok(())
        };
        let rig = &self.report["presets"][&self.key];
        replace(
            &rig["file"],
            Source::assemble(next.qc, None, None, None, None)?,
        )?;
        let program = if manual { next.manual_h90 } else { next.h90 };
        if let Some(h) = program {
            let role = if manual { "manual" } else { "on_preset_load" };
            let slot = rig["pairings"][role]["slot"]
                .as_u64()
                .context("missing H90 mapping")?;
            let file = &self.report["programs"][slot.to_string()]["file"];
            replace(file, Source::assemble(None, Some(h), None, None, None)?)?;
        }
        self.checked_revision(files, Some(&expected))
    }

    fn checked_revision(&self, files: Files, expected: Option<&str>) -> Result<Revision> {
        ensure!(
            files.keys().eq(self.originals.keys()),
            "collection member names changed"
        );
        let changed: BTreeSet<_> = files
            .iter()
            .filter(|(k, v)| self.originals.get(*k) != Some(*v))
            .map(|(k, _)| k.clone())
            .collect();
        ensure!(!changed.is_empty(), "empty collection revision");
        ensure!(
            files.values().map(Vec::len).sum::<usize>() <= 64 * 1024 * 1024,
            "revised collection exceeds 64 MiB"
        );
        let output = resolve_collection(&files[&self.index_name], Some(&self.key), |n| {
            files.get(n).cloned().context("missing revision member")
        })?;
        let report = &output.report;
        let result = &report["presets"][&self.key]["definition_sha256"];
        if let Some(expected) = expected {
            ensure!(
                result == expected,
                "selected preset failed collection readback"
            );
        }
        let (presets, slots) = crate::source::compare::affected(&self.report, report)?;
        ensure!(presets.contains(&self.key), "selection did not change");
        let review = json!({"result_definition_sha256":result, "changed_files":changed,"affected_presets":presets,
            "affected_program_slots":slots,"output":"new_directory","index":self.index_name,
            "member_count":files.len()-1,"collection_sha256":report["collection_sha256"],
            "output_sha256":set_digest(&files)?});
        Ok(Revision::Collection { files, review })
    }
}
