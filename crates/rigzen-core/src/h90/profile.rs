//! Firmware-specific H90 declarations. Validation reads only the candidate
//! sections. Neither validation nor the registries need a device or library.
use super::{comparison::native_controls::Profiles, models::Book, tone};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{collections::BTreeMap, sync::LazyLock};

mod live;
#[cfg(test)]
mod tests;
pub(super) use live::{Exercise, Guarded, Live, ObjectGrid, ProbeKind, Selector};

const BUNDLED_MODELS: &str = include_str!("models.json");

pub(crate) const DEFAULTS: &[(&str, &str)] = &[
    ("models", BUNDLED_MODELS),
    ("display", include_str!("source/display.json")),
    (
        "display_working",
        include_str!("source/display_working.json"),
    ),
    (
        "display_objects",
        include_str!("source/display_objects.json"),
    ),
    (
        "native_profiles",
        include_str!("comparison/native_controls/profiles.json"),
    ),
    (
        "native_controls",
        include_str!("source/native_controls.json"),
    ),
    ("native_legacy", include_str!("source/native_legacy.json")),
    ("assignments", include_str!("source/assignments.json")),
    ("domains", include_str!("install/live_targets/domains.json")),
    (
        "menus",
        include_str!("comparison/native_controls/menus.json"),
    ),
    (
        "activation",
        include_str!("install/live_session/activation.json"),
    ),
];

#[derive(Clone, Copy)]
pub(super) enum Sections<'a> {
    Candidate(&'a BTreeMap<String, &'static str>),
    Active,
}

impl Sections<'_> {
    pub(super) fn read<T: Deserialize<'static>>(self, key: &str) -> Result<T> {
        let text = match self {
            Self::Candidate(map) => *map.get(key).with_context(|| format!("missing H90 {key}"))?,
            Self::Active => crate::device_profile::section("h90", key),
        };
        serde_json::from_str(text).with_context(|| format!("invalid H90 {key}"))
    }
}

pub(super) fn active<T: Deserialize<'static>>(key: &str) -> T {
    Sections::Active.read(key).expect("validated H90 section")
}

pub(super) static LIVE: LazyLock<Live> =
    LazyLock::new(|| Live::read(Sections::Active).expect("validated H90 working rules"));

pub(super) struct Catalog {
    pub book: Book,
    pub native: Profiles,
    pub live: Live,
}

pub(super) fn text(s: &str) -> bool {
    !s.trim().is_empty() && !s.chars().any(char::is_control)
}

pub(crate) fn validate(sections: &BTreeMap<String, &'static str>) -> Result<()> {
    ensure!(
        sections.len() == DEFAULTS.len(),
        "incomplete or unexpected H90 profile sections"
    );
    let input = Sections::Candidate(sections);
    let catalog = Catalog {
        book: input.read("models")?,
        native: input.read("native_profiles")?,
        live: Live::read(input)?,
    };
    catalog.book.validate()?;
    catalog
        .book
        .check_evidence(&serde_json::from_str(BUNDLED_MODELS)?)?;
    catalog.native.validate(&catalog.book)?;
    catalog.live.validate(&catalog.book, &catalog.native)?;
    tone::validate_profile(input, &catalog)
}
