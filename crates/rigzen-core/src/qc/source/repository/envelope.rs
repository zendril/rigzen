//! Read only the narrow, self-contained catalog representation observed on
//! the supported QC. No paths are opened and no XML references are resolved.
use super::{Category, Entry, Index, Parameter, catalog, digest};
use anyhow::{Context, Result, ensure};
use flate2::bufread::GzDecoder;
use std::{collections::BTreeMap, io::Read};

const MAX: usize = crate::MAX_INPUT_BYTES;
const DECL: &str = "<?xml version=\"1.0\" ?>";
const MEMBER: &[u8] = b"ModelRepo.xml";

fn octal(bytes: &[u8]) -> Result<usize> {
    let n = std::str::from_utf8(bytes)?.trim_end_matches([' ', '\0']);
    ensure!(
        !n.is_empty() && n.bytes().all(|b| matches!(b, b'0'..=b'7')),
        "invalid tar field"
    );
    Ok(usize::from_str_radix(n, 8)?)
}

fn unpack(raw: &[u8]) -> Result<Vec<u8>> {
    // A single ordinary gzip stream. The timestamp is per observation.
    ensure!(
        raw.len() >= 18 && raw.len() <= MAX && raw[..4] == [31, 139, 8, 0] && raw[8..10] == [0, 3],
        "unsupported catalog envelope"
    );
    let mut gz = GzDecoder::new(raw);
    let mut tar = Vec::new();
    (&mut gz).take((MAX + 1) as u64).read_to_end(&mut tar)?;
    ensure!(
        gz.into_inner().is_empty() && (1536..=MAX).contains(&tar.len()),
        "oversize or trailing catalog data"
    );
    let h = &tar[..512];
    ensure!(
        h.starts_with(MEMBER)
            && h[MEMBER.len()..100].iter().all(|v| *v == 0)
            && h[156] == b'0'
            && h[157..257].iter().all(|v| *v == 0)
            && &h[257..265] == b"ustar\x0000"
            && h[345..].iter().all(|v| *v == 0),
        "unexpected catalog member"
    );
    let sum = h
        .iter()
        .enumerate()
        .map(|(i, n)| usize::from(if (148..156).contains(&i) { b' ' } else { *n }))
        .sum::<usize>();
    ensure!(
        octal(&h[148..156])? == sum,
        "invalid catalog member checksum"
    );
    let size = octal(&h[124..136])?;
    ensure!(
        size <= MAX
            && tar.len() == 1536 + size.next_multiple_of(512)
            && tar[512 + size..].iter().all(|v| *v == 0),
        "unexpected catalog size, padding or member"
    );
    tar.truncate(512 + size);
    Ok(tar)
}

type Attributes<'a> = BTreeMap<&'a str, &'a str>;

// Preserve every byte except the value of a validated, leading Model blob.
// Keep field widths, empty attributes, ordering and the entire tar header.
fn attributes(mut row: &str) -> Result<(&str, Attributes<'_>)> {
    let name = row.split_once(' ').map_or(row, |p| p.0);
    row = &row[name.len()..];
    let mut values = Attributes::new();
    while !row.is_empty() {
        let (key, t) = row
            .strip_prefix(' ')
            .and_then(|v| v.split_once("=\""))
            .context("invalid catalog attribute")?;
        let (value, rest) = t
            .split_once('"')
            .context("unterminated catalog attribute")?;
        ensure!(
            key.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
                && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                && values.len() < 64
                && values.last_key_value().is_none_or(|(last, _)| *last < key)
                && value
                    .split('&')
                    .skip(1)
                    .all(|s| ["lt;", "gt;", "quot;", "amp;", "apos;"]
                        .iter()
                        .any(|e| s.starts_with(e))),
            "invalid, repeated or unordered catalog attribute"
        );
        values.insert(key, value);
        row = rest;
    }
    Ok((name, values))
}

fn text(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn number(s: &str) -> Result<u32> {
    let n = s.parse::<u32>()?;
    ensure!(n.to_string() == s, "invalid catalog number");
    Ok(n)
}

impl Index {
    pub(super) fn parse(raw: &[u8]) -> Result<Self> {
        let mut decoded = unpack(raw)?;
        let mut data = Self {
            payload: digest(&decoded),
            ..Default::default()
        };
        let xml = std::str::from_utf8(&decoded[512..])?;
        ensure!(
            !xml.chars().any(char::is_control),
            "unexpected catalog control byte"
        );
        let body = xml
            .strip_prefix(DECL)
            .context("unexpected catalog declaration")?;
        let mut offset = 512 + DECL.len();
        let mut parent = Vec::new();
        let mut closed = false;
        let mut category = 0;
        let mut id = 0;
        let mut opaque = Vec::new();
        let mut model_ranges = BTreeMap::<u32, std::ops::Range<usize>>::new();
        for tag in body.split_inclusive('>') {
            let start = offset;
            offset += tag.len();
            let tag = tag
                .strip_prefix('<')
                .and_then(|s| s.strip_suffix('>'))
                .context("expected catalog tag")?;
            ensure!(
                !closed && tag.len() <= 16384 && !tag.contains('<'),
                "unexpected catalog content"
            );
            if let Some(end) = tag.strip_prefix('/') {
                ensure!(parent.pop() == Some(end), "unbalanced catalog");
                if end == "Model" {
                    model_ranges
                        .get_mut(&id)
                        .context("missing model extent")?
                        .end = offset;
                }
                closed = parent.is_empty();
                continue;
            }
            let empty = tag.ends_with('/');
            let (name, attrs) = attributes(tag.strip_suffix('/').unwrap_or(tag))?;
            ensure!(
                name == "Model" || !attrs.contains_key("blob"),
                "unexpected opaque attribute"
            );
            let attr = |key: &str| attrs.get(key).copied().context("missing catalog field");
            let opt = |key: &str| attrs.get(key).map(|s| number(s)).transpose();
            match (parent.last().copied(), name) {
                (None, "Models") if !empty && attrs.is_empty() => {}
                (Some("Models"), "Category") if !empty => {
                    category = number(attr("id")?)?;
                    let c = Category {
                        name: attrs.get("name").map(|v| text(v)),
                        hidden: attrs.get("hidden").map(|v| text(v)),
                    };
                    ensure!(
                        data.categories.len() < 512
                            && data.categories.insert(category, c).is_none(),
                        "duplicate or excessive catalog categories"
                    );
                }
                (Some("Category"), "Model") => {
                    id = number(attr("id")?)?;
                    let entry = Entry {
                        category,
                        metadata: catalog::MODEL_FIELDS
                            .iter()
                            .filter_map(|&k| attrs.get(k).map(|s| (k.to_owned(), text(s))))
                            .collect(),
                        name: text(attr("name")?),
                        parent: opt("clones")?,
                        plugin: opt("plugin_id")?,
                        sku: opt("sku")?,
                        params: vec![],
                    };
                    ensure!(
                        id > 0
                            && entry.plugin.is_some() == entry.sku.is_some()
                            && data.models.len() < 8192
                            && data.models.insert(id, entry).is_none(),
                        "invalid or duplicate catalog model"
                    );
                    model_ranges.insert(id, start..offset);
                    if let Some(value) = attrs.get("blob") {
                        const PREFIX: &str = "Model blob=\"";
                        ensure!(
                            tag.starts_with(PREFIX)
                                && value.len() <= 128
                                && value.bytes().all(|b| b.is_ascii_lowercase()),
                            "unexpected model blob"
                        );
                        if !value.is_empty() {
                            let begin = start + 1 + PREFIX.len();
                            opaque.push(begin..begin + value.len());
                            data.tokens.insert(id, digest(value.as_bytes()));
                        }
                    }
                }
                (Some("Model"), "Padding") if empty => {}
                (Some("Model"), "Parameter") if empty => {
                    let row = data.models.get_mut(&id).context("missing parent model")?;
                    ensure!(
                        row.params.len() < 512 && data.count < 32768,
                        "catalog parameter limit"
                    );
                    row.params.push(Parameter {
                        replace: attrs.get("replaces").map(|s| s.to_string()),
                        name: text(attr("name")?),
                        kind: attr("type")?.into(),
                        default: attrs.get("defaultValue").map(|s| text(s)),
                        fields: catalog::PARAM_FIELDS
                            .iter()
                            .copied()
                            .filter_map(|k| attrs.get(k).map(|s| (k.to_owned(), text(s))))
                            .collect(),
                    });
                    data.count += 1;
                }
                _ => anyhow::bail!("unexpected catalog element"),
            }
            if !empty {
                parent.push(name);
            }
        }
        ensure!(
            closed && !data.models.is_empty() && data.count > 0,
            "incomplete catalog"
        );
        for range in opaque {
            decoded[range].fill(0);
        }
        // Keep ordering, parameter attributes, padding and unknown fields in
        // each model's fingerprint. No opaque model value is retained here.
        data.model_encodings = model_ranges
            .into_iter()
            .map(|(id, span)| (id, digest(&decoded[span])))
            .collect();
        data.definitions = digest(&decoded);
        Ok(data)
    }
}
