//! Explain native byte differences offline. The only details taken from
//! algorithm text are a decimal-place count and a possible final LF. They
//! never become source settings or inputs to the staging and send paths.
use super::{Algorithm, Definition, Ids, build_layout, build_with};
use crate::h90::Buffer;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Layout {
    digits: BTreeMap<String, usize>,
    newline: bool,
}

fn spell(v: &Value, places: usize) -> Result<String> {
    ensure!(
        v.is_f64() && (1..=17).contains(&places),
        "unsupported H90 decimal spelling"
    );
    let x = v.as_f64().context("invalid numeric setting")?;
    let text = format!("{x:.places$}");
    ensure!(
        text.parse::<f64>()?.to_bits() == x.to_bits(),
        "numeric value would change"
    );
    Ok(text)
}

impl Layout {
    fn inspect(a: &Algorithm, observed: &[u8]) -> Result<Self> {
        let mut layout = Self {
            newline: observed.ends_with(b"\n"),
            ..Default::default()
        };
        let fields = a.payload()?;
        let mut offset = 1;
        for (key, value) in fields.as_object().context("missing H90 settings")? {
            offset += serde_json::to_vec(key)?.len() + 1;
            let mut length = serde_json::to_vec(value)?.len();
            if value.is_f64() {
                let rest = observed.get(offset..).context("truncated H90 value")?;
                let end = rest
                    .iter()
                    .take(48)
                    .position(|b| matches!(b, b',' | b'}'))
                    .context("invalid H90 numeric field")?;
                let token = &rest[..end];
                if token != serde_json::to_vec(value)? {
                    let point = token
                        .iter()
                        .position(|&b| b == b'.')
                        .context("expected decimal point")?;
                    let places = end - point - 1;
                    ensure!(
                        spell(value, places)?.as_bytes() == token,
                        "unexplained H90 numeric spelling"
                    );
                    layout.digits.insert(key.clone(), places);
                    length = end;
                }
            }
            offset += length + 1;
        }
        ensure!(
            layout.render(a)? == observed,
            "unexpected changes to H90 algorithm text"
        );
        Ok(layout)
    }

    pub(super) fn render(&self, a: &Algorithm) -> Result<Vec<u8>> {
        let fields = a.payload()?;
        let mut text = vec![b'{'];
        for (i, (key, value)) in fields
            .as_object()
            .context("missing H90 settings")?
            .iter()
            .enumerate()
        {
            if i > 0 {
                text.push(b',');
            }
            serde_json::to_writer(&mut text, key)?;
            text.push(b':');
            if let Some(&precision) = self.digits.get(key) {
                text.extend_from_slice(spell(value, precision)?.as_bytes());
            } else {
                serde_json::to_writer(&mut text, value)?;
            }
        }
        text.push(b'}');
        if self.newline {
            text.push(b'\n');
        }
        Ok(text)
    }
}

fn compare(d: &Definition, ids: &Ids, raw: &[u8]) -> Result<Value> {
    let b = Buffer(raw);
    let root = b.follow(0)?;
    let mut layout = [Layout::default(), Layout::default()];
    for (i, side) in [&d.a, &d.b].iter().enumerate() {
        if let Some(a) = &side.algorithm {
            let body = b.required(root, 2 + i)?;
            let encoded = b.required(body, 0)?;
            layout[i] = Layout::inspect(a, &b.algorithm_bytes(encoded)?)?;
        }
    }
    // Recompute all offsets, lengths, padding, metadata and properties.
    // Equality of the JSON values alone is never sufficient.
    ensure!(
        build_layout(d, ids, Some(&layout))? == raw,
        "other native bytes changed"
    );
    Ok(json!({"status":"algorithm_json_spelling_only",
        "decimal_fields":layout.iter().map(|l|l.digits.len()).sum::<usize>(),
        "terminal_newlines":layout.iter().filter(|l|l.newline).count()}))
}

pub(in crate::h90) fn evidence(d: &Definition, ids: &Ids, observed: &[u8]) -> Result<Value> {
    let normal = build_with(d, ids)?;
    let exact = normal == observed;
    let mut report = if exact {
        json!({"status":"exact","decimal_fields":0,"terminal_newlines":0})
    } else {
        compare(d, ids, observed)
            .unwrap_or_else(|_| json!({"status":"unexplained_native_differences"}))
    };
    report["standard_encoding_matches"] = exact.into();
    report["observed_identity_fields_used"] = true.into();
    report["standard_bytes"] = normal.len().into();
    report["observed_bytes"] = observed.len().into();
    report["offline_only"] = true.into();
    report["can_relax_saved_check"] = false.into();
    Ok(report)
}

#[cfg(test)]
pub(in crate::h90) fn with_lf(d: &Definition, ids: &Ids) -> Result<Vec<u8>> {
    let style = [
        Layout {
            newline: true,
            ..Default::default()
        },
        Layout::default(),
    ];
    build_layout(d, ids, Some(&style))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::h90::source::tests::program;
    #[test]
    fn numeric_spelling_rebuilds_the_whole_file_but_cannot_hide_data_loss() -> Result<()> {
        let native = program(false, None);
        let d = Definition::read(&native)?;
        let ids = super::super::placeholders(&d)?;
        assert_eq!(evidence(&d, &ids, &native)?["status"], "exact");
        let style = [
            Layout {
                newline: true,
                digits: BTreeMap::from([("dcay_hot_switch".into(), 4)]),
            },
            Layout::default(),
        ];
        let changed = build_layout(&d, &ids, Some(&style))?;
        assert_ne!(native, changed);
        assert!(d == Definition::read(&changed)?);
        let report = evidence(&d, &ids, &changed)?;
        assert_eq!(report["status"], "algorithm_json_spelling_only");
        assert_eq!(report["decimal_fields"], 1);
        assert_eq!(report["terminal_newlines"], 1);
        assert_eq!(report["can_relax_saved_check"], false);
        let mut extra = changed.clone();
        extra.extend([0; 4]);
        assert_eq!(
            evidence(&d, &ids, &extra)?["status"],
            "unexplained_native_differences"
        );
        let mut other = d.clone();
        other.name = "Same length is irrelevant".into();
        assert_eq!(
            evidence(&other, &ids, &changed)?["status"],
            "unexplained_native_differences"
        );
        assert!(spell(&json!(1.2345), 2).is_err());
        assert!(spell(&json!(1), 2).is_err());
        assert!(spell(&json!(2.0), 30).is_err());
        assert_eq!(spell(&json!(-0.0), 3)?, "-0.000");
        Ok(())
    }
}
