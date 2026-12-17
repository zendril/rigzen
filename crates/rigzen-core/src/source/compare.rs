//! Compare decoded observations with a fresh reconstruction. Device identity
//! and save history cannot be established by comparing loose files.
use super::Source;
use crate::{h90, qc};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeSet;

mod diff;
pub use diff::RevisionSnapshot;
pub(super) use diff::affected;

#[derive(Default)]
struct Changes {
    total: usize,
    rows: Vec<Value>,
    revision: bool,
}

impl Changes {
    fn walk(&mut self, path: &str, a: Option<&Value>, b: Option<&Value>) {
        if !self.revision && a == b {
            return;
        }
        // A negative zero can change a float's reconstructed bytes. Compare
        // number bits at the leaves when reviewing an exact revision.
        let bits = |v: Option<&Value>| v.and_then(Value::as_f64).map(f64::to_bits);
        match (a, b) {
            (Some(Value::Object(a)), Some(Value::Object(b))) => {
                for key in a.keys().chain(b.keys()).collect::<BTreeSet<_>>() {
                    let escaped = key.replace('~', "~0").replace('/', "~1");
                    self.walk(&format!("{path}/{escaped}"), a.get(key), b.get(key));
                }
            }
            (Some(Value::Array(a)), Some(Value::Array(b))) => {
                for i in 0..a.len().max(b.len()) {
                    self.walk(&format!("{path}/{i}"), a.get(i), b.get(i));
                }
            }
            _ if a == b && bits(a) == bits(b) => {}
            _ => {
                self.total += 1;
                if self.rows.len() < 256 {
                    self.rows.push(if self.revision{
                        json!({"path":path,"before":a,"after":b,
                            "kind":match (a,b){(None,_)=>"added",(_,None)=>"removed",_=>"changed"}})
                    }else{
                        json!({"path":path,"expected":a,"observed":b,
                            "kind":match (a,b) {(None,_)=>"unexpected",(_,None)=>"missing",_=>"changed"}})
                    });
                }
            }
        }
    }
}

/// Annotate value changes only when both sides describe the same control.
/// No unit or display scale is inferred from a path or the raw value.
fn control_change(path: &str, old: &Value, new: &Value) -> Option<Value> {
    let relative = path.strip_prefix("/qc")?;
    let (field, _) = relative.split_once("/values/")?;
    let (model, index) = field.rsplit_once("/parameters/")?;
    let index = index.parse::<usize>().ok()?;
    let old_id = old.pointer(model)?.get("id")?;
    let id = u32::try_from(old_id.as_u64()?).ok()?;
    let a = old.pointer(field)?;
    let b = new.pointer(field)?;
    if old_id != new.pointer(model)?.get("id")?
        || a["name"] != b["name"]
        || a["unit"] != b["unit"]
        || a["index"] != index
        || b["index"] != index
    {
        return None;
    }
    let mut control = json!({"model":id,"index":index,"name":a["name"],"unit":a["unit"]});
    if let Some(scale) = qc::catalog::range(id, index)
        && a["unit"] == scale.unit
        && let (Some(from), Some(to)) = (
            old.pointer(relative)?.as_f64(),
            new.pointer(relative)?.as_f64(),
        )
    {
        control["delta"] = json!(to - from);
    }
    Some(control)
}

/// Compare actual native provenance separately from every other source
/// setting. A newer timestamp or version cannot excuse a musical change.
pub(super) fn qc_migration(expected: &qc::source::Definition, bytes: &[u8]) -> Result<Value> {
    let mut old = serde_json::to_value(qc::source::Definition::read(&expected.encode()?)?)?;
    let mut new = serde_json::to_value(qc::source::Definition::read(bytes)?)?;
    let tags = old["firmware"].take();
    let observed = new["firmware"].take();
    let mut settings = Changes {
        revision: true,
        ..Default::default()
    };
    settings.walk("/qc", Some(&old), Some(&new));
    for row in &mut settings.rows {
        if let Some(info) = row["path"]
            .as_str()
            .and_then(|p| control_change(p, &old, &new))
        {
            row["control"] = info;
        }
    }
    let profile = crate::firmware::COROS;
    let reason = crate::firmware::check_qc_tags(&observed)
        .err()
        .map(|e| e.to_string());
    let same = tags == observed;
    let lift = !same
        && reason.is_none()
        && matches!(crate::firmware::check_qc_tags(&tags), Ok(true))
        && observed["created"] == tags["created"]
        && observed["modified"] == profile
        && (observed["oldest_compatible"] == tags["oldest_compatible"]
            || observed["oldest_compatible"] == profile);
    let classification = if reason.is_some() {
        "incompatible_provenance"
    } else if settings.total != 0 {
        "settings_changed"
    } else if same {
        "exact"
    } else if lift {
        "version_tags_only"
    } else {
        "unrecognized_version_change"
    };
    Ok(json!({
        "format":"rigzen.qc-migration-review","version":1,"offline_only":true,
        "target_profile":profile,"expected_firmware":tags,"observed_firmware":observed,
        "classification":classification,"provenance_issue":reason,"exact_match":same && settings.total==0,
        "settings_outside_version_tags_match":settings.total==0,"difference_count_excluding_version_tags":settings.total,
        "truncated":settings.total>settings.rows.len(),"differences":settings.rows,
        "tags_rewritten":false,"device_firmware_detected":false,"save_verified":false,"hardware_ready":false
    }))
}

impl Source {
    /// Declared saved slots, when present. Both roles must come from the
    /// same verified playlist observation for a paired comparison.
    pub fn program_slots(&self) -> (Option<u32>, Option<u32>) {
        match &self.pairings {
            Some(p) => (
                Some(u32::from(p.on_preset_load.slot)),
                p.manual.map(|m| u32::from(m.slot)),
            ),
            None => (None, None),
        }
    }

    pub(crate) fn expected_selection(&self, manual: bool) -> Result<(Option<char>, Option<u32>)> {
        if manual {
            let m = self
                .pairings
                .as_ref()
                .and_then(|p| p.manual)
                .context("no manual H90 pairing in this source")?;
            Ok((Some(m.scene), Some(u32::from(m.slot))))
        } else {
            Ok((
                self.qc.as_ref().map(|q| q.default_scene),
                self.program_slots().0,
            ))
        }
    }

    /// The candidate is compiled first, so a display value that rounds to
    /// a native float is compared at the precision actually reconstructed.
    pub fn compare_files(
        &self,
        qc: Option<&[u8]>,
        h90: Option<&[u8]>,
        manual_h90: Option<&[u8]>,
    ) -> Result<Value> {
        let built = self.build()?;
        let mut sections = serde_json::Map::new();
        let mut changes = Changes::default();
        for (key, name, input) in [
            ("qc", "qc-offline.pb", qc),
            ("h90", "h90-offline.pgm90", h90),
            ("manual_h90", "manual-h90-offline.pgm90", manual_h90),
        ] {
            let wanted = built.files.get(name);
            ensure!(
                wanted.is_some() == input.is_some(),
                "supply exactly the source device sections, mismatch for {key}"
            );
            let (Some(wanted), Some(input)) = (wanted, input) else {
                continue;
            };
            let decode = |b: &[u8]| -> Result<Value> {
                Ok(if key == "qc" {
                    serde_json::to_value(qc::source::Definition::read(b)?)?
                } else {
                    serde_json::to_value(h90::source::Definition::read(b)?)?
                })
            };
            let a = decode(wanted)?;
            let b = decode(input)
                .with_context(|| format!("unsupported or incomplete {key} observation"))?;
            let first = changes.total;
            changes.walk(&format!("/{key}"), Some(&a), Some(&b));
            sections.insert(
                key.into(),
                json!({"settings_match":changes.total==first,"differences":changes.total-first}),
            );
        }
        Ok(
            json!({"format":"rigzen.source-comparison","version":1,"offline_only":true,
            "evidence":"native_files","definition_sha256":built.report["definition_sha256"],
            "settings_match":changes.total==0,"sections":sections,
            "difference_count":changes.total,"truncated":changes.rows.len()<changes.total,
            "differences":changes.rows,"identity_fields_compared":false,"pairings":self.pairings,
            "save_verified":false,"recall_cause_verified":false,"hardware_ready":false,
            "blockers":built.report["blockers"]}),
        )
    }
}
