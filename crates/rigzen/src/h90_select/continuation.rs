//! Local sibling names are lookup hints only. The exact journal contents,
//! never a path or chosen nonce, establish a new one-shot selection ID.
use super::*;
use crate::h90_live;
use rigzen_core::h90::{
    install::{ClosedLibraryReturn, RecallObservation, RecordedRecall},
    tone::NativeDraft,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
mod incomplete;

const LINK: &str = "previous-audition.json";
const MAX_CYCLES: usize = 16;

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Link {
    selection: String,
    history: Vec<String>,
    returned: String,
}

pub(super) struct Continuation {
    root: PathBuf,
    link: Link,
    pub(super) proof: ClosedLibraryReturn,
}

fn parent(path: &Path) -> Result<PathBuf> {
    let full = std::path::absolute(path)?;
    Ok(full
        .parent()
        .context("missing H90 journal parent")?
        .canonicalize()?)
}

fn name(path: &Path) -> Result<&str> {
    path.file_name()
        .and_then(|n| n.to_str())
        .filter(|n| {
            !n.is_empty()
                && !n.ends_with('.')
                && n.trim() == *n
                && !n
                    .chars()
                    .any(|c| c.is_control() || matches!(c, '/' | '\\' | ':'))
        })
        .context("invalid H90 sibling journal name")
}

fn sibling(root: &Path, path: &Path) -> Result<String> {
    let child = name(path)?;
    ensure!(
        path.symlink_metadata()?.is_dir()
            && parent(path)? == root
            && path.canonicalize()? == root.join(child),
        "use original sibling H90 journals under the same attempt marker parent"
    );
    Ok(child.into())
}

fn child(root: &Path, label: &str) -> Result<PathBuf> {
    ensure!(
        name(Path::new(label))? == label,
        "invalid H90 journal reference"
    );
    let dir = root.join(label);
    sibling(root, &dir)?;
    Ok(dir)
}

fn marker(dir: &Path, log: &RecallObservation) -> Result<Vec<u8>> {
    let intent: Value = serde_json::from_slice(&log.intent)?;
    let id = intent["selection_id"]
        .as_str()
        .context("missing H90 selection ID")?;
    ensure!(
        id.len() == 64 && id.bytes().all(|c| c.is_ascii_hexdigit()),
        "invalid H90 selection claim"
    );
    let claim = archive::member(&parent(dir)?, &format!("h90-select-{id}.attempt.json"))?;
    ensure!(
        claim == log.intent,
        "missing or changed H90 selection attempt"
    );
    Ok(claim)
}

fn leg(dir: &Path) -> Result<RecordedRecall> {
    let intent: Value = serde_json::from_slice(&archive::member(dir, "intent.json")?)?;
    let slot: u8 = serde_json::from_value(intent["slot"].clone())?;
    ensure!((1..=99).contains(&slot), "invalid H90 selection position");
    let (log, feedback) = rig_install::recorded_recall(dir, slot)?;
    marker(dir, &log)?;
    h90_live::require_recall_feedback(&feedback)?;
    ensure!(
        std::fs::read_dir(dir)?.count() == 5 + usize::from(Link::from_dir(dir)?.is_some()),
        "unexpected H90 selection journal members"
    );
    h90_live::recorded(dir, log)
}

/// Discard must start at a fully witnessed outward selection with its
/// original claim. Keep the exercise and its claim in the same directory.
pub(crate) fn position_origin(selection: &Path, history: &[PathBuf], last: &Path) -> Result<()> {
    let root = parent(selection)?;
    sibling(&root, selection)?;
    leg(selection)?;
    for dir in history.iter().map(PathBuf::as_path).chain([last]) {
        sibling(&root, dir)?;
    }
    Ok(())
}

pub(super) fn position_claim(
    selection: &Path,
    preview: &Value,
    out: Option<&Path>,
    verify: Option<&Path>,
) -> Result<()> {
    let root = parent(selection)?;
    if let Some(dir) = verify {
        sibling(&root, dir)?;
        leg(dir)?;
    } else {
        if let Some(dir) = out {
            name(dir)?;
            ensure!(
                parent(dir)? == root,
                "keep the H90 return by its original attempt claims"
            );
        }
        Continuation::unclaimed_at(&root, preview)?;
    }
    Ok(())
}

impl Link {
    fn from_dir(dir: &Path) -> Result<Option<Self>> {
        let intent: Value = serde_json::from_slice(&archive::member(dir, "intent.json")?)?;
        if intent["library_save"].get("after_return").is_none() {
            ensure!(
                !dir.join(LINK).try_exists()?,
                "unexpected H90 continuation record"
            );
            return Ok(None);
        }
        let bytes = archive::member(dir, LINK)?;
        let link: Self = serde_json::from_slice(&bytes)?;
        ensure!(
            bytes == serde_json::to_vec_pretty(&link)?
                && link.history.len() <= h90_live::MAX_HISTORY,
            "changed H90 continuation record"
        );
        Ok(Some(link))
    }

    fn close(
        &self,
        draft: &NativeDraft,
        root: &Path,
        previous: Option<&ClosedLibraryReturn>,
    ) -> Result<ClosedLibraryReturn> {
        let dir = child(root, &self.selection)?;
        let first = leg(&dir)?;
        let back = leg(&child(root, &self.returned)?)?;
        let history = self
            .history
            .iter()
            .map(|v| child(root, v))
            .collect::<Result<Vec<_>>>()?;
        let restored = h90_live::prior_restoration(draft, &first.log, &dir, &history, previous)?;
        draft.closed_library_return(&first, &back, restored.as_ref(), previous)
    }
}

impl Continuation {
    fn resolve(root: PathBuf, link: Link, draft: &NativeDraft) -> Result<Self> {
        let mut chain = vec![link.clone()];
        let mut seen = BTreeSet::new();
        loop {
            let prior = chain.last().context("missing prior H90 selection")?;
            ensure!(
                chain.len() <= MAX_CYCLES
                    && prior.history.len() <= h90_live::MAX_HISTORY
                    && std::iter::once(&prior.selection)
                        .chain(&prior.history)
                        .chain([&prior.returned])
                        .all(|n| seen.insert(n.to_lowercase())),
                "repeated or excessive H90 journal references"
            );
            let Some(earlier) = Link::from_dir(&child(&root, &prior.selection)?)? else {
                break;
            };
            chain.push(earlier);
        }
        let mut proof = None;
        for record in chain.iter().rev() {
            proof = Some(record.close(draft, &root, proof.as_ref())?);
        }
        Ok(Self {
            root,
            link,
            proof: proof.context("missing H90 return")?,
        })
    }

    pub(super) fn inputs(args: &Select, draft: &NativeDraft) -> Result<Option<Self>> {
        if let Some(back) = &args.after_return {
            let root = parent(back)?;
            let link = Link {
                selection: sibling(
                    &root,
                    args.previous_selection
                        .as_deref()
                        .context("missing prior H90 selection")?,
                )?,
                history: args
                    .previous_history
                    .iter()
                    .map(|dir| sibling(&root, dir))
                    .collect::<Result<_>>()?,
                returned: sibling(&root, back)?,
            };
            return Ok(Some(Self::resolve(root, link, draft)?));
        }
        let Some(dir) = args.return_trial.as_ref().or(args.verify.as_ref()) else {
            return Ok(None);
        };
        Self::read(draft, dir)
    }

    fn read(draft: &NativeDraft, dir: &Path) -> Result<Option<Self>> {
        let Some(link) = Link::from_dir(dir)? else {
            return Ok(None);
        };
        let bound = Self::resolve(parent(dir)?, link, draft)?;
        bound.check(dir, false)?;
        Ok(Some(bound))
    }

    pub(super) fn check(&self, dir: &Path, returning: bool) -> Result<()> {
        sibling(&self.root, dir)?;
        let leg = leg(dir)?;
        let intent: Value = serde_json::from_slice(&leg.log.intent)?;
        ensure!(
            if returning {
                intent["library_trial"] == "return" && Link::from_dir(dir)?.is_none()
            } else {
                intent["library_trial"] == "recall"
                    && Link::from_dir(dir)?.as_ref() == Some(&self.link)
            },
            "H90 selection does not match the reviewed audition chain"
        );
        Ok(())
    }

    pub(super) fn destination(&self, out: &Path) -> Result<()> {
        name(out)?;
        ensure!(
            parent(out)? == self.root,
            "keep the new H90 journal beside its original attempt claims"
        );
        Ok(())
    }

    pub(super) fn unclaimed(&self, preview: &Value) -> Result<()> {
        Self::unclaimed_at(&self.root, preview)
    }

    fn unclaimed_at(root: &Path, preview: &Value) -> Result<()> {
        let id = preview["selection_id"]
            .as_str()
            .context("missing H90 selection ID")?;
        let claim = root.join(format!("h90-select-{id}.attempt.json"));
        ensure!(
            matches!(claim.symlink_metadata(), Err(err) if err.kind() == std::io::ErrorKind::NotFound),
            "previous H90 selection attempt recorded. Inspect state without resending"
        );
        Ok(())
    }

    #[cfg(windows)]
    pub(super) fn record(&self, out: &Path, draft: &NativeDraft) -> Result<()> {
        sibling(&self.root, out)?;
        let checked = Self::resolve(self.root.clone(), self.link.clone(), draft)?;
        ensure!(checked.proof == self.proof, "previous H90 return changed");
        let bytes = serde_json::to_vec_pretty(&self.link)?;
        crate::write_new(&out.join(LINK), &bytes)?;
        ensure!(
            archive::member(out, LINK)? == bytes,
            "H90 continuation record changed"
        );
        Ok(())
    }
}

pub(crate) fn has_previous(dir: &Path) -> Result<bool> {
    Ok(Link::from_dir(dir)?.is_some())
}

pub(crate) fn previous(
    draft: &NativeDraft,
    first: &RecallObservation,
    dir: &Path,
) -> Result<Option<ClosedLibraryReturn>> {
    let Some(bound) = Continuation::read(draft, dir)? else {
        return Ok(None);
    };
    marker(dir, first)?;
    Ok(Some(bound.proof))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_single_sibling_names_can_be_resolved() {
        let root = std::env::current_dir().unwrap();
        for bad in [
            "", ".", "..", "x/..", "x/../y", "x/y", "x\\y", "c:x", "/x", "x.", "x ", "x\n",
        ] {
            assert!(child(&root, bad).is_err(), "{bad:?}");
        }
        assert!(
            serde_json::from_str::<Link>(
                r#"{"selection":"out","returned":"back","history":[],"nonce":"new"}"#
            )
            .is_err()
        );
        assert!(
            serde_json::from_str::<Link>(
                r#"{"selection":"out","returned":"back","history":[],"history":["more"]}"#
            )
            .is_err()
        );
    }
}
