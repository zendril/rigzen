//! A single File READ streams many folders. Keep only the selected local
//! setlist and preserve its raw bytes for the second read, including fields
//! not represented in the public summary.
use anyhow::{Context, Result, ensure};
use prost::Message;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Directory {
    pub name: String,
    pub slots: Vec<Slot>,
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Slot {
    pub position: u32,
    pub name: String,
    pub is_readonly: bool,
    pub has_key: bool,
    pub has_cloud_id: bool,
}

/// Private cross-session comparisons only. These digests are linkable.
/// Never include them in the public session projection or in MCP responses.
#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub(crate) observed_us: u64,
    pub(crate) device: String,
    pub(crate) setlist: String,
    pub(crate) preset: String,
    pub(crate) directory: String,
    pub(crate) blank_records: Vec<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) records: Vec<String>,
}

impl Binding {
    pub(crate) fn validate(&self, directory: &Directory) -> Result<()> {
        ensure!(
            self.observed_us > 0
                && [&self.device, &self.setlist, &self.preset, &self.directory]
                    .iter()
                    .all(|h| h.len() == 64
                        && h.bytes()
                            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))),
            "invalid QC capture binding"
        );
        ensure!(
            self.records.is_empty()
                || (self.records.len() == 256
                    && self
                        .records
                        .iter()
                        .all(|v| v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit()))),
            "invalid QC record digests"
        );
        ensure!(
            self.blank_records.windows(2).all(|w| w[0] < w[1])
                && self.blank_records.iter().all(|&pos| directory
                    .slots
                    .get(pos as usize)
                    .is_some_and(Slot::unmarked)),
            "invalid QC blank record evidence"
        );
        Ok(())
    }
}

impl Slot {
    pub(crate) fn unmarked(&self) -> bool {
        self.name.is_empty() && !self.has_key && !self.has_cloud_id && !self.is_readonly
    }
}

#[derive(Message)]
struct BlankRecord {
    #[prost(int32, optional, tag = "2")]
    index: Option<i32>,
    #[prost(bool, optional, tag = "19")]
    readonly: Option<bool>,
}

fn blank_record(raw: &[u8], position: usize) -> bool {
    // Compare the entire canonical message. Decoding fields alone could
    // silently drop an unknown field or merge duplicate read-only flags.
    raw.is_empty()
        || [None, Some(false)].into_iter().any(|readonly| {
            let expected = BlankRecord {
                index: Some(position as i32),
                readonly,
            };
            raw == expected.encode_to_vec()
        })
}

/// Full-setlist projections for recall only. This never confers a copy or
/// edit permit. Ignore plugin folders, downloads and other virtual folders.
pub(super) fn sweep_folder(payload: &[u8]) -> Result<SweepEntry> {
    use crate::qc::sweep::Setlist;
    let file = File::decode(payload)?;
    if matches!(file.kind, Some(1 | 2)) {
        return Ok(SweepEntry::OtherCatalog);
    }
    let (Some(0), Some(raw)) = (file.kind, file.folder) else {
        return Ok(SweepEntry::Skip);
    };
    let folder = Folder::decode(raw.as_slice())?;
    if folder.downloads
        || folder.cloud
        || folder.favorites
        || folder.plugin
        || folder.key.is_empty()
        || folder.name.trim().is_empty()
        || folder.files.len() != 256
    {
        return Ok(SweepEntry::Skip);
    }
    let records = records(&folder)?;
    let mut keys = std::collections::BTreeSet::new();
    let mut slots = Vec::new();
    for record in records {
        let valid = !record.key.is_empty() && !record.name.trim().is_empty();
        if valid {
            ensure!(keys.insert(record.key), "duplicate QC preset key");
        }
        slots.push(valid.then_some(record.name));
    }
    let list = Setlist {
        name: folder.name,
        factory: folder.factory,
        slots,
        key_hash: crate::digest(folder.key.as_bytes()),
        directory_hash: crate::digest(&raw),
    };
    Ok(SweepEntry::Setlist(folder.key, list))
}

pub(super) enum SweepEntry {
    Setlist(String, crate::qc::sweep::Setlist),
    Skip,
    OtherCatalog,
}

#[derive(Message)]
struct File {
    #[prost(int32, optional, tag = "3")]
    kind: Option<i32>,
    #[prost(bytes = "vec", optional, tag = "4")]
    folder: Option<Vec<u8>>,
}

#[derive(Message)]
struct Folder {
    #[prost(string, tag = "1")]
    key: String,
    #[prost(string, tag = "3")]
    name: String,
    #[prost(bool, tag = "4")]
    factory: bool,
    #[prost(bool, tag = "5")]
    downloads: bool,
    #[prost(bytes = "vec", repeated, tag = "7")]
    files: Vec<Vec<u8>>,
    #[prost(bool, tag = "8")]
    cloud: bool,
    #[prost(bool, tag = "9")]
    favorites: bool,
    #[prost(bool, tag = "10")]
    plugin: bool,
}

#[derive(Message)]
struct Record {
    #[prost(string, tag = "1")]
    key: String,
    #[prost(int32, tag = "2")]
    index: i32,
    #[prost(string, tag = "3")]
    name: String,
    #[prost(string, tag = "10")]
    cloud_id: String,
    #[prost(bool, tag = "19")]
    readonly: bool,
}

// Decode only the key when filtering unrelated folders in the listing.
#[derive(Message)]
struct Key {
    #[prost(string, tag = "1")]
    key: String,
}

pub(super) fn matching(payload: &[u8], key: &str) -> Result<Option<Vec<u8>>> {
    let file = File::decode(payload)?;
    if file.kind != Some(0) {
        return Ok(None);
    }
    let Some(raw) = file.folder else {
        return Ok(None);
    };
    Ok((Key::decode(raw.as_slice())?.key == key).then_some(raw))
}

// Check the actual private file keys in addition to the visible titles.
pub(crate) fn check_keys(raw: &[u8], name: &str) -> Result<()> {
    let folder = Folder::decode(raw)?;
    let file = format!("{name}.pb");
    for data in folder.files {
        let key = Record::decode(data.as_slice())?.key;
        let leaf = key.rsplit(['/', '\\']).next().unwrap_or_default();
        ensure!(!leaf.eq_ignore_ascii_case(&file), "QC filename collision");
    }
    Ok(())
}

fn local(raw: &[u8]) -> Result<Folder> {
    let folder = Folder::decode(raw)?;
    ensure!(!folder.key.is_empty(), "empty QC setlist key");
    ensure!(
        !folder.factory
            && !folder.downloads
            && !folder.cloud
            && !folder.favorites
            && !folder.plugin,
        "expected a local user setlist"
    );
    ensure!(
        folder.files.len() == 256,
        "expected 256 QC directory records"
    );
    Ok(folder)
}

fn records(folder: &Folder) -> Result<Vec<Record>> {
    let records = folder
        .files
        .iter()
        .map(|data| Record::decode(data.as_slice()))
        .collect::<Result<Vec<_>, _>>()?;
    // Some devices omit every index. In both encodings the array position
    // identifies the slot. Mixed or reordered indices are ambiguous.
    ensure!(
        records.iter().all(|r| r.index == 0)
            || records.iter().enumerate().all(|(i, r)| r.index == i as i32),
        "invalid QC directory order"
    );
    Ok(records)
}

pub(super) fn named_destination(raw: &[u8], position: u8, name: &str) -> Result<String> {
    let folder = local(raw)?;
    let slots = records(&folder)?;
    let destination = &slots[usize::from(position)];
    ensure!(
        !name.trim().is_empty()
            && name == destination.name
            && !destination.key.is_empty()
            && slots.iter().filter(|r| r.key == destination.key).count() == 1
            && !destination.readonly
            && destination.cloud_id.is_empty(),
        "expected an occupied local position with that exact name and unique key"
    );
    Ok(folder.name)
}

pub(super) fn title(raw: &[u8], position: u8) -> Result<String> {
    Ok(records(&local(raw)?)?[usize::from(position)].name.clone())
}

fn vacant_folder(raw: &[u8], position: u8) -> Result<Folder> {
    let folder = local(raw)?;
    let i = usize::from(position);
    records(&folder)?;
    ensure!(
        blank_record(&folder.files[i], i),
        "QC position is occupied or has unrecognized fields"
    );
    Ok(folder)
}

pub(super) fn vacant_setlist(raw: &[u8], position: u8) -> Result<String> {
    Ok(vacant_folder(raw, position)?.name)
}

pub(super) fn vacant(raw: &[u8], position: u8) -> Result<String> {
    let folder = vacant_folder(raw, position)?;
    Ok(crate::digest(&serde_json::to_vec(&(
        "qc-setlist-v1",
        &folder.key,
    ))?))
}

/// For CREATE from a vacant working grid, neither endpoint is a named
/// starting preset. Check both visible names and hidden native file keys.
pub(in crate::qc) fn available(raw: &[u8], position: u8, name: &str) -> Result<()> {
    vacant(raw, position)?;
    ensure!(
        !records(&local(raw)?)?
            .iter()
            .any(|record| record.name.trim().eq_ignore_ascii_case(name)),
        "QC preset title already exists"
    );
    check_keys(raw, name)
}

/// Every byte outside the destination record must survive the save,
/// including unprojected fields and other slots with no visible name.
pub(super) fn check_creation(before: &[u8], after: &[u8], position: u8, name: &str) -> Result<()> {
    fn outside_record(data: &[u8], position: u8) -> Result<(&[u8], &[u8])> {
        let mut start = 0;
        let mut index = 0usize;
        for field in crate::qc::edit::fields(data, 0..data.len())? {
            if field.tag == 7 {
                if index == usize::from(position) {
                    return Ok((&data[..start], &data[field.body.end..]));
                }
                index += 1;
            }
            start = field.body.end;
        }
        anyhow::bail!("missing QC destination record")
    }
    available(before, position, name)?;
    named_destination(after, position, name)?;
    ensure!(
        outside_record(before, position)? == outside_record(after, position)?,
        "unrelated QC directory data changed during CREATE"
    );
    Ok(())
}

impl Directory {
    pub(super) fn checked(
        raw: &[u8],
        active: u32,
        working_name: &str,
        serial: &str,
        observed_us: u64,
    ) -> Result<(Self, Binding)> {
        let identity = crate::digest(&serde_json::to_vec(&("qc-device-v1", serial))?);
        Self::read_listing(raw, active, working_name, identity, observed_us)
    }

    /// Re-read the complete local setlist. The raw directory does not
    /// identify a device. Its binding comes from the capture handshake.
    pub(crate) fn read_listing(
        raw: &[u8],
        active: u32,
        working_name: &str,
        identity: String,
        observed_us: u64,
    ) -> Result<(Self, Binding)> {
        let folder = local(raw)?;
        let blank_records = folder
            .files
            .iter()
            .enumerate()
            .filter_map(|(i, raw)| blank_record(raw, i).then_some(i as u32))
            .collect();
        let record_digests = folder.files.iter().map(|r| crate::digest(r)).collect();
        let records = records(&folder)?;
        let current = records
            .get(active as usize)
            .context("active slot outside setlist")?;
        ensure!(
            !current.key.is_empty()
                && !current.name.trim().is_empty()
                && current.name == working_name,
            "working preset and selected directory record disagree"
        );
        ensure!(
            records.iter().filter(|r| r.key == current.key).count() == 1,
            "duplicate active QC preset key"
        );
        let binding = Binding {
            observed_us,
            device: identity,
            setlist: crate::digest(&serde_json::to_vec(&("qc-setlist-v1", &folder.key))?),
            preset: crate::digest(&serde_json::to_vec(&("qc-preset-v1", &current.key))?),
            directory: crate::digest(raw),
            blank_records,
            records: record_digests,
        };
        let slots = records
            .into_iter()
            .enumerate()
            .map(|(i, r)| Slot {
                position: i as u32,
                name: r.name,
                is_readonly: r.readonly,
                has_key: !r.key.is_empty(),
                has_cloud_id: !r.cloud_id.is_empty(),
            })
            .collect();
        Ok((
            Self {
                name: folder.name,
                slots,
            },
            binding,
        ))
    }
}
