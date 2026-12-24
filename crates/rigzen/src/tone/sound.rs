//! Settings-only bridge for a single existing QC journal. Use the original
//! editors for fresh observations, hardware authorization and replay.
use super::*;
use rigzen_core::sound::session::live::{Binding, Editor, Intent, Preview};
use std::{sync::Arc, time::Instant};

enum Attached {
    Registered(device::Editor, Option<Tone>),
    Catalog(
        Box<catalog_device::Editor>,
        Arc<Catalog>,
        Option<tone::Draft>,
    ),
}

pub(crate) fn attach(
    dir: PathBuf,
    id: String,
    catalog: Option<&Path>,
    library: Option<&Path>,
    evidence: Vec<PathBuf>,
    isolation: rigzen_core::qc::sweep::Isolation,
) -> Result<(Binding, Box<dyn Editor>)> {
    let mut editor = if let Some(catalog) = verified_snapshot(catalog, library, evidence)? {
        let book = Arc::new(catalog);
        let permissions = catalog_device::Permissions {
            allow_inserts: false,
            allow_structure: false,
            allow_routing: false,
        };
        let editor = catalog_device::Editor::attach(dir, id, book.clone(), isolation, permissions)?;
        Attached::Catalog(Box::new(editor), book, None)
    } else {
        Attached::Registered(device::Editor::attach(dir, id, false)?.0, None)
    };
    let prior = editor.accept(None)?;
    Ok((Binding::Qc(prior), Box::new(editor)))
}

impl Editor for Attached {
    fn preview(&mut self, intent: Intent<'_>) -> Result<Preview> {
        let Intent::Qc(edits) = intent else {
            anyhow::bail!("expected a QC sound")
        };
        let plan = match self {
            Self::Registered(editor, pending) => {
                let current = editor.current();
                let next = if edits.is_empty() {
                    current.clone()
                } else {
                    current.revise_working(&edits)?
                };
                let plan = editor.preview(&next)?;
                *pending = Some(next);
                plan
            }
            Self::Catalog(editor, book, pending) => {
                let current = editor.current();
                let next = if edits.is_empty() {
                    current.clone()
                } else {
                    current.revise_many(book, &edits)?
                };
                let plan = editor.preview(&next)?;
                *pending = Some(next);
                plan
            }
        };
        Ok(Preview::qc(plan))
    }

    fn apply(&mut self, id: &str, expires: Instant) -> Result<Value> {
        match self {
            Self::Registered(editor, pending) => {
                editor.expires = editor.expires.min(expires);
                editor.apply(&pending.take().context("missing QC preview")?, id)
            }
            Self::Catalog(editor, _, pending) => {
                editor.expires = editor.expires.min(expires);
                editor.apply(&pending.take().context("missing catalog preview")?, id)
            }
        }
    }

    fn accept(&mut self, review_id: Option<&str>) -> Result<String> {
        ensure!(review_id.is_none(), "unexpected QC program review");
        let result = match self {
            Self::Registered(editor, _) => editor.resolve(&editor.current().id()?)?,
            Self::Catalog(editor, _, _) => editor.resolve(&editor.current().id()?)?,
        };
        result
            .yaml
            .context("this working grid cannot be represented by an independent QC definition")
    }
}
