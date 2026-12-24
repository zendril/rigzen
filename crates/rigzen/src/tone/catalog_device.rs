//! A catalog session is separate from both draft simulation and the
//! registered-model editor. Only a verified journal can be attached.
use super::*;
use crate::stage;
use device::{check_steps, equal, interrupted, text_key, vacant};
use rigzen_core::{
    qc::{
        sweep::Isolation,
        wire::{CatalogDiscard, VacantGrid},
    },
    tone::{
        Draft,
        catalog_session::{Session, Start, Update},
    },
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

mod adopt;
mod chain;
mod journal;
mod qualify;
pub use qualify::QualifySidechain;
pub(crate) use qualify::{DIR as SIDECHAIN_TRIAL, import_sidechain_trial};
mod reopen;
mod variation;
pub(super) use reopen::reopen;
pub(crate) use reopen::{original_save, variation_save, with_reopen};
mod transport;
pub use adopt::Adopt;
pub use chain::Chain;
use journal::Journal;

const START: &str = "catalog-start.json";

pub(super) fn exists(dir: &Path) -> Result<bool> {
    Ok(dir.join(START).try_exists()? || reopen::exists(dir)?)
}

fn write_checked(dir: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    write_new(&dir.join(name), bytes)?;
    equal(dir, name, bytes)
}

pub(super) fn resolve(dir: &Path, catalog: &Catalog, expected: &str) -> Result<tone::Resolution> {
    if reopen::exists(dir)? {
        return reopen::resolve(dir, catalog, expected);
    }
    let journal = Journal::open(dir, catalog)?;
    if dir.join("finish").try_exists()? {
        ensure!(
            journal.status()?["saved"] == true,
            "incomplete QC catalog save evidence"
        );
    } else {
        journal.editing()?;
    }
    journal.reload(journal.count()?)?.resolve_sound(expected)
}

pub(super) fn status(dir: &Path, catalog: &Catalog) -> Result<Value> {
    if reopen::exists(dir)? {
        return reopen::status(dir, catalog);
    }
    Journal::open(dir, catalog)?.status()
}

pub(super) fn run(
    options: &Iteration,
    task: Task,
    dir: &Path,
    draft: &Draft,
    catalog: &Catalog,
) -> Result<Value> {
    let approval = options.approve.as_deref();
    let isolation = options.isolation.declarations();
    if options.device {
        ensure!(cfg!(windows), "live QC catalog sessions require Windows");
        if matches!(task, Task::Preview | Task::Confirm) {
            ensure!(
                !options.muted && approval.is_none(),
                "catalog observation takes no write permissions"
            );
        } else {
            ensure!(
                options.muted && approval.is_some(),
                "live catalog operations require --muted and --approve with the exact reviewed ID"
            );
        }
    } else {
        ensure!(
            approval.is_none() && !options.muted && task != Task::Apply,
            "a catalog session stays offline until --device is explicit"
        );
        ensure!(
            task != Task::Preview || !options.isolation.any(),
            "a cached settings preview takes no monitoring declarations"
        );
    }
    if reopen::exists(dir)? {
        return reopen::run(options, task, dir, draft, catalog);
    }
    ensure!(
        options.name.is_none(),
        "use --name only with a reopened QC session"
    );
    if let Some(position) = options.position {
        ensure!(
            task == Task::Preview && options.device && !dir.try_exists()?,
            "--position is only for starting a catalog preview with a new session folder"
        );
        return journal::begin_preview(dir, catalog, draft, position, isolation);
    }
    ensure!(
        exists(dir)?,
        "start with tone preview, a new --session folder, --device and --position"
    );
    let journal = Journal::open(dir, catalog)?;
    if task == Task::Discard {
        journal.discardable()?;
    } else {
        journal.editing()?;
    }
    let count = journal.count()?;
    if count == 0 {
        ensure!(
            task == Task::Apply && approval == Some(&journal.id),
            "apply the reviewed catalog start_id first"
        );
        return journal.begin(draft, isolation);
    }
    let session = || journal.reload(count);
    match task {
        Task::Confirm => journal.confirm_revision(count, draft, isolation),
        Task::Save => {
            catalog_save::run(&dir.join("finish"), session()?, draft, isolation, approval)
        }
        Task::Discard => journal.discard(session()?, draft, isolation, approval),
        Task::Preview if !options.device => session()?.preview_cached(draft, catalog),
        Task::Preview => Ok(journal
            .observe(session()?, draft, isolation, Permissions::REVIEWED)?
            .review()
            .clone()),
        Task::Apply => {
            let id = approval.context("catalog revisions require an exact preview_id")?;
            ensure!(
                id != journal.id,
                "review this revision and approve its exact preview_id"
            );
            let change = journal.observe(session()?, draft, isolation, Permissions::REVIEWED)?;
            journal.commit(count, draft, change, id, isolation)
        }
    }
}

// One operator-pinned session, declaration set, inventory and expiry.
// Attachment and status only replay local records. The assistant can never
// provide a path, position or approval for selection, discard or save.
#[derive(Clone, Copy)]
pub(super) struct Permissions {
    pub allow_inserts: bool,
    pub allow_structure: bool,
    pub allow_routing: bool,
}

impl Permissions {
    fn require_routing(self) -> Result<()> {
        ensure!(
            self.allow_routing && self.allow_inserts,
            "a QC routing change requires --allow-routing and --allow-inserts"
        );
        Ok(())
    }

    // The CLI operator reviews each exact preview. MCP grants are fixed
    // when launching the server, before any assistant request.
    const REVIEWED: Self = Self {
        allow_inserts: true,
        allow_structure: true,
        allow_routing: true,
    };
}

pub(super) struct Editor {
    reopened: bool,
    dir: PathBuf,
    id: String,
    count: usize,
    current: Draft,
    checkpoint: String,
    catalog: Arc<Catalog>,
    isolation: Isolation,
    permissions: Permissions,
    pub(super) expires: Instant,
}

fn checkpoint(session: &Session) -> Result<String> {
    Ok(rigzen_core::digest(&serde_json::to_vec(
        &session.current().report(true)?,
    )?))
}

impl Editor {
    pub(super) fn attach(
        dir: PathBuf,
        id: String,
        catalog: Arc<Catalog>,
        isolation: Isolation,
        permissions: Permissions,
    ) -> Result<Self> {
        ensure!(cfg!(windows), "live QC catalog sessions require Windows");
        if reopen::exists(&dir)? {
            return reopen::attach(dir, id, catalog, isolation, permissions);
        }
        let journal = Journal::open(&dir, &catalog)?;
        journal.editing()?;
        ensure!(
            journal.id == id,
            "expected the exact catalog session start_id"
        );
        let count = journal.count()?;
        ensure!(
            count > 0,
            "apply and verify the initial catalog definition with the CLI first"
        );
        let current = journal.current(count)?;
        let session = journal.reload(count)?;
        ensure!(
            session.status()?["definition_id"] == current.id()?,
            "catalog session changed while attaching"
        );
        let checkpoint = checkpoint(&session)?;
        drop(journal);
        Ok(Self {
            reopened: false,
            dir,
            id,
            count,
            current,
            checkpoint,
            catalog,
            isolation,
            permissions,
            expires: Instant::now() + Duration::from_secs(3600),
        })
    }

    pub(super) fn current(&self) -> &Draft {
        &self.current
    }

    fn open(&self) -> Result<(Journal<'_>, Session)> {
        ensure!(
            Instant::now() < self.expires,
            "catalog authorization expired"
        );
        let journal = Journal::open(&self.dir, &self.catalog)?;
        journal.editing()?;
        ensure!(
            journal.id == self.id && journal.count()? == self.count,
            "QC catalog session changed in another client. Reconnect to the verified session"
        );
        let session = journal.reload(self.count)?;
        ensure!(
            session.status()?["definition_id"] == self.current.id()?
                && checkpoint(&session)? == self.checkpoint,
            "QC catalog checkpoint changed"
        );
        Ok((journal, session))
    }

    pub(super) fn resolve(&self, expected: &str) -> Result<tone::Resolution> {
        if self.reopened {
            return reopen::attached_resolve(self, expected);
        }
        let (_journal, session) = self.open()?;
        session.resolve_sound(expected)
    }

    pub(super) fn status(&self) -> Result<Value> {
        if self.reopened {
            return reopen::attached_status(self);
        }
        let (_journal, session) = self.open()?;
        let mut data = session.status()?;
        data["last_verified_only"] = true.into();
        data["device_access"] = false.into();
        data["permits_save"] = false.into();
        data["permits_discard"] = false.into();
        let fixed_stereo = data.get("stereo").is_some();
        data["permits_insertions"] = (self.permissions.allow_inserts && !fixed_stereo).into();
        data["permits_routing"] =
            (self.permissions.allow_inserts && self.permissions.allow_routing).into();
        let verified = self.current.verified_structural_operations(&self.catalog);
        data["verified_structural_operations"] = serde_json::json!(verified);
        data["permits_structure"] =
            (self.permissions.allow_structure && !verified.is_empty()).into();
        Ok(data)
    }

    pub(super) fn preview(&self, draft: &Draft) -> Result<Value> {
        if self.reopened {
            return reopen::attached_preview(self, draft);
        }
        let (journal, session) = self.open()?;
        Ok(journal
            .observe(session, draft, self.isolation, self.permissions)?
            .review()
            .clone())
    }

    pub(super) fn apply(&mut self, draft: &Draft, id: &str) -> Result<Value> {
        if self.reopened {
            return reopen::attached_apply(self, draft, id);
        }
        let (journal, session) = self.open()?;
        let change = journal.observe(session, draft, self.isolation, self.permissions)?;
        ensure!(
            Instant::now() < self.expires,
            "catalog authorization expired"
        );
        let report = journal.commit(self.count, draft, change, id, self.isolation)?;
        let count = journal.count()?;
        let checkpoint = checkpoint(&journal.reload(count)?)?;
        drop(journal);
        self.current = draft.clone();
        self.count = count;
        self.checkpoint = checkpoint;
        Ok(report)
    }
}
