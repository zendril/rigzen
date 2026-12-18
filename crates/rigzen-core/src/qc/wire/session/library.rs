//! Read only local file indexes. Ignore cloud entries, independent download
//! folders and the factory cabinet microphone menu (names without file keys).
use super::*;
use crate::qc::assets::{Asset, AssetLibrary, Kind};
use std::collections::BTreeMap;

#[derive(Clone, Message)]
struct File {
    #[prost(int32, optional, tag = "3")]
    kind: Option<i32>,
    #[prost(message, optional, tag = "4")]
    folder: Option<Folder>,
}
#[derive(Clone, Message)]
struct Folder {
    #[prost(string, tag = "1")]
    key: String,
    #[prost(string, tag = "2")]
    parent: String,
    #[prost(bool, tag = "4")]
    factory: bool,
    #[prost(bool, tag = "5")]
    downloads: bool,
    #[prost(bool, tag = "6")]
    user: bool,
    #[prost(message, repeated, tag = "7")]
    files: Vec<Product>,
    #[prost(bool, tag = "8")]
    cloud: bool,
    #[prost(bool, tag = "9")]
    favorites: bool,
    #[prost(bool, tag = "10")]
    plugin: bool,
}
#[derive(Clone, Message)]
struct Product {
    #[prost(string, tag = "1")]
    key: String,
    #[prost(string, tag = "3")]
    name: String,
    #[prost(bool, tag = "19")]
    read_only: bool,
    #[prost(string, tag = "20")]
    version: String,
}

fn local_entries(files: &[File]) -> Result<Vec<Asset>> {
    let mut entries = vec![];
    for (kind, root) in [(2, "local_nc_root"), (1, "local_ir_root")] {
        let folders = files
            .iter()
            .filter(|f| f.kind == Some(kind))
            .filter_map(|f| f.folder.as_ref())
            .filter(|f| !f.downloads && !f.cloud && !f.favorites && !f.plugin);
        let mut roots = folders.clone().filter(|f| f.key == root);
        let head = roots.next().context("missing local QC library root")?;
        ensure!(
            roots.next().is_none() && head.parent.is_empty() && !head.user && !head.factory,
            "invalid local QC library root"
        );
        let mut local = BTreeMap::new();
        for p in &head.files {
            let flavor = match (kind, p.version.as_str()) {
                (1, "") => Kind::Ir,
                (2, "1") => Kind::CaptureV1,
                (2, "2") => Kind::CaptureV2,
                _ => bail!("unknown local asset version"),
            };
            ensure!(
                local.insert(&p.key, (p.read_only, flavor)).is_none(),
                "duplicate QC library key"
            );
            entries.push(Asset {
                kind: flavor,
                key: p.key.clone(),
                name: p.name.clone(),
                factory: p.read_only,
            });
        }
        // The top-level factory and user folders contain key references,
        // not additional files. Reject incomplete or inconsistent listings.
        for f in folders.filter(|f| f.parent == root && (f.factory || f.user)) {
            ensure!(f.factory != f.user, "ambiguous QC library folder");
            for item in &f.files {
                let (readonly, flavor) = local
                    .remove(&item.key)
                    .context("unmatched local QC file reference")?;
                ensure!(
                    readonly == f.factory
                        && match f.key.as_str() {
                            "1_f" => flavor == Kind::CaptureV1,
                            "2_f" => flavor == Kind::CaptureV2,
                            _ => true,
                        },
                    "conflicting QC asset version or origin"
                );
            }
        }
        ensure!(local.is_empty(), "incomplete local QC folder listing");
    }
    Ok(entries)
}

impl<T: Transport> Session<'_, T> {
    fn library_folders(&mut self) -> Result<Vec<Asset>> {
        self.id += 1;
        self.send(
            FILE,
            &Request {
                action: READ,
                id: self.id,
            }
            .encode_to_vec(),
        )?;
        let mut frames = vec![];
        let mut last = Instant::now();
        self.receive_stream(FILE, self.id, |part| {
            if let Some(bytes) = part {
                let file = File::decode(bytes)?;
                if matches!(file.kind, Some(1 | 2)) {
                    ensure!(frames.len() < 512, "unexpected library size");
                    frames.push(file);
                }
                last = Instant::now();
            } else if !frames.is_empty() && last.elapsed() > Duration::from_millis(1000) {
                return Ok(Some(local_entries(&frames)?));
            }
            Ok(None)
        })
    }

    pub(super) fn checked_library(
        &mut self,
        serial: &str,
        catalog_sha: &str,
    ) -> Result<AssetLibrary> {
        let before = self.current()?;
        let device = crate::digest(&serde_json::to_vec(&("qc-device-v1", serial))?);
        let mut read = || {
            AssetLibrary::new(
                device.clone(),
                catalog_sha.to_owned(),
                self.library_folders()?,
            )
        };
        let data = read()?;
        ensure!(data == read()?, "local QC library changed between reads");
        ensure!(
            self.current()? == before && self.identity()? == serial,
            "QC selection or identity changed"
        );
        Ok(data)
    }
}

pub fn read_asset_inventory(transport: &mut impl Transport) -> Result<AssetLibrary> {
    connected(transport, |s, serial, _| {
        let catalog = crate::qc::Catalog::from_target(&s.catalog(serial)?)?;
        s.checked_library(serial, catalog.draft_sha())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn source() -> Vec<File> {
        let capture = Product {
            key: "a".repeat(64),
            name: "Small combo".into(),
            read_only: true,
            version: "2".into(),
        };
        let reference = Product {
            key: capture.key.clone(),
            ..Default::default()
        };
        let folder = |f| File {
            kind: Some(2),
            folder: Some(f),
        };
        vec![
            folder(Folder {
                key: "local_nc_root".into(),
                files: vec![capture.clone()],
                ..Default::default()
            }),
            folder(Folder {
                key: "2_f".into(),
                parent: "local_nc_root".into(),
                factory: true,
                files: vec![reference],
                ..Default::default()
            }),
            folder(Folder {
                downloads: true,
                files: vec![capture.clone()],
                ..Default::default()
            }),
            folder(Folder {
                cloud: true,
                files: vec![capture],
                ..Default::default()
            }),
            File {
                kind: Some(1),
                folder: Some(Folder {
                    key: "local_ir_root".into(),
                    ..Default::default()
                }),
            },
        ]
    }
    #[test]
    fn folders_use_only_matched_local_products() -> Result<()> {
        let files = source()
            .into_iter()
            .map(|f| File::decode(f.encode_to_vec().as_slice()))
            .collect::<Result<Vec<_>, _>>()?;
        let result = local_entries(&files)?;
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].kind, Kind::CaptureV2);
        assert!(result[0].factory);
        assert!(local_entries(&files[..4]).is_err());
        let mut changed = files;
        changed[1].folder.as_mut().unwrap().key = "1_f".into();
        assert!(local_entries(&changed).is_err());
        changed.remove(1);
        assert!(local_entries(&changed).is_err());
        changed.push(changed[0].clone());
        assert!(local_entries(&changed).is_err());
        Ok(())
    }
}
