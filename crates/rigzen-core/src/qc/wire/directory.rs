//! A single File READ streams many folders. Keep only the selected local
//! setlist and preserve its raw bytes for the second read, including fields
//! not represented in the public summary.
use anyhow::{Context, Result, ensure};
use prost::Message;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Directory {
    pub name: String,
    pub slots: Vec<Slot>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Slot {
    pub position: u32,
    pub name: String,
    pub is_readonly: bool,
    pub has_key: bool,
    pub has_cloud_id: bool,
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

impl Directory {
    pub(super) fn checked(raw: &[u8], active: u32, working_name: &str) -> Result<Self> {
        let folder = Folder::decode(raw)?;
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
        let records = folder
            .files
            .into_iter()
            .map(|data| Record::decode(data.as_slice()))
            .collect::<Result<Vec<_>, _>>()?;
        // Some devices omit every index. In both encodings the array position
        // identifies the slot. Mixed or reordered indices are ambiguous.
        ensure!(
            records.iter().all(|r| r.index == 0)
                || records.iter().enumerate().all(|(i, r)| r.index == i as i32),
            "invalid QC directory order"
        );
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
        Ok(Self {
            name: folder.name,
            slots,
        })
    }
}
