//! Versioned, declarative device data. Registry readers borrow one immutable
//! selection for the lifetime of a CLI command or an MCP server.
use crate::{digest, firmware, h90, qc};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    sync::{Mutex, OnceLock},
};

pub mod compare;
pub mod migrate;

const FORMAT: &str = "rigzen.device-profile";
pub const DEVICES: [&str; 2] = ["qc", "h90"];
type Sections = BTreeMap<String, &'static str>;
type Defaults = &'static [(&'static str, &'static str)];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceProfile {
    pub format: String,
    pub version: u8,
    pub device: String,
    pub firmware: String,
    pub revision: u32,
    pub sections: BTreeMap<String, Value>,
}

fn declarations(device: &str) -> Result<(&'static str, Defaults)> {
    match device {
        "qc" => Ok((firmware::COROS, qc::profile::DEFAULTS)),
        "h90" => Ok((firmware::H90, h90::profile::DEFAULTS)),
        _ => bail!("device must be qc or h90"),
    }
}

pub fn strict_json(bytes: &[u8]) -> Result<Value> {
    crate::check_size(bytes)?;
    let crate::source::strict::Unique(value) = serde_json::from_slice(bytes)?;
    Ok(value)
}

pub fn embedded(device: &str) -> Result<DeviceProfile> {
    let (firmware, defaults) = declarations(device)?;
    Ok(DeviceProfile {
        format: FORMAT.into(),
        version: 1,
        device: device.into(),
        firmware: firmware.into(),
        revision: serde_json::from_value(
            strict_json(include_bytes!("device_profile/revisions.json"))?[device].clone(),
        )?,
        sections: defaults
            .iter()
            .map(|&(key, text)| Ok((key.into(), strict_json(text.as_bytes())?)))
            .collect::<Result<_>>()?,
    })
}

/// Parse a full file, even when its target firmware is only for offline review.
pub fn parse(bytes: &[u8]) -> Result<DeviceProfile> {
    let profile: DeviceProfile = serde_json::from_value(strict_json(bytes)?)?;
    profile.validate()?;
    Ok(profile)
}

// Device registries borrow strings from their JSON documents. Intern the
// canonical sections once, including validation of a proposed replacement.
// Never give an unbounded number of documents process lifetime.
#[derive(Default)]
struct Pool {
    entries: HashSet<&'static str>,
    bytes: usize,
}
fn intern(text: String) -> Result<&'static str> {
    static POOL: Mutex<Option<Pool>> = Mutex::new(None);
    let mut slot = POOL
        .lock()
        .map_err(|_| anyhow::anyhow!("profile pool unavailable"))?;
    let pool = slot.get_or_insert_with(Pool::default);
    if let Some(&s) = pool.entries.get(text.as_str()) {
        return Ok(s);
    }
    ensure!(
        pool.bytes + text.len() <= 4 * crate::MAX_INPUT_BYTES && pool.entries.len() < 2048,
        "too many distinct profile sections for one process"
    );
    pool.bytes += text.len();
    let s: &'static str = text.leak();
    pool.entries.insert(s);
    Ok(s)
}

impl DeviceProfile {
    /// Content identity independent of indentation and JSON object key order.
    pub fn sha256(&self) -> String {
        digest(&serde_json::to_vec(self).expect("profile consists only of JSON values"))
    }

    fn checked(&self) -> Result<Sections> {
        ensure!(
            self.format == FORMAT && self.version == 1 && self.revision > 0,
            "invalid profile format, version or revision"
        );
        let (supported, defaults) = declarations(&self.device)?;
        let version = self
            .firmware
            .strip_suffix("-beta")
            .unwrap_or(&self.firmware);
        let components = version.split('.').count();
        ensure!(
            (components == 3 || (self.device == "h90" && components == 4))
                && version
                    .split('.')
                    .all(|p| p.len() <= 5 && p.parse::<u16>().is_ok_and(|v| v.to_string() == p)),
            "expected an exact firmware version, optionally suffixed -beta"
        );
        ensure!(
            self.sections.len() == defaults.len(),
            "missing or unexpected profile sections"
        );
        crate::check_size(&serde_json::to_vec(self)?)?;
        let mut sections = Sections::new();
        for &(key, text) in defaults {
            let mut data = self
                .sections
                .get(key)
                .with_context(|| format!("missing section {key}"))?
                .clone();
            // A candidate must agree internally. Apply current structural checks
            // to a *copy*. Its real target remains in the digest and every report.
            if strict_json(text.as_bytes())?.get("firmware").is_some() {
                ensure!(
                    data.get("firmware").and_then(Value::as_str) == Some(&self.firmware),
                    "firmware mismatch in {key}"
                );
                data["firmware"] = json!(supported);
            }
            sections.insert(key.to_owned(), intern(serde_json::to_string(&data)?)?);
        }
        if self.device == "qc" {
            qc::profile::validate(&sections)?;
        } else {
            h90::profile::validate(&sections)?;
        }
        Ok(sections)
    }

    pub fn validate(&self) -> Result<()> {
        self.checked().map(drop)
    }

    pub fn require_current(&self) -> Result<()> {
        ensure!(
            self.firmware == declarations(&self.device)?.0,
            "firmware {} is for offline comparison and migration only",
            self.firmware
        );
        Ok(())
    }

    // After full validation, a model display rename or a new in-range
    // starting value for an existing H90 control may use the same reviewed
    // operations. Compare *every* other declaration, including permissions,
    // units, positions, identities, dependencies, and evidence.
    pub(crate) fn reviewed_bindings(&self, baseline: &Self) -> bool {
        if self.firmware != baseline.firmware || self.device != baseline.device {
            return false;
        }
        if self.sections == baseline.sections {
            return true;
        }
        let mut expected = baseline.sections.clone();
        let Some(models) = expected.get_mut("models") else {
            return false;
        };
        let (table, key) = if self.device == "qc" {
            ("models", "name")
        } else {
            ("algorithms", "initial")
        };
        let Some(rows) = models[table].as_array_mut() else {
            return false;
        };
        for (i, old) in rows.iter_mut().enumerate() {
            let new = &self.sections["models"][table][i];
            if self.device == "qc" {
                old[key] = new[key].clone();
            } else if let Some(settings) = old.get_mut(key).and_then(Value::as_object_mut) {
                for (field, value) in settings {
                    if let Some(replacement) = new[key].get(field) {
                        *value = replacement.clone();
                    }
                }
            }
        }
        expected == self.sections
    }

    pub fn summary(&self) -> Result<Value> {
        self.validate()?;
        let baseline = embedded(&self.device)?;
        let changed: Vec<_> = self
            .sections
            .iter()
            .filter(|(k, v)| baseline.sections.get(*k) != Some(*v))
            .map(|(k, _)| k)
            .collect();
        Ok(json!({
            "format":"rigzen.device-profile-summary","version":1,"profile_format":self.format, "profile_version":self.version, "device":self.device,
            "firmware":self.firmware,"revision":self.revision,"sha256":self.sha256(),
            "sections":self.sections.keys().collect::<Vec<_>>(), "changed_sections":changed,
            "runtime_compatible":self.firmware == baseline.firmware,
            "requires_offline":!self.reviewed_bindings(&baseline),
            "hardware_authorized":false, "device_writes":0
        }))
    }
}

struct Loaded {
    profile: DeviceProfile,
    sections: Sections,
    offline: bool,
}

type Selection = BTreeMap<String, Loaded>;
static ACTIVE: OnceLock<Selection> = OnceLock::new();

fn selection() -> &'static Selection {
    ACTIVE.get_or_init(Selection::new)
}

/// Validate both devices before publishing either. Registry access also
/// freezes the selection, so a late switch cannot mix different tables.
pub fn activate(profiles: Vec<DeviceProfile>) -> Result<()> {
    let mut selected = Selection::new();
    for profile in profiles {
        profile.require_current()?;
        ensure!(
            !selected.contains_key(&profile.device),
            "duplicate device profile for {}",
            profile.device
        );
        let sections = profile.checked()?;
        let offline = !profile.reviewed_bindings(&embedded(&profile.device)?);
        selected.insert(
            profile.device.clone(),
            Loaded {
                profile,
                sections,
                offline,
            },
        );
    }
    ensure!(
        ACTIVE.set(selected).is_ok(),
        "device profiles already in use"
    );
    Ok(())
}

pub fn current(device: &str) -> Result<DeviceProfile> {
    match selection().get(device) {
        Some(loaded) => Ok(loaded.profile.clone()),
        None => embedded(device),
    }
}

pub fn status() -> Result<Value> {
    let mut profiles = Vec::new();
    for device in DEVICES {
        let mut summary = current(device)?.summary()?;
        summary["source"] = json!(if selection().contains_key(device) {
            "external"
        } else {
            "embedded"
        });
        if let Some(receipt) = crate::inventory::profile::qualification::receipt(device) {
            summary["qualification"] = receipt;
            summary["requires_offline"] = false.into();
        }
        profiles.push(summary);
    }
    Ok(json!({"profiles":profiles, "restart_required_to_switch":true, "device_writes":0}))
}

pub(crate) fn require_only_pending(device: &str) -> Result<()> {
    let mut unreviewed = selection().iter().filter(|(_, p)| p.offline);
    ensure!(
        unreviewed.next().is_some_and(|(name, _)| name == device) && unreviewed.next().is_none(),
        "qualify one pending device profile at a time"
    );
    Ok(())
}

/// Only the engine owns transport, permission and evidence decisions.
pub fn require_live() -> Result<()> {
    ensure!(
        !selection().iter().any(|(device, x)| x.offline
            && crate::inventory::profile::qualification::receipt(device).is_none()),
        "Unreviewed device bindings are offline only. Restart with reviewed built-in declarations for device operations"
    );
    Ok(())
}

pub(crate) fn section(device: &str, name: &str) -> &'static str {
    if let Some(loaded) = selection().get(device) {
        return loaded.sections[name];
    }
    declarations(device)
        .expect("known device")
        .1
        .iter()
        .find(|(key, _)| *key == name)
        .expect("known profile section")
        .1
}

pub fn schema(device: &str) -> Result<Value> {
    let (_, defaults) = declarations(device)?;
    let mut properties = serde_json::Map::new();
    for &(name, text) in defaults {
        let kind = if strict_json(text.as_bytes())?.is_array() {
            "array"
        } else {
            "object"
        };
        properties.insert(name.to_owned(), json!({"type":kind}));
    }
    let required: Vec<_> = properties.keys().cloned().collect();
    let pattern = if device == "qc" {
        r"^(0|[1-9][0-9]{0,4})(\.(0|[1-9][0-9]{0,4})){2}(-beta)?$"
    } else {
        r"^(0|[1-9][0-9]{0,4})(\.(0|[1-9][0-9]{0,4})){2,3}(-beta)?$"
    };
    Ok(json!({
        "$schema":"https://json-schema.org/draft/2020-12/schema",
        "title":format!("Rigzen {device} device profile v1"),
        "description":"Envelope schema. Use rigzen profiles validate for typed section and cross-reference checks.",
        "type":"object","additionalProperties":false,
        "required":["format","version","device","firmware","revision","sections"],
        "properties":{
            "format":{"const":FORMAT},"version":{"const":1},"device":{"const":device},
            "firmware":{"type":"string","pattern":pattern},
            "revision":{"type":"integer","minimum":1,"maximum":4294967295_u32},
            "sections":{"type":"object","required":required,"additionalProperties":false,"properties":properties}
        }
    }))
}

#[cfg(test)]
mod tests;
