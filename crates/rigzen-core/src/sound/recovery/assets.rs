//! Private content pins. Device selector keys are never content hashes.
use super::*;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::Read;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: String,
    version: u8,
    assets: Vec<Entry>,
    #[serde(default)]
    substitutions: Vec<Substitution>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    kind: Kind,
    name: String,
    sha256: Option<String>,
    file: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Substitution {
    kind: Kind,
    from: String,
    to: String,
}

type Key = (Kind, String);

#[derive(Default)]
pub struct Assets {
    sha256: Option<String>,
    pins: BTreeMap<Key, Pin>,
    alternatives: BTreeMap<Key, Key>,
}

#[derive(Serialize)]
struct Pin {
    expected_sha256: Option<String>,
    actual_sha256: Option<String>,
    status: &'static str,
}

fn portable(file: &str, kind: Kind) -> Result<()> {
    let (folder, name) = file
        .split_once('/')
        .context("expected ir/FILE or captures/FILE")?;
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    ensure!(
        folder == if kind == Kind::Ir { "ir" } else { "captures" }
            && !stem.is_empty()
            && !name.ends_with('.')
            && name.len() <= 240
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
            && !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            && !(stem.len() == 4
                && (stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.as_bytes()[3].is_ascii_digit()),
        "expected a portable file under ir/ or captures/ for this asset kind"
    );
    Ok(())
}

impl Assets {
    /// Validate the entire document before asking the caller for any content.
    /// Missing files are actionable review results. Unsafe paths are hard errors.
    pub fn verify<R: Read>(
        bytes: &[u8],
        mut open: impl FnMut(&str) -> Result<Option<R>>,
    ) -> Result<Self> {
        let document: Manifest = source::change_document(bytes)?;
        ensure!(
            document.format == "rigzen.assets" && document.version == 1,
            "expected rigzen.assets version 1"
        );
        let mut result = Self {
            sha256: Some(digest(bytes)),
            ..Self::default()
        };
        let mut files = BTreeSet::new();
        for entry in &document.assets {
            let key = (entry.kind, entry.name.clone());
            ensure!(
                !entry.name.is_empty()
                    && entry.name.len() <= 256
                    && entry.name.trim() == entry.name
                    && !entry.name.contains(['/', '\\'])
                    && !entry.name.chars().any(char::is_control)
                    && !result.pins.contains_key(&key),
                "invalid or duplicate logical asset"
            );
            if let Some(hash) = &entry.sha256 {
                ensure!(
                    hash.len() == 64
                        && hash
                            .bytes()
                            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
                    "expected lowercase asset SHA-256"
                );
            }
            if let Some(path) = &entry.file {
                portable(path, entry.kind)?;
                ensure!(
                    entry.sha256.is_some() && files.insert(path.to_ascii_lowercase()),
                    "a private asset file needs a unique path and a content hash"
                );
            }
            result.pins.insert(
                key,
                Pin {
                    expected_sha256: entry.sha256.clone(),
                    actual_sha256: None,
                    status: "not_archived",
                },
            );
        }
        for change in document.substitutions {
            let from = (change.kind, change.from);
            let to = (change.kind, change.to);
            ensure!(
                from != to
                    && [&from, &to].iter().all(|k| result
                        .pins
                        .get(*k)
                        .is_some_and(|p| p.expected_sha256.is_some()))
                    && result.alternatives.insert(from, to).is_none(),
                "an asset substitution needs distinct pinned names of the same kind and generation"
            );
        }
        ensure!(
            result
                .alternatives
                .values()
                .all(|k| !result.alternatives.contains_key(k)),
            "chained asset substitutions are ambiguous"
        );
        for entry in document.assets {
            let Some(path) = entry.file else { continue };
            let pin = result.pins.get_mut(&(entry.kind, entry.name)).unwrap();
            let Some(mut reader) = open(&path)? else {
                pin.status = "file_missing";
                continue;
            };
            let mut hash = Sha256::new();
            let mut empty = true;
            let mut chunk = [0u8; 16384];
            loop {
                let n = reader.read(&mut chunk)?;
                if n == 0 {
                    break;
                }
                empty = false;
                hash.update(&chunk[..n]);
            }
            let actual = crate::digest_hex(hash.finalize());
            pin.status = if empty {
                "empty_file"
            } else if Some(&actual) == pin.expected_sha256.as_ref() {
                "verified"
            } else {
                "checksum_mismatch"
            };
            pin.actual_sha256 = Some(actual);
        }
        Ok(result)
    }

    pub(super) fn report(
        &self,
        needs: &Needs,
        library: Option<&qc::AssetLibrary>,
        plan: &mut Plan,
    ) -> Value {
        let mut entries = vec![];
        for (kind, name, loader) in &needs.assets {
            let key = (*kind, name.clone());
            let pin = self.pins.get(&key);
            let status = pin.map_or("missing_manifest_entry", |p| p.status);
            if status != "verified" {
                plan.block(format!("QC loader {loader}, {name} ({status}): provide the correct privately archived bytes and SHA-256 or arrange independent retrieval."));
            }
            let listed = library.map(|l| l.has_unique_name(*loader, name));
            if listed == Some(false) {
                plan.block(format!("Check the destination library for one exact compatible match for {name} on loader {loader}."));
            }
            if let Some(to) = self.alternatives.get(&key) {
                let replacement = &self.pins[to];
                plan.change("asset_substitution", &format!("qc/{loader}"),
                    json!({"kind":kind,"name":name,"content":pin}),
                    json!({"kind":kind,"name":to.1,"content":replacement}),
                    "Review the replacement by ear and revise the named channels explicitly. The original requirement remains in force.");
                if replacement.status != "verified" {
                    plan.block(format!("Verify the proposed replacement file for {} before considering substitution.",to.1));
                }
            }
            entries.push(json!({"kind":kind,"name":name,"loader":loader,"content":pin,"archive_status":status,
                "unique_target_library_name":listed,"installed_content_verified":false}));
        }
        if !entries.is_empty() {
            plan.block("Rigzen cannot extract or reinstall QC asset content. Arrange installation separately and verify the destination content.".into());
        }
        json!({"manifest_sha256":self.sha256,"required":entries,"extraction_supported":false,"reinstall_supported":false})
    }
}
