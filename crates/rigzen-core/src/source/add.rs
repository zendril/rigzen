//! Insert an independent sound into a new collection. A shared slot can
//! only reference the exact original definition. The old files never change.
use super::*;
use std::collections::BTreeSet;

const INDEX: &str = "collection.json";
const LIMIT: usize = 64 * 1024 * 1024;

#[derive(Default)]
pub struct Addition<'a> {
    pub key: Option<&'a str>,
    pub slot: Option<u8>,
    pub on_load_slot: Option<u8>,
    pub manual_slot: Option<u8>,
}

struct Library {
    index: Value,
    files: BTreeMap<String, Vec<u8>>,
    names: BTreeSet<String>,
    previous: CollectionReview,
    added: Vec<String>,
    programs: BTreeMap<u8, Value>,
}

impl Library {
    fn open(index: &[u8], mut read: impl FnMut(&str) -> Result<Vec<u8>>) -> Result<Self> {
        let mut files = BTreeMap::new();
        let mut names = BTreeSet::from([INDEX.to_owned()]);
        let mut total = index.len();
        let previous = resolve_collection(index, None, |file| {
            ensure!(
                names.insert(file.to_ascii_lowercase()),
                "reserved output filename {file}"
            );
            let data = read(file)?;
            total += data.len();
            ensure!(total <= LIMIT, "collection exceeds 64 MiB");
            files.insert(file.to_string(), data.clone());
            Ok(data)
        })?;
        Ok(Self {
            index: serde_json::from_slice(index)?,
            files,
            names,
            previous,
            added: vec![],
            programs: BTreeMap::new(),
        })
    }

    fn insert(&mut self, stem: &str, member: &Source) -> Result<String> {
        // A preset key is data, never part of an unchecked output path.
        let simple = format!("qc-{}", &digest(stem.as_bytes())[..16]);
        let stem = if stem.len() > 200 || collection::filename(&format!("{stem}.yaml")).is_err() {
            &simple
        } else {
            stem
        };
        let mut name = format!("{stem}.yaml");
        let mut seq = 1usize;
        while !self.names.insert(name.to_ascii_lowercase()) {
            seq += 1;
            name = format!("{stem}-{seq}.yaml");
        }
        collection::filename(&name)?;
        let content = member.member(&name)?;
        crate::check_size(&content)?;
        ensure!(
            self.files.insert(name.clone(), content).is_none(),
            "duplicate output member"
        );
        self.added.push(name.clone());
        Ok(name)
    }

    fn program(&mut self, role: &str, slot: u8, d: &h90::source::Definition) -> Result<()> {
        ensure!(
            (1..=99).contains(&slot) && !self.programs.contains_key(&slot),
            "invalid or overlapping logical slot"
        );
        let source = Source::assemble(None, Some(d.clone()), None, None, None)?;
        let hash = digest(&serde_json::to_vec(&source)?);
        let previous = &self.previous.report["programs"][slot.to_string()];
        let (action, file) = if previous.is_null() {
            let file = self.insert(&format!("h90-{slot:02}"), &source)?;
            self.index["programs"]
                .as_array_mut()
                .context("missing programs")?
                .push(json!({"slot":slot,"file":file}));
            ("add", file)
        } else {
            ensure!(role != "standalone", "H90 slot {slot} already declared");
            ensure!(
                previous["definition_sha256"] == hash,
                "different H90 program at logical slot {slot} for {role}. Choose a new logical slot"
            );
            (
                "share",
                previous["file"]
                    .as_str()
                    .context("missing program filename")?
                    .to_owned(),
            )
        };
        self.programs.insert(
            slot,
            json!({"action":action,"role":role,"file":file,"definition_sha256":hash}),
        );
        Ok(())
    }
}

impl Addition<'_> {
    fn prepare(&self, library: &mut Library, mut source: Source) -> Result<Source> {
        let Some(mut qc) = source.qc.take() else {
            ensure!(
                self.key.is_none() && self.on_load_slot.is_none() && self.manual_slot.is_none(),
                "an H90 member only accepts a logical slot"
            );
            library.program(
                "standalone",
                self.slot
                    .context("supply --slot for a standalone H90 program")?,
                source.h90.as_ref().context("missing H90 program")?,
            )?;
            return Ok(source);
        };
        let key = self.key.context("supply --key for a new QC preset")?;
        ensure!(
            self.slot.is_none() && library.index["presets"].get(key).is_none(),
            "preset key already in use or unexpected standalone slot"
        );
        let mut row = json!({});
        let mut load = None;
        let mut manual = None;
        if let Some(ref pairs) = source.pairings {
            let mut target = pairs.on_preset_load;
            ensure!(
                library.index["channel"] == target.channel
                    && library.index["first_pc"] == target.first_pc,
                "MIDI channel or first PC differs from the collection"
            );
            if let Some(slot) = self.on_load_slot {
                target.slot = slot;
                let msg = qc
                    .midi
                    .on_load
                    .get_mut(&pairs.midi_index)
                    .context("missing preset-load message")?;
                msg.param3 = target.message()?.param3;
            }
            load = Some(target);
            row["on_load_slot"] = json!(target.slot);
            library.program(
                "on_preset_load",
                target.slot,
                source.h90.as_ref().context("missing on-load program")?,
            )?;
            if let Some(mut other) = pairs.manual {
                other.slot = self.manual_slot.unwrap_or(other.slot);
                manual = Some(other);
                row["manual"] = json!(other);
                library.program(
                    "manual",
                    other.slot,
                    source
                        .manual_h90
                        .as_ref()
                        .context("missing manual program")?,
                )?;
            } else {
                ensure!(self.manual_slot.is_none(), "no manual role to remap");
            }
        } else {
            ensure!(
                self.on_load_slot.is_none() && self.manual_slot.is_none() && qc.midi.is_empty(),
                "unpaired QC additions require empty MIDI and no slot overrides. Compose the rig first"
            );
        }
        let single = Source::assemble(Some(qc.clone()), None, None, None, None)?;
        row["file"] = json!(library.insert(&format!("qc-{key}"), &single)?);
        library.index["presets"][key] = row;
        Source::assemble(Some(qc), source.h90, source.manual_h90, load, manual)
    }

    /// Validate both the supplied source and the reassembled definition.
    /// Never re-sign unchecked settings during a slot change.
    pub fn review(
        &self,
        index: &[u8],
        input: &[u8],
        read: impl FnMut(&str) -> Result<Vec<u8>>,
    ) -> Result<Rehearsal> {
        let source = Source::parse(input)?;
        let original = source.build()?;
        let mut library = Library::open(index, read)?;
        let expected = self.prepare(&mut library, source)?;
        let next = expected.build()?;
        let revised = serde_json::to_vec_pretty(&library.index)?;
        ensure!(
            revised.len() + library.files.values().map(Vec::len).sum::<usize>() <= LIMIT,
            "new collection exceeds 64 MiB"
        );
        let after = resolve_collection(&revised, self.key, |name| {
            library
                .files
                .get(name)
                .cloned()
                .context("undeclared revised member")
        })?;
        let before = &library.previous;
        for group in ["presets", "programs"] {
            for (id, member) in before.report[group]
                .as_object()
                .context("missing previous members")?
            {
                let now = &after.report[group][id];
                let candidate = |collection: &CollectionReview, m: &Value| -> Result<String> {
                    let file = m["candidate"]["file"]
                        .as_str()
                        .context("missing candidate name")?;
                    Ok(digest(
                        collection
                            .files
                            .get(file)
                            .context("missing candidate bytes")?,
                    ))
                };
                ensure!(
                    member["file"] == now["file"]
                        && member["definition_sha256"] == now["definition_sha256"]
                        && candidate(before, member)? == candidate(&after, now)?,
                    "earlier definition changed"
                );
            }
        }
        for (slot, p) in &mut library.programs {
            let item = &after.report["programs"][slot.to_string()];
            ensure!(
                item["definition_sha256"] == p["definition_sha256"],
                "H90 output changed"
            );
            p["users"] = item["users"].clone();
        }
        if let Some(assembled) = &after.selected {
            ensure!(
                assembled.json()? == expected.json()? && assembled.build()?.files == next.files,
                "new preset failed independent rebuild"
            );
        } else {
            ensure!(
                self.slot.is_some() && library.programs.len() == 1,
                "missing addition"
            );
        }
        library.files.insert(INDEX.into(), revised);
        let files = library
            .files
            .iter()
            .map(|(name, bytes)| (name, digest(bytes)))
            .collect::<BTreeMap<_, _>>();
        let mut report = json!({"format":"rigzen.collection-addition","version":1,
            "index":INDEX,"preset":self.key,"programs":library.programs,
            "input_index_sha256":digest(index),"source_sha256":digest(input),
            "original_collection_sha256":before.report["collection_sha256"],
            "collection_sha256":after.report["collection_sha256"],"definition_sha256":next.report["definition_sha256"],
            "original_pairings":original.report["pairings"],"pairings":next.report["pairings"],
            "added_members":library.added,"preserved_members":before.files.len(),"files":files,
            "standalone_rebuild_checked":true,"original_settings_verified":true,"offline_only":true,
            "physical_slot_checked":false,"hardware_ready":false,"device_write_allowed":false,"file_readback_verified":false
        });
        report["review_id"] = digest(&serde_json::to_vec(&report)?).into();
        Ok(Rehearsal {
            files: library.files,
            report,
        })
    }
}
