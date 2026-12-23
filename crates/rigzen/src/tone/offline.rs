//! Keep reviewed definitions and catalog drafts on their own validation paths.
use super::*;
use rigzen_core::tone::{Draft, DraftGrid};

pub(super) enum Recipe {
    Reviewed(Tone),
    Catalog(Draft),
}

impl Recipe {
    pub(super) fn parse(bytes: &[u8], mics: &MicMap, catalog: Option<&Catalog>) -> Result<Self> {
        match catalog {
            Some(c) => Ok(Self::Catalog(Draft::parse(bytes, c)?)),
            None => Ok(Self::Reviewed(Tone::parse_with_mics(bytes, mics)?)),
        }
    }
    pub(super) fn reviewed_definition(&self) -> Result<Value> {
        let Self::Catalog(draft) = self else {
            anyhow::bail!("request a reviewed definition only in offline catalog mode");
        };
        draft.reviewed_definition()
    }

    pub(super) fn reviewed(&self) -> Result<&Tone> {
        match self {
            Self::Reviewed(t) => Ok(t),
            Self::Catalog(_) => anyhow::bail!("a catalog draft requires a catalog session"),
        }
    }
    pub(super) fn draft(&self) -> Result<&Draft> {
        match self {
            Self::Catalog(draft) => Ok(draft),
            Self::Reviewed(_) => anyhow::bail!("expected a catalog definition"),
        }
    }
    pub(super) fn revise(
        &self,
        edits: &[Change],
        mics: &MicMap,
        catalog: Option<&Catalog>,
    ) -> Result<Self> {
        match self {
            Self::Reviewed(t) => Ok(Self::Reviewed(t.revise_many(edits, mics)?)),
            Self::Catalog(d) => Ok(Self::Catalog(
                d.revise_many(catalog.context("missing catalog")?, edits)?,
            )),
        }
    }
    pub(super) fn yaml(&self) -> Result<String> {
        match self {
            Self::Reviewed(t) => t.yaml(),
            Self::Catalog(d) => d.yaml(),
        }
    }
    pub(super) fn id(&self) -> Result<String> {
        match self {
            Self::Reviewed(t) => t.id(),
            Self::Catalog(d) => d.id(),
        }
    }
    pub(super) fn check(&self, target: Option<&[u8]>) -> Result<Value> {
        match self {
            Self::Reviewed(t) => t.check_against(target),
            Self::Catalog(d) => d.check(),
        }
    }
}

pub(super) enum Offline {
    Receiver(Simulation),
    Catalog(DraftGrid),
}

impl Offline {
    pub(super) fn open(doc: Option<&Value>, catalog: Option<&Catalog>) -> Result<Self> {
        match catalog {
            Some(c) => Ok(Self::Catalog(
                doc.map(|d| DraftGrid::restore(d, c))
                    .transpose()?
                    .unwrap_or_default(),
            )),
            None => {
                ensure!(
                    doc.is_none_or(|d| d["mode"] != "catalog_draft"),
                    "supply the original --catalog for this draft"
                );
                Ok(Self::Receiver(
                    doc.map(Simulation::restore)
                        .transpose()?
                        .unwrap_or_default(),
                ))
            }
        }
    }
    pub(super) fn current(&self) -> Result<Recipe> {
        match self {
            Self::Receiver(q) => Ok(Recipe::Reviewed(q.current()?.clone())),
            Self::Catalog(q) => Ok(Recipe::Catalog(q.current()?.clone())),
        }
    }
    pub(super) fn resolve(&self, expected: &str) -> Result<tone::Resolution> {
        match self {
            Self::Receiver(q) => q.resolve_sound(expected),
            Self::Catalog(q) => q.resolve_sound(expected),
        }
    }
    pub(super) fn preview(&self, recipe: &Recipe) -> Result<Value> {
        match (self, recipe) {
            (Self::Receiver(q), Recipe::Reviewed(t)) => q.preview(t),
            (Self::Catalog(q), Recipe::Catalog(d)) => q.preview(d),
            _ => anyhow::bail!("wrong simulation mode"),
        }
    }
    pub(super) fn apply(&mut self, recipe: &Recipe, id: Option<&str>) -> Result<Value> {
        match (self, recipe) {
            (Self::Receiver(q), Recipe::Reviewed(t)) => q.apply(t, id),
            (Self::Catalog(q), Recipe::Catalog(d)) => q.apply(d, id),
            _ => anyhow::bail!("wrong simulation mode"),
        }
    }
    pub(super) fn save(&mut self, recipe: &Recipe, catalog: Option<&Catalog>) -> Result<Value> {
        match (self, recipe) {
            (Self::Receiver(q), Recipe::Reviewed(t)) => q.save(t),
            (Self::Catalog(q), Recipe::Catalog(d)) => {
                q.save(d, catalog.context("missing catalog")?)
            }
            _ => anyhow::bail!("wrong simulation mode"),
        }
    }
    pub(super) fn simulate_turn(
        &mut self,
        at: &str,
        key: &str,
        scene: Option<char>,
        value: Value,
    ) -> Result<Value> {
        let Self::Receiver(q) = self else {
            anyhow::bail!("no manual adjustments in catalog draft mode")
        };
        q.simulate_turn(at, key, scene, value)
    }
    pub(super) fn status(&self) -> Result<Value> {
        match self {
            Self::Receiver(q) => q.status(),
            Self::Catalog(q) => q.snapshot(),
        }
    }
    pub(super) fn snapshot(&self) -> Result<Value> {
        match self {
            Self::Receiver(q) => q.snapshot(),
            Self::Catalog(q) => q.snapshot(),
        }
    }
}
