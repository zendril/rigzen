//! Protocol profiles are exact releases. Preset provenance and effect layout
//! versions describe file contents, never the firmware of a connected device.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub const COROS: &str = "4.1.0";
pub const H90: &str = "1.13.3.91";

/// Target assumptions for an offline run. These do not authorize any I/O.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub coros: String,
    pub h90: String,
}

impl Default for Target {
    fn default() -> Self {
        Self {
            coros: COROS.into(),
            h90: H90.into(),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Assessment {
    format: &'static str,
    version: u8,
    target: Target,
    offline_only: bool,
    hardware_ready: bool,
    firmware_detected: bool,
    sections: BTreeMap<String, Value>,
    blockers: Vec<String>,
    rehearsal_supported: bool,
}

impl Assessment {
    pub fn require_supported(&self) -> Result<()> {
        ensure!(
            self.rehearsal_supported,
            "unsupported installation profile: {}",
            self.blockers.join(", ")
        );
        Ok(())
    }
}

// A Git revision can occupy one identity field. Do not fall back to the
// other field when there is a conflicting release, including a prerelease.
pub(crate) fn check_qc_identity(version: &str, app: &str) -> Result<()> {
    let mut matched = false;
    for raw in [version, app] {
        let value = raw.strip_prefix('v').unwrap_or(raw);
        if value == COROS {
            matched = true;
        } else {
            ensure!(
                !raw.contains('.') && !raw.trim_start().starts_with('v'),
                "only CorOS {COROS} is supported"
            );
        }
    }
    ensure!(matched, "only CorOS {COROS} is supported");
    Ok(())
}

fn triplet(value: &str) -> Option<[u16; 3]> {
    let mut parts = value.split('.');
    let mut out = [0; 3];
    for part in &mut out {
        let s = parts.next()?;
        *part = s.parse().ok()?;
        if s != part.to_string() {
            return None;
        }
    }
    parts.next().is_none().then_some(out)
}

pub(crate) fn check_qc_tags(tags: &Value) -> Result<bool> {
    let field = |k: &str| {
        tags[k]
            .as_str()
            .and_then(triplet)
            .context("invalid_version_tag")
    };
    let created = field("created")?;
    let modified = field("modified")?;
    let minimum = field("oldest_compatible")?;
    let target = triplet(COROS).unwrap();
    ensure!(
        created <= modified && minimum <= modified,
        "inconsistent_provenance"
    );
    ensure!(minimum <= target, "newer_minimum");
    ensure!(modified <= target, "unreviewed_downgrade");
    Ok(modified < target)
}

impl Target {
    pub(crate) fn source_review(
        &self,
        built: &Value,
        qc: Option<&crate::qc::source::Definition>,
    ) -> Assessment {
        self.assess(["qc", "h90", "manual_h90"].into_iter().map(|key| {
            let gaps = if key == "qc" {
                qc.map(|d| d.installation_layout_gaps()).unwrap_or_default()
            } else {
                vec![]
            };
            (key.to_owned(), &built["dependencies"][key], gaps)
        }))
    }

    /// Called only with sections from a validated and re-decoded build.
    pub(crate) fn assess<'a>(
        &self,
        sections: impl IntoIterator<Item = (String, &'a Value, Vec<String>)>,
    ) -> Assessment {
        let mut report = Assessment {
            format: "rigzen.firmware-review",
            version: 1,
            target: self.clone(),
            offline_only: true,
            hardware_ready: false,
            firmware_detected: false,
            sections: BTreeMap::new(),
            blockers: Vec::new(),
            rehearsal_supported: false,
        };
        for (key, deps, layout_gaps) in sections {
            let known_layout = layout_gaps.is_empty();
            if deps.is_null() {
                continue;
            }
            let mut issue = |reason: &str| report.blockers.push(format!("{key}.{reason}"));
            let status = if let Some(tags) = deps.get("firmware") {
                let supported = self.coros == COROS;
                if !supported {
                    issue("unsupported_coros");
                }
                if !known_layout {
                    issue("unverified_model_layout");
                }
                let treatment = match check_qc_tags(tags) {
                    Ok(true) => "preserve_older_metadata",
                    Ok(false) => "same_release",
                    Err(e) => {
                        issue(&e.to_string());
                        "blocked"
                    }
                };
                json!({
                    "device":"full_size_quad_cortex","profile":COROS,"profile_match":supported,
                    "provenance":tags,"source_to_profile":treatment,"rewrite_firmware_tags":false,
                    "model_layouts_recognized":known_layout,"layout_gaps":layout_gaps,"model_availability_verified":false,
                    "existing_protocol":if supported { vec!["snapshot","guarded_copy","guarded_live_edit","guarded_live_undo"] } else { vec![] },
                    "source_install_on_device":false
                })
            } else {
                let supported = self.h90 == H90;
                if !supported {
                    issue("unsupported_h90_firmware");
                }
                let algorithms = &deps["algorithm_versions"];
                let valid = algorithms.as_array().is_some_and(|a| {
                    !a.is_empty()
                        && a.iter().all(|row| {
                            crate::h90::models::BOOK
                                .algorithms
                                .iter()
                                .any(|model| row[0] == model.product && row[1] == model.version)
                        })
                });
                if !valid || !known_layout {
                    issue("unsupported_algorithm_layout");
                }
                json!({
                    "device":"h90","profile":H90,"profile_match":supported,
                    "algorithm_layouts":algorithms,"algorithm_availability_verified":false,
                    "existing_protocol":if supported {vec!["playlist_snapshot","target_identity_and_effects"]} else {vec![]},
                    "separate_experimental_creation":if supported && valid {
                        if algorithms.as_array().is_some_and(|rows|rows.iter().all(|row|row[0]=="com.eventide.h9.room")){
                            // Preserve existing Room-only plan fingerprints.
                            Some("windows_cli_room_v3_thru_series_requires_verified_stage")
                        }else{Some("windows_cli_reviewed_pair_series_requires_verified_stage")}
                    }else{None},
                    "source_install_on_device":false
                })
            };
            report.sections.insert(key, status);
        }
        if report.sections.is_empty() {
            report.blockers.push("empty_source".into());
        }
        report.rehearsal_supported = report.blockers.is_empty();
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_exact_qc_release_can_open_the_existing_protocol() {
        for (a, b) in [("v4.1.0", ""), ("abc123", COROS), (COROS, "d67c9b4")] {
            check_qc_identity(a, b).unwrap();
        }
        for rejected in [
            "4.2.0",
            "4.1.1",
            "4.1.0-rc1",
            "v4.1.0+beta",
            "4.01.0",
            "4.1",
            "4.1.0 ",
        ] {
            assert!(check_qc_identity(rejected, COROS).is_err());
            assert!(check_qc_identity("", rejected).is_err());
        }
        assert!(check_qc_identity("", "").is_err());
    }

    #[test]
    fn provenance_is_numeric_and_never_promotes_a_downgrade() {
        let tags =
            |c: &str, m: &str, f: &str| json!({"created":c,"modified":m,"oldest_compatible":f});
        assert!(check_qc_tags(&tags("2.0.0", "2.9.12", "2.9.12")).unwrap());
        assert!(!check_qc_tags(&tags("2.0.0", COROS, COROS)).unwrap());
        for row in [
            tags("2.0.0", "4.10.0", "2.0.1"),
            tags(COROS, "3.8.1", "3.8.0"),
            tags(COROS, COROS, "4.1.1"),
            tags("4.0", "4.1.0", "4.0.0"),
            tags("4.0.0", "4.1.0-rc", "4.0.0"),
        ] {
            assert!(check_qc_tags(&row).is_err());
        }
    }
}
