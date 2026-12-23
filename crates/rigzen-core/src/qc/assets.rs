//! Local QC library metadata. Keep device keys out of drafts and search results.
use super::profile::RULES;
use crate::firmware::COROS;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    CaptureV1,
    CaptureV2,
    Ir,
}

impl Kind {
    fn for_model(id: u32) -> Result<Self> {
        Ok(RULES.loader(id)?.kind)
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub(super) struct Asset {
    pub kind: Kind,
    pub name: String,
    pub key: String,
    pub factory: bool,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AssetLibrary {
    format: String,
    version: u8,
    firmware: String,
    pub(super) device_sha256: String,
    pub(super) catalog_sha256: String,
    entries: Vec<Asset>,
    pub(super) sha256: String,
}

fn hex(s: &str) -> bool {
    s.bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl AssetLibrary {
    pub(super) fn new(
        device_sha256: String,
        catalog_sha256: String,
        mut entries: Vec<Asset>,
    ) -> Result<Self> {
        entries.sort();
        let mut library = Self {
            format: "rigzen.qc.assets".into(),
            version: 1,
            firmware: COROS.into(),
            device_sha256,
            catalog_sha256,
            entries,
            sha256: String::new(),
        };
        library.sha256 = library.check()?;
        Ok(library)
    }
    fn check(&self) -> Result<String> {
        ensure!(
            self.format == "rigzen.qc.assets"
                && self.version == 1
                && self.firmware == COROS
                && [&self.device_sha256, &self.catalog_sha256]
                    .iter()
                    .all(|s| s.len() == 64 && hex(s))
                && self.entries.len() <= 32768
                && self.entries.is_sorted(),
            "invalid QC library or version"
        );
        let mut keys = BTreeSet::new();
        for asset in &self.entries {
            let key = &asset.key;
            let valid = match asset.kind {
                Kind::Ir => {
                    !asset.factory
                        && key
                            .strip_prefix("CIR_")
                            .is_some_and(|s| (1..=32).contains(&s.len()) && hex(s))
                }
                _ => key.len() == 64 && hex(key),
            };
            ensure!(
                valid
                    && keys.insert(key)
                    && !asset.name.trim().is_empty()
                    && asset.name.len() <= 256
                    && !asset.name.chars().any(char::is_control),
                "invalid or repeated QC library entry"
            );
        }
        Ok(crate::digest(&serde_json::to_vec(&(
            &self.format,
            self.version,
            &self.firmware,
            &self.device_sha256,
            &self.catalog_sha256,
            &self.entries,
        ))?))
    }
    pub fn load(bytes: &[u8]) -> Result<Self> {
        crate::check_size(bytes)?;
        let library: Self = serde_json::from_slice(bytes).context("invalid private QC library")?;
        ensure!(
            library.check()? == library.sha256,
            "QC library checksum mismatch"
        );
        Ok(library)
    }
    pub fn encode(&self) -> Result<Vec<u8>> {
        let bytes = serde_json::to_vec(self)?;
        crate::check_size(&bytes)?;
        Ok(bytes)
    }
    pub fn summary(&self) -> Value {
        let n = |kind| self.entries.iter().filter(|a| a.kind == kind).count();
        json!({"format":self.format,"version":self.version,"firmware":self.firmware,"sha256":self.sha256,
            "capture_v1":n(Kind::CaptureV1),"capture_v2":n(Kind::CaptureV2),"irs":n(Kind::Ir),
            "factory_captures":self.entries.iter().filter(|a|a.factory).count(),"local_only":true,"device_writes":0})
    }
    /// Offset in the stable sorted library, with optional model compatibility filter.
    pub fn query(
        &self,
        model: Option<u32>,
        search: Option<&str>,
        after: Option<u32>,
    ) -> Result<Value> {
        let filter = model.map(Kind::for_model).transpose()?;
        let needle = search.unwrap_or_default();
        ensure!(needle.len() <= 256, "library query too long");
        let needle = needle.to_lowercase();
        let mut results = vec![];
        let mut next = None;
        for (i, a) in self
            .entries
            .iter()
            .enumerate()
            .skip(after.unwrap_or(0) as usize)
        {
            if filter.is_some_and(|f| a.kind != f) || !a.name.to_lowercase().contains(&needle) {
                continue;
            }
            if results.len() == 40 {
                next = Some(i);
                break;
            }
            let model = match model {
                Some(id) => id,
                None => {
                    RULES
                        .asset_loaders
                        .iter()
                        .find(|l| l.kind == a.kind && l.channels == 1)
                        .context("missing QC asset loader")?
                        .id
                }
            };
            results.push(
                json!({"kind":a.kind,"name":a.name,"factory":a.factory,"loader":model,
                "unique":self.find(model,&a.name).is_ok()}),
            );
        }
        Ok(json!({"summary":self.summary(),"results":results,"next_after":next}))
    }

    /// A name match in metadata says nothing about the contents of a file.
    pub(crate) fn has_unique_name(&self, id: u32, name: &str) -> bool {
        self.find(id, name).is_ok()
    }

    fn find(&self, id: u32, name: &str) -> Result<&Asset> {
        let kind = Kind::for_model(id)?;
        let mut found = self
            .entries
            .iter()
            .filter(|a| a.kind == kind && a.name == name);
        let item = found.next().with_context(|| {
            format!("no compatible local library match for QC model {id}, use an exact name")
        })?;
        ensure!(
            found.next().is_none(),
            "ambiguous local library name for QC model {id}"
        );
        Ok(item)
    }

    pub(super) fn resolve(&self, id: u32, names: &[String]) -> Result<Vec<Selection>> {
        ensure!(
            names.len() == RULES.loader(id)?.channels,
            "wrong number of files for this QC loader"
        );
        names
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let a = self.find(id, name)?;
                Ok(Selection {
                    model: id,
                    channel: i,
                    name: a.name.clone(),
                    key: a.key.clone(),
                })
            })
            .collect()
    }

    /// Recover the public names for an existing occupied loader. The bound
    /// grid inspection independently checks every channel and companion.
    pub(super) fn names_on(&self, block: &super::preset::Block) -> Result<Vec<String>> {
        let id = block.hash;
        (0..RULES.loader(id)?.channels)
            .map(|channel| {
                let raw = block
                    .params
                    .get(key_index(id, channel))
                    .and_then(|p| p.param_values.first())
                    .context("missing file selector in existing QC preset")?
                    .clone()
                    .into_raw()?;
                let selected = raw["string_value"]
                    .as_str()
                    .context("invalid QC file selector")?;
                Ok(self.identify(id, channel, selected)?.name)
            })
            .collect()
    }

    /// A manual file change is safe to adopt only with an unambiguous name
    /// and a matching key from this exact inventory.
    pub(super) fn identify(&self, model: u32, channel: usize, value: &str) -> Result<Selection> {
        let loader = RULES.loader(model)?;
        ensure!(channel < loader.channels, "invalid QC loader channel");
        let kind = loader.kind;
        let file = self
            .entries
            .iter()
            .find(|a| {
                a.kind == kind
                    && match kind {
                        Kind::Ir => a.key == value,
                        _ => value.strip_prefix(&a.key) == Some(&a.name),
                    }
            })
            .context("unrecognized QC file. Refresh the library before continuing")?;
        self.find(model, &file.name)?;
        Ok(Selection {
            model,
            channel,
            name: file.name.clone(),
            key: file.key.clone(),
        })
    }
}

fn key_index(id: u32, channel: usize) -> usize {
    match id {
        14000 | 14001 => 5,
        _ => 2 + channel * 8,
    }
}

/// Constructed only by exact match against a checked library.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub(super) struct Selection {
    model: u32,
    channel: usize,
    name: String,
    #[serde(skip)]
    key: String,
}
impl Selection {
    pub(super) fn name(&self) -> &str {
        &self.name
    }

    pub(super) fn fields(&self) -> Vec<Selector> {
        let select = |index, text| Selector {
            model: self.model,
            index,
            text,
        };
        let index = key_index(self.model, self.channel);
        match self.model {
            14000 | 14001 => vec![select(index, format!("{}{}", self.key, self.name))],
            _ => vec![
                select(index, self.key.clone()),
                select(22 + self.channel, self.name.clone()),
            ],
        }
    }
}

pub(super) struct Selector {
    pub model: u32,
    pub index: usize,
    text: String,
}
impl Selector {
    pub(super) fn value(&self) -> super::preset::ParamValue {
        super::preset::ParamValue::from_text(self.text.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ir(n: usize) -> Asset {
        Asset {
            kind: Kind::Ir,
            name: format!("Room {n}"),
            key: format!("CIR_{n:032x}"),
            factory: false,
        }
    }
    fn book(items: Vec<Asset>) -> Result<AssetLibrary> {
        AssetLibrary::new("a".repeat(64), "b".repeat(64), items)
    }
    #[test]
    fn library_paging_matching_and_checksum() -> Result<()> {
        let mut entries: Vec<_> = (0..42).map(ir).collect();
        let mut ambiguous = ir(43);
        ambiguous.name = "Room 1".into();
        entries.push(ambiguous);
        entries.push(Asset {
            kind: Kind::CaptureV1,
            name: "Tube".into(),
            key: "d".repeat(64),
            factory: true,
        });
        let lib = book(entries)?;
        let data = lib.encode()?;
        let restored = AssetLibrary::load(&data)?;
        let q = restored.query(Some(29001), Some("rOoM"), None)?;
        assert_eq!(q["results"].as_array().unwrap().len(), 40);
        assert!(!q.to_string().contains("CIR_"));
        let after = serde_json::from_value(q["next_after"].clone())?;
        assert_eq!(
            restored.query(Some(29001), Some("room"), after)?["results"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
        assert!(restored.resolve(29001, &["Room 1".into()]).is_err());
        assert!(restored.resolve(29003, &["Room 4".into()]).is_err());
        assert!(restored.resolve(14001, &["Tube".into()]).is_err());
        assert!(restored.resolve(14000, &["tube".into()]).is_err());
        assert!(restored.resolve(29001, &["Tube".into()]).is_err());
        assert!(restored.query(Some(123), None, None).is_err());
        let mut tampered: Value = serde_json::from_slice(&data)?;
        tampered["entries"][0]["name"] = "Changed".into();
        assert!(AssetLibrary::load(&serde_json::to_vec(&tampered)?).is_err());
        let mut bad = ir(4);
        bad.key = "CIR_../sample".into();
        assert!(book(vec![bad]).is_err());
        assert!(book(vec![ir(1), ir(1)]).is_err());
        Ok(())
    }
    #[test]
    fn full_length_capture_fits_one_report_and_never_truncates() -> Result<()> {
        for n in [31usize, 32] {
            let name = "a".repeat(n);
            let lib = book(vec![Asset {
                kind: Kind::CaptureV1,
                key: "c".repeat(64),
                name: name.clone(),
                factory: true,
            }])?;
            let field = &lib.resolve(14000, &[name])?[0].fields()[0];
            let report = crate::qc::source::install::isolated_asset(1151, 7, field);
            if n == 31 {
                assert_eq!(report?.len(), 118)
            } else {
                assert!(report.is_err())
            }
        }
        Ok(())
    }

    #[test]
    fn selectors_follow_file_generation_and_channel_order() -> Result<()> {
        let c = Asset {
            kind: Kind::CaptureV2,
            key: "e".repeat(64),
            factory: false,
            name: "Combo".into(),
        };
        let lib = book(vec![ir(0), ir(1), c])?;
        let selected = lib.resolve(14001, &["Combo".into()])?;
        let f = &selected[0].fields()[0];
        assert_eq!(f.index, 5);
        assert_eq!(f.text, format!("{}Combo", "e".repeat(64)));
        assert!(!serde_json::to_string(&selected)?.contains(&"e".repeat(64)));
        for id in 29001..=29008 {
            let mut names = vec![ir(1).name];
            if matches!(id, 29003 | 29004 | 29007 | 29008) {
                names.push(ir(0).name)
            }
            let selected = lib.resolve(id, &names)?;
            let fields = selected
                .iter()
                .flat_map(Selection::fields)
                .collect::<Vec<_>>();
            let mut block = crate::qc::preset::Block {
                hash: id,
                params: (0..25).map(|_| Default::default()).collect(),
                ..Default::default()
            };
            for field in &fields {
                block.params[field.index].param_values = vec![field.value(); 8];
            }
            assert_eq!(lib.names_on(&block)?, names);
            block.params[2].param_values.clear();
            assert!(lib.names_on(&block).is_err());
            assert_eq!((fields[0].index, &fields[0].text), (2, &ir(1).key));
            assert_eq!((fields[1].index, &fields[1].text), (22, &ir(1).name));
            if names.len() == 2 {
                assert_eq!((fields[2].index, &fields[2].text), (10, &ir(0).key));
                assert_eq!((fields[3].index, &fields[3].text), (23, &ir(0).name));
            }
        }
        Ok(())
    }
}
