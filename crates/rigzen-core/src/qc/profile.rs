//! Firmware-specific declarations shared by discovery, drafts and trials.
//! Only the built-in profile can establish the scope of a reviewed operation.
//! Validation is independent of the active process profile.
use super::{
    assets::Kind,
    models::{Control, Registry},
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

const MODELS: &str = include_str!("models.json");
const CATALOG_RULES: &str = include_str!("catalog_rules.json");

pub(crate) const DEFAULTS: &[(&str, &str)] =
    &[("models", MODELS), ("catalog_rules", CATALOG_RULES)];

pub(crate) fn validate(sections: &BTreeMap<String, &'static str>) -> Result<()> {
    ensure!(
        sections.len() == DEFAULTS.len(),
        "unexpected QC profile sections"
    );
    let models = sections.get("models").context("missing QC models")?;
    let rules = sections
        .get("catalog_rules")
        .context("missing QC catalog rules")?;
    let rules: Rules = serde_json::from_str(rules).context("invalid QC catalog rules")?;
    rules.validate(&serde_json::from_str(CATALOG_RULES)?)?;
    Registry::parse(models)?.check_profile(&Registry::parse(MODELS)?, &rules)
}

pub(super) static RULES: LazyLock<Rules> = LazyLock::new(|| {
    serde_json::from_str(crate::device_profile::section("qc", "catalog_rules"))
        .expect("validated QC catalog rules")
});

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Rules {
    version: u8,
    firmware: &'static str,
    pub ordinary_categories: Vec<u32>,
    excluded_models: Vec<Exclusion>,
    protected_controls: Vec<&'static str>,
    implicit_units: Vec<&'static str>,
    pub asset_loaders: Vec<Loader>,
    external_io: Vec<ExternalIo>,
    pub cabinet: Cabinet,
    pub cabinet_polarity: Option<CabinetPolarity>,
    pub parametric_eq: ParametricEq,
    pub looper_menus: [Menu; 8],
    pub multivoicer: Multivoicer,
    pub effects: Effects,
}

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Effects {
    pub models: BTreeMap<u32, EffectModel>,
    pub shapes: Vec<EffectShape>,
    pub sync_groups: BTreeMap<u32, SyncGroup>,
    #[serde(default)]
    pub parent_switches: BTreeMap<u32, ParentSwitch>,
    #[serde(default)]
    pub alternate_parents: BTreeMap<u32, ParentSwitch>,
    #[serde(default)]
    pub fixed_parents: BTreeMap<u32, FixedParents>,
}

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct FixedParents {
    pub count: usize,
    pub package: Option<[u32; 2]>,
    pub parents: BTreeMap<usize, FixedParent>,
}

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct FixedParent {
    pub name: String,
    pub steps: String,
    pub initial: bool,
    pub controls: BTreeMap<usize, String>,
}

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct EffectModel {
    pub count: usize,
    pub parent: Option<u32>,
    pub package: Option<[u32; 2]>,
    // Parameter index maps to a reviewed shape and its displayed default.
    pub controls: BTreeMap<usize, (usize, f64)>,
}

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct EffectShape {
    pub name: String,
    pub kind: String,
    pub fields: BTreeMap<String, String>,
    pub test: f64,
    #[serde(default)]
    pub decimal_skew: bool,
}

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct ParentSwitch {
    #[serde(default)]
    pub metadata: BTreeMap<String, String>,
    pub count: usize,
    pub index: usize,
    pub name: String,
    pub steps: String,
    pub initial: String,
    pub package: Option<[u32; 2]>,
    #[serde(default)]
    pub hidden_children: bool,
    // A second gate on some delay settings. It must stay shared.
    pub fixed_sync: Option<usize>,
    pub selector: Option<ParentSelector>,
    // A dependent selector with its own read-only children.
    pub nested: Option<NestedSelector>,
    pub controls: BTreeMap<usize, PreservedField>,
}

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct NestedSelector {
    pub index: usize,
    pub steps: String,
    pub initial: String,
    pub child_steps: BTreeMap<usize, String>,
}

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct ParentSelector {
    pub kind: String,
    pub child_steps: BTreeMap<usize, String>,
}

// Name, native type, exact toggleOn and toggleOff declarations. These
// addresses must remain shared for the separate SYNC assignment.
pub(super) type PreservedField = (String, String, Option<String>, Option<String>);
#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct SyncGroup {
    #[serde(default)]
    pub metadata: BTreeMap<String, String>,
    pub count: usize,
    pub index: usize,
    pub parent: Option<u32>,
    pub package: Option<[u32; 2]>,
    pub controls: BTreeMap<usize, PreservedField>,
}

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Exclusion {
    id: u32,
    reason: &'static str,
}

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct MeasuredPair {
    pub model: u32,
    pub parent: u32,
    pub parameters: usize,
    pub index: usize,
}

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Loader {
    pub id: u32,
    pub kind: Kind,
    pub channels: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExternalIo {
    id: u32,
    name: &'static str,
    sends: Vec<u8>,
    returns: Vec<u8>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ParametricEq {
    pub min_symbol: &'static str,
    pub max_symbol: &'static str,
    pub min_db: f64,
    pub max_db: f64,
    pub steps: u32,
    pub increment_db: f64,
    pub models: Vec<EqModel>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct EqModel {
    pub id: u32,
    pub name: &'static str,
    pub bands: usize,
}

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct CabinetPolarity {
    // Each allowed model maps to its complete set of inherited overrides.
    pub models: BTreeMap<u32, Vec<usize>>,
    pub parent: u32,
    pub package: [u32; 2],
    pub parameters: usize,
    pub indices: [usize; 2],
    pub fields: BTreeMap<String, String>,
    pub room_switches: [usize; 2],
    pub room_distances: [usize; 2],
    pub mode: usize,
}

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Cabinet {
    pub factory_selector: FactorySelector,
    pub hidden_room: HiddenRoom,
    pub mic_bypass_indices: [usize; 2],
    pub mic_level_indices: [usize; 2],
    pub level_defaults: BTreeMap<u32, [f32; 2]>,
    pub min_symbol: &'static str,
    pub max_symbol: &'static str,
    pub skew: f64,
    pub working_db: [i8; 2],
    pub room_switches: [RoomSwitches; 2],
    pub ir_size: Menu,
}

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct FactorySelector {
    pub measured_pair: MeasuredPair,
    pub name: &'static str,
    pub kind: &'static str,
    pub indices: [usize; 2],
    pub fields: BTreeMap<String, String>,
}

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'static"))]
pub(super) struct HiddenRoom {
    pub parents: [CabinetParent; 2],
    pub plugins: Vec<CabinetPlugin>,
    pub mode: RoomMode,
    pub lite_loaders: [u32; 4],
    pub cabinet_start: usize,
    pub loader_start: usize,
    pub loader_low_pass: u32,
    pub numeric: [RoomNumber; 4],
    pub size: Menu,
    pub size_override: Menu,
}

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct CabinetParent {
    pub id: u32,
    pub plugin: u32,
    pub sku: u32,
    pub mix: u32,
}

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct CabinetPlugin {
    pub plugin: u32,
    pub sku: u32,
    pub ids: Vec<u32>,
    #[serde(default)]
    pub room_size: bool,
}

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct RoomMode {
    pub index: usize,
    pub name: &'static str,
    pub kind: &'static str,
    pub default: &'static str,
    pub fields: BTreeMap<String, String>,
}

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct RoomNumber {
    pub name: &'static str,
    pub unit: &'static str,
    pub min: u32,
    pub max: u32,
    pub steps: u32,
    pub skew: Option<f32>,
    pub default: u32,
    pub test: u32,
}

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'static"))]
pub(super) struct RoomSwitches {
    pub parameters: usize,
    pub left: usize,
    pub right: usize,
    pub mic_only_scenes: Option<RoomLevelPair>,
}

// A reviewed exclusion for both channels. Attribute strings are compared
// verbatim against the resolved declaration, including empty values.
#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct RoomLevelPair {
    pub indices: [usize; 2],
    pub labels: [&'static str; 2],
    pub kind: &'static str,
    pub default: &'static str,
    pub fields: BTreeMap<String, String>,
}

impl RoomSwitches {
    fn valid_scene_exclusion(&self) -> bool {
        let Some(pair) = &self.mic_only_scenes else {
            return true;
        };
        let switches = [self.left, self.right];
        unique(switches.into_iter().chain(pair.indices))
            && switches
                .into_iter()
                .zip(pair.indices)
                .all(|(switch, level)| {
                    switch.checked_add(1) == Some(level) && level < self.parameters
                })
            && unique(pair.labels)
            && pair.labels.into_iter().all(label)
            && pair.kind == "float"
            && pair.default.parse::<f64>().is_ok_and(f64::is_finite)
            && pair.fields.keys().map(String::as_str).eq([
                "max",
                "min",
                "skew",
                "toggleOff",
                "toggleStep",
                "units",
            ])
            && pair.fields["toggleOff"].is_empty()
            && pair.fields["toggleStep"] == "0"
    }
}

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Menu {
    pub index: usize,
    pub name: &'static str,
    pub kind: &'static str,
    pub default: u8,
    pub labels: &'static str,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Multivoicer {
    pub voicing: &'static str,
    pub interval_indices: [usize; 4],
    pub active_indices: [usize; 4],
    pub intervals: [Interval; 4],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'static"))]
pub(super) struct Interval {
    pub initial: (usize, &'static str),
    pub selected: (usize, &'static str),
}

fn label(s: &str) -> bool {
    !s.is_empty()
        && s.trim() == s
        && s.len() <= 128
        && !s.contains(',')
        && !s.chars().any(char::is_control)
}

fn unique<T: Ord>(items: impl IntoIterator<Item = T>) -> bool {
    let mut seen = BTreeSet::new();
    items.into_iter().all(|item| seen.insert(item))
}

impl Rules {
    fn validate(&self, reviewed: &Self) -> Result<()> {
        ensure!(
            self.version == 1 && self.firmware == crate::firmware::COROS,
            "unsupported QC catalog rules version or firmware"
        );
        ensure!(
            self.effects.models == reviewed.effects.models
                && self.effects.shapes == reviewed.effects.shapes
                && self.effects.sync_groups == reviewed.effects.sync_groups
                && self
                    .effects
                    .parent_switches
                    .iter()
                    .all(|(id, rule)| reviewed.effects.parent_switches.get(id) == Some(rule))
                && self
                    .effects
                    .alternate_parents
                    .iter()
                    .all(|(id, rule)| reviewed.effects.alternate_parents.get(id) == Some(rule))
                && self.effects.fixed_parents.iter().all(|(id, rule)| reviewed
                    .effects
                    .fixed_parents
                    .get(id)
                    == Some(rule)),
            "unreviewed QC effect, SYNC or parent switch profile"
        );
        // Offline profiles may restrict the catalog further. They cannot
        // turn a protected control or special category into a scalar edit.
        ensure!(
            !self.ordinary_categories.is_empty()
                && unique(&self.ordinary_categories)
                && self
                    .ordinary_categories
                    .iter()
                    .all(|c| reviewed.ordinary_categories.contains(c))
                && unique(self.excluded_models.iter().map(|m| m.id))
                && self.excluded_models.iter().all(|m| m.id > 0
                    && label(m.reason)
                    && m.reason
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b == b'_'))
                && reviewed
                    .excluded_models
                    .iter()
                    .all(|m| self.excluded_models.contains(m))
                && unique(&self.protected_controls)
                && self
                    .protected_controls
                    .iter()
                    .all(|s| label(s) && *s == s.to_ascii_lowercase())
                && reviewed
                    .protected_controls
                    .iter()
                    .all(|s| self.protected_controls.contains(s)),
            "invalid QC catalog categories or exclusions"
        );
        ensure!(
            unique(&self.implicit_units)
                && self
                    .implicit_units
                    .iter()
                    .all(|u| reviewed.implicit_units.contains(u)),
            "invalid QC implicit units"
        );
        ensure!(
            self.cabinet == reviewed.cabinet
                && (self.cabinet_polarity.is_none()
                    || self.cabinet_polarity == reviewed.cabinet_polarity)
                && self
                    .cabinet
                    .room_switches
                    .iter()
                    .all(RoomSwitches::valid_scene_exclusion),
            "unreviewed QC cabinet addresses, scene exclusions or level scale"
        );
        // File generation, channel count and physical jack assignments must
        // still agree with the fixed encoders and the reviewed device.
        ensure!(
            self.asset_loaders == reviewed.asset_loaders
                && unique(self.asset_loaders.iter().map(|l| l.id))
                && self
                    .asset_loaders
                    .iter()
                    .all(|l| l.channels == 1 || (l.kind == Kind::Ir && l.channels == 2)),
            "unreviewed QC asset loader"
        );
        ensure!(
            self.external_io.len() == reviewed.external_io.len()
                && unique(self.external_io.iter().map(|j| j.name))
                && self
                    .external_io
                    .iter()
                    .zip(&reviewed.external_io)
                    .all(|(j, r)| label(j.name)
                        && (j.id, &j.sends, &j.returns) == (r.id, &r.sends, &r.returns)),
            "invalid QC external jack layout"
        );
        let eq = &self.parametric_eq;
        let reference = &reviewed.parametric_eq;
        ensure!(
            eq.min_symbol == reference.min_symbol
                && eq.max_symbol == reference.max_symbol
                && eq.min_db >= reference.min_db
                && eq.max_db <= reference.max_db
                && eq.min_db < 0.
                && eq.max_db == -eq.min_db
                && (3..=reference.steps).contains(&eq.steps)
                && eq.steps % 2 == 1
                && eq.increment_db >= reference.increment_db
                && eq.increment_db * f64::from(eq.steps - 1) == eq.max_db - eq.min_db
                && eq.models.len() == reference.models.len()
                && unique(eq.models.iter().map(|m| m.name))
                && eq
                    .models
                    .iter()
                    .zip(&reference.models)
                    .all(|(m, r)| label(m.name) && (m.id, m.bands) == (r.id, r.bands)),
            "invalid QC parametric EQ scale or model layout"
        );
        ensure!(
            unique(self.looper_menus.iter().map(|m| m.name)),
            "duplicate QC looper menu"
        );
        for (menu, original) in self.looper_menus.iter().zip(&reviewed.looper_menus) {
            let labels: Vec<_> = menu.labels.split(',').map(str::trim).collect();
            ensure!(
                menu.index == original.index
                    && menu.kind == original.kind
                    && menu.default == original.default
                    && label(menu.name)
                    && labels.len() == original.labels.split(',').count()
                    && labels.iter().all(|s| label(s))
                    && unique(&labels)
                    && usize::from(menu.default) < labels.len(),
                "invalid QC looper menu at {}",
                menu.index
            );
        }
        let v = &self.multivoicer;
        let old = &reviewed.multivoicer;
        ensure!(
            v.active_indices == old.active_indices
                && v.interval_indices == old.interval_indices
                && label(v.voicing)
                && v.voicing != "Off"
                && v.intervals
                    .iter()
                    .zip(&old.intervals)
                    .all(|(pair, original)| pair.initial.0 == original.initial.0
                        && pair.selected.0 == original.selected.0
                        && label(pair.initial.1)
                        && label(pair.selected.1)
                        && pair.initial.1 != pair.selected.1),
            "invalid QC Multivoicer group"
        );
        Ok(())
    }

    pub fn excluded(&self, id: u32) -> Option<&'static str> {
        self.excluded_models
            .iter()
            .find(|m| m.id == id)
            .map(|m| m.reason)
    }

    pub fn protected(&self, name: &str) -> bool {
        self.protected_controls
            .iter()
            .any(|s| name.trim().eq_ignore_ascii_case(s))
    }

    pub fn unit<'a>(&self, unit: &'a str) -> &'a str {
        if self.implicit_units.contains(&unit) {
            ""
        } else {
            unit
        }
    }

    // Validation and authoring must render the same keys. A native trailer
    // is present after the named controls even for a fully known layout.
    pub fn setting_key(&self, fields: &[Control], index: usize) -> String {
        let Some(c) = fields.get(index) else {
            return format!("native [{index}]");
        };
        let mut key = c.name.to_owned();
        if fields.iter().filter(|p| p.name == c.name).count() > 1 {
            key.push_str(&format!(" [{index}]"));
        }
        if let Some(r) = c.range().filter(|r| !self.unit(r.unit).is_empty()) {
            key.push_str(&format!(" ({})", r.unit));
        }
        key
    }

    pub fn loader(&self, id: u32) -> Result<&Loader> {
        self.asset_loaders
            .iter()
            .find(|l| l.id == id)
            .with_context(|| format!("model {id} has no known local asset selector"))
    }

    pub fn external_jacks(&self, id: u32, name: &str) -> Option<(&[u8], &[u8])> {
        let model = self
            .external_io
            .iter()
            .find(|m| m.id == id && m.name == name)?;
        Some((&model.sends, &model.returns))
    }
}

#[cfg(test)]
mod tests;
