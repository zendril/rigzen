//! A verified reopen lives under a completed parent. An adoption is a
//! separate root bound to its original reads. Never follow a journal path.
use super::*;
use crate::{live, qc_build::members};
use rigzen_core::{
    qc::wire::{self, CreatedGrid, ReopenStep},
    tone::catalog_session::{Reopened, ReopenedUpdate, SavedTone},
};
use serde_json::json;
use std::collections::BTreeSet;

const REVIEW: &str = "reopen.json";
pub(super) const ADOPT: &str = "adopt.json";

pub(super) fn is_child(name: &str) -> bool {
    name.strip_prefix("revisit-")
        .is_some_and(|id| id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub(super) fn exists(dir: &Path) -> Result<bool> {
    let reopened = dir.join(REVIEW).try_exists()?;
    let adopted = dir.join(ADOPT).try_exists()?;
    ensure!(
        !adopted || !(reopened || dir.join(START).try_exists()?),
        "ambiguous QC editing session"
    );
    Ok(adopted || reopened)
}

fn child_name(start: &str) -> String {
    format!("revisit-{}", &start[..16])
}

pub(super) fn observe(
    position: u8,
    isolation: Isolation,
    catalog: &Catalog,
) -> Result<CreatedGrid> {
    ensure!(cfg!(windows), "live QC reopening requires Windows");
    live::exclusive_session(|q| wire::read_reopened(q, position, isolation, catalog.library()))
}

fn read(dir: &Path) -> Result<CreatedGrid> {
    archive::checked(dir)?.created()
}

fn source(dir: &Path, catalog: &Catalog, depth: usize) -> Result<SavedTone> {
    ensure!(
        depth <= 16,
        "a QC journal supports at most 16 nested visits"
    );
    if exists(dir)? {
        let visit = Visit::open(dir, catalog, depth)?;
        return variation::saved(&dir.join("finish"), visit.session, catalog);
    }
    original_save(dir, catalog)
}

/// Replay a saved variation from its original or adopted parent, including
/// all revisions and its own independent creation, departure and recall.
pub(crate) fn variation_save(dir: &Path, catalog: &Catalog) -> Result<SavedTone> {
    ensure!(
        exists(dir)?,
        "expected a QC editing visit with a saved variation"
    );
    source(dir, catalog, 0)
}

/// Accept only a direct child. Visit::open replays the complete parent
/// chain and requires the child's name to match the two reopen observations.
pub(crate) fn with_reopen(
    saved: SavedTone,
    parent: &Path,
    name: &str,
    catalog: &Catalog,
) -> Result<SavedTone> {
    ensure!(
        is_child(name),
        "expected a direct QC revisit directory name"
    );
    let child = parent.join(name);
    ensure!(
        child.symlink_metadata()?.is_dir(),
        "invalid QC visit directory"
    );
    let visit = Visit::open(&child, catalog, 0)?;
    saved.with_visit(&visit.session, catalog)
}

/// Replay only a completed original session. An editing visit or a summary
/// cannot substitute for the initial placement, revisions and terminal save.
pub(crate) fn original_save(dir: &Path, catalog: &Catalog) -> Result<SavedTone> {
    let journal = Journal::open(dir, catalog)?;
    let count = journal.count()?;
    ensure!(
        count > 0 && dir.join("finish").is_dir(),
        "reopening requires a completed QC save and recall journal"
    );
    catalog_save::reopen(
        &dir.join("finish"),
        journal.reload(count)?,
        &journal.current(count)?,
        catalog,
    )
}

pub(in crate::tone) fn reopen(
    dir: &Path,
    catalog: &Catalog,
    draft: &Draft,
    device: bool,
    isolation: Isolation,
) -> Result<Value> {
    // Include the proposed visit in the same depth bound used for its replay.
    let saved = source(dir, catalog, 1)?;
    saved.check_definition(draft)?;
    if !device {
        return Ok(json!({"format":"rigzen.tone.reopen-check","version":1,
            "position":saved.position(),"source_recall_verified":true,"device_access":false,
            "device_writes":0,"working_grid_verified":false,"requires_live_check":true,
            "definition_id":draft.id()?}));
    }
    let first = observe(saved.position(), isolation, catalog)?;
    let second = observe(saved.position(), isolation, catalog)?;
    let session = saved.reopen(draft, catalog, &first, second)?;
    let child = dir.join(child_name(session.start_id()));
    record(&child, catalog, &first, &session, REVIEW)
}

pub(super) fn record(
    child: &Path,
    catalog: &Catalog,
    first: &CreatedGrid,
    session: &Reopened,
    kind: &str,
) -> Result<Value> {
    stage::create(child)?;
    write_new(&child.join("session.lock"), &[])?;
    let lock = journal::lock(child)?;
    journal::save_draft(child, session.draft(), catalog)?;
    live::save_created(first, &child.join("before"))?;
    live::save_created(session.current(), &child.join("check"))?;
    write_checked(child, kind, &serde_json::to_vec_pretty(&session.status()?)?)?;
    drop(lock);
    let checked = Visit::open(child, catalog, 0)?;
    ensure!(
        checked.count == 0 && checked.session.start_id() == session.start_id(),
        "QC visit changed during creation"
    );
    let mut result = checked.session.status()?;
    result["editing_session"] = json!(child);
    result["device_access"] = true.into();
    result["device_writes"] = 0.into();
    result["preset_switched"] = false.into();
    Ok(result)
}

struct Visit<'a> {
    dir: &'a Path,
    catalog: &'a Catalog,
    count: usize,
    session: Reopened,
    _lock: fs::File,
}

fn contents(dir: &Path) -> Result<usize> {
    let mut count = 0;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let key = name.to_str().context("invalid QC visit path")?;
        let kind = entry.file_type()?;
        match key {
            REVIEW | ADOPT | "tone.yaml" | "session.lock" if kind.is_file() => continue,
            "before" | "check" | "finish" if kind.is_dir() => continue,
            s if is_child(s) && kind.is_dir() && dir.join("finish").is_dir() => continue,
            s if s.starts_with("revision-") && kind.is_dir() => count += 1,
            _ => anyhow::bail!("unexpected QC visit member"),
        }
    }
    ensure!(count <= 999999, "too many QC revisions");
    Ok(count)
}

fn step(dir: &Path, n: usize) -> PathBuf {
    dir.join(format!("step-{n:03}"))
}

fn replay(dir: &Path, session: Reopened, catalog: &Catalog) -> Result<(Reopened, Value)> {
    ensure!(
        dir.symlink_metadata()?.is_dir(),
        "incomplete QC visit revision"
    );
    let draft = journal::stored(dir, catalog)?;
    let update = session.preview(&draft, catalog, read(&dir.join("observed"))?)?;
    equal(
        dir,
        "update.json",
        &serde_json::to_vec_pretty(update.review())?,
    )?;
    let id = text_key(update.review(), "preview_id")?.to_owned();
    let count = update.review()["request_count"]
        .as_u64()
        .context("missing reopened QC request count")?;
    let mut expected = BTreeSet::from_iter(
        [
            "tone.yaml",
            "observed",
            "update.json",
            "before",
            "verified",
            "result.json",
        ]
        .map(String::from),
    );
    for i in 1..=count as usize {
        let path = step(dir, i);
        expected.insert(format!("step-{i:03}"));
        ensure!(
            members(&path)? == BTreeSet::from(["intent.json".into(), "after".into()]),
            "incomplete QC update step"
        );
        equal(&path, "intent.json", crate::DELIVERY_INTENT)?;
    }
    ensure!(
        // The validated plan permits up to 998 steps alongside six fixed entries.
        crate::qc_build::bounded_members(dir, expected.len())? == expected,
        "incomplete or unexpected QC visit evidence"
    );
    let (next, receipt) = update.verify(
        &id,
        |i| {
            if i == 0 {
                read(&dir.join("before"))
            } else {
                read(&step(dir, i).join("after"))
            }
        },
        read(&dir.join("verified"))?,
    )?;
    equal(dir, "result.json", &serde_json::to_vec_pretty(&receipt)?)?;
    Ok((next, receipt))
}

impl<'a> Visit<'a> {
    fn open(dir: &'a Path, catalog: &'a Catalog, depth: usize) -> Result<Self> {
        let guard = journal::lock(dir)?;
        let count = contents(dir)?;
        let session = Self::reconstruct(dir, catalog, depth, count)?;
        Ok(Self {
            dir,
            catalog,
            count,
            session,
            _lock: guard,
        })
    }

    fn reconstruct(dir: &Path, catalog: &Catalog, depth: usize, count: usize) -> Result<Reopened> {
        let parent = dir.parent().context("missing original QC session")?;
        let key = dir
            .file_name()
            .and_then(|p| p.to_str())
            .context("invalid QC visit directory")?;
        let initial = journal::stored(dir, catalog)?;
        let first = read(&dir.join("before"))?;
        let check = read(&dir.join("check"))?;
        let mut session = if dir.join(ADOPT).try_exists()? {
            ensure!(
                !is_child(key) && !dir.join(REVIEW).try_exists()?,
                "a QC adoption needs its own editing session"
            );
            let position = serde_json::from_value(first.report(false)?["position"].clone())?;
            let session = Reopened::adopt(catalog, position, first, check)?;
            ensure!(
                initial.id()? == session.draft().id()?,
                "adopted QC definition changed"
            );
            equal(dir, ADOPT, &serde_json::to_vec_pretty(&session.status()?)?)?;
            session
        } else {
            ensure!(
                is_child(key),
                "QC visit must stay inside its verified parent session"
            );
            let saved = source(parent, catalog, depth + 1)?;
            let session = saved.reopen(&initial, catalog, &first, check)?;
            equal(dir, REVIEW, &serde_json::to_vec_pretty(&session.status()?)?)?;
            ensure!(
                child_name(session.start_id()) == key,
                "reopened QC session changed"
            );
            session
        };
        for i in 1..=count {
            session = replay(&dir.join(format!("revision-{i:06}")), session, catalog)?.0;
        }
        Ok(session)
    }

    fn editing(&self) -> Result<()> {
        ensure!(
            !self.dir.join("finish").try_exists()?,
            "a variation save was attempted. Check tone status without retrying"
        );
        Ok(())
    }

    fn preview(self, draft: &Draft, isolation: Isolation) -> Result<Value> {
        self.editing()?;
        self.session.preview_cached(draft, self.catalog)?;
        let sample = observe(self.session.position(), isolation, self.catalog)?;
        Ok(self
            .session
            .preview(draft, self.catalog, sample)?
            .review()
            .clone())
    }

    fn apply(
        self,
        draft: &Draft,
        id: &str,
        isolation: Isolation,
        deadline: Option<Instant>,
    ) -> Result<Value> {
        self.editing()?;
        self.session.preview_cached(draft, self.catalog)?;
        let fresh = observe(self.session.position(), isolation, self.catalog)?;
        let update = self.session.preview(draft, self.catalog, fresh)?;
        update.require_preview(id)?;
        ensure!(
            deadline.is_none_or(|d| Instant::now() < d),
            "QC attachment expired"
        );
        ensure!(self.count < 999999, "too many QC revisions");
        let dir = self.dir.join(format!("revision-{:06}", self.count + 1));
        stage::create(&dir)?;
        journal::save_draft(&dir, draft, self.catalog)?;
        live::save_created(update.observed(), &dir.join("observed"))?;
        write_checked(
            &dir,
            "update.json",
            &serde_json::to_vec_pretty(update.review())?,
        )?;
        let result = apply_update(update, id, isolation, &dir)?;
        write_checked(&dir, "result.json", &serde_json::to_vec_pretty(&result)?)?;
        let (verified, report) = replay(
            &dir,
            Self::reconstruct(self.dir, self.catalog, 0, self.count)?,
            self.catalog,
        )?;
        ensure!(
            verified.draft().id()? == draft.id()?,
            "reopened QC checkpoint changed"
        );
        Ok(report)
    }
}

fn apply_update(
    update: ReopenedUpdate,
    id: &str,
    isolation: Isolation,
    dir: &Path,
) -> Result<Value> {
    let result = live::exclusive_session(|q| {
        wire::update_reopened(q, update, id, isolation, |event| match event {
            ReopenStep::Before(sample) => live::save_created(sample, &dir.join("before")),
            ReopenStep::Intent(i) => {
                let folder = step(dir, i);
                stage::create(&folder)?;
                live::record_intent(&folder)
            }
            ReopenStep::Readback(i, sample) => {
                live::save_created(sample, &step(dir, i).join("after"))
            }
            ReopenStep::Final(sample) => live::save_created(sample, &dir.join("verified")),
        })
    });
    result.context("reopened QC update not confirmed. Preserve the journal and inspect the working grid. Never resend an uncertain edit")
}

pub(super) fn resolve(dir: &Path, catalog: &Catalog, expected: &str) -> Result<tone::Resolution> {
    let visit = Visit::open(dir, catalog, 0)?;
    let result = visit.session.resolve_sound(expected)?;
    if dir.join("finish").try_exists()? {
        variation::saved(&dir.join("finish"), visit.session, catalog)?;
    }
    Ok(result)
}

pub(super) fn status(dir: &Path, catalog: &Catalog) -> Result<Value> {
    let visit = match Visit::open(dir, catalog, 0) {
        Ok(v) => v,
        Err(e) => return Ok(interrupted("reopen", None, &format!("{e:#}"))),
    };
    let mut data = visit.session.status()?;
    data["device_access"] = false.into();
    data["last_verified_only"] = true.into();
    if dir.join("finish").try_exists()? {
        match variation::saved(&dir.join("finish"), visit.session, catalog) {
            Ok(save) => {
                data["saved"] = true.into();
                data["persistence"] = save.receipt().clone();
            }
            Err(e) => return Ok(interrupted("variation", Some(data), &format!("{e:#}"))),
        }
    }
    Ok(data)
}

pub(super) fn run(
    options: &Iteration,
    task: Task,
    dir: &Path,
    draft: &Draft,
    catalog: &Catalog,
) -> Result<Value> {
    let visit = Visit::open(dir, catalog, 0)?;
    visit.editing()?;
    let isolation = options.isolation.declarations();
    if task == Task::Save {
        let name = options
            .name
            .as_deref()
            .context("choose a new --name and --position for a QC variation")?;
        let pos = options.position.context("missing variation destination")?;
        return variation::run(
            &dir.join("finish"),
            visit.session,
            draft,
            catalog,
            (pos, name),
            options,
        );
    }
    ensure!(
        options.position.is_none(),
        "a reopened QC tone cannot switch presets"
    );
    match task {
        Task::Preview if !options.device => visit.session.preview_cached(draft, catalog),
        Task::Preview => visit.preview(draft, isolation),
        Task::Apply => visit.apply(
            draft,
            options
                .approve
                .as_deref()
                .context("reopened QC approval missing")?,
            isolation,
            None,
        ),
        _ => anyhow::bail!(
            "reopened QC sessions allow only settings changes or a separate variation save"
        ),
    }
}

fn checkpoint(s: &Reopened) -> Result<String> {
    Ok(rigzen_core::digest(&serde_json::to_vec(&s.status()?)?))
}

pub(super) fn attach(
    dir: PathBuf,
    id: String,
    catalog: Arc<Catalog>,
    isolation: Isolation,
    permissions: Permissions,
) -> Result<Editor> {
    ensure!(
        !permissions.allow_inserts && !permissions.allow_structure && !permissions.allow_routing,
        "reopened QC sessions allow only control and scene revisions"
    );
    let visit = Visit::open(&dir, &catalog, 0)?;
    visit.editing()?;
    ensure!(
        visit.session.start_id() == id,
        "use the reopened session start_id"
    );
    let current = visit.session.draft().clone();
    let count = visit.count;
    let checkpoint = checkpoint(&visit.session)?;
    drop(visit);
    Ok(Editor {
        reopened: true,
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

fn attached(editor: &Editor) -> Result<Visit<'_>> {
    ensure!(Instant::now() < editor.expires, "QC attachment expired");
    let visit = Visit::open(&editor.dir, &editor.catalog, 0)?;
    visit.editing()?;
    ensure!(
        editor.count == visit.count
            && editor.id == visit.session.start_id()
            && editor.checkpoint == checkpoint(&visit.session)?,
        "reopened QC session changed. Attach again after reviewing the new state"
    );
    Ok(visit)
}

pub(super) fn attached_resolve(editor: &Editor, expected: &str) -> Result<tone::Resolution> {
    attached(editor)?.session.resolve_sound(expected)
}

pub(super) fn attached_status(editor: &Editor) -> Result<Value> {
    let mut status = attached(editor)?.session.status()?;
    status["device_access"] = false.into();
    status["last_verified_only"] = true.into();
    Ok(status)
}

pub(super) fn attached_preview(editor: &Editor, draft: &Draft) -> Result<Value> {
    attached(editor)?.preview(draft, editor.isolation)
}

pub(super) fn attached_apply(editor: &mut Editor, draft: &Draft, id: &str) -> Result<Value> {
    let result = attached(editor)?.apply(draft, id, editor.isolation, Some(editor.expires))?;
    let visit = Visit::open(&editor.dir, &editor.catalog, 0)?;
    ensure!(
        visit.count == editor.count + 1
            && editor.id == visit.session.start_id()
            && visit.session.draft().id()? == draft.id()?
            && visit.session.status()?["observation_sha256"] == result["observation_sha256"],
        "QC changed after the approved revision"
    );
    let pin = checkpoint(&visit.session)?;
    drop(visit);
    editor.checkpoint = pin;
    editor.current = draft.clone();
    editor.count += 1;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn full_length_reopened_journal_has_room_for_all_six_records() -> Result<()> {
        use std::fs;
        let dir = std::env::temp_dir().join(format!(
            "rigzen-reopen-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        fs::create_dir(&dir)?;
        for name in [
            "tone.yaml",
            "observed",
            "update.json",
            "before",
            "verified",
            "result.json",
        ] {
            fs::write(dir.join(name), [])?;
        }
        for i in 1..=998 {
            fs::write(step(&dir, i), [])?;
        }
        assert!(members(&dir).is_err());
        assert_eq!(crate::qc_build::bounded_members(&dir, 1004)?.len(), 1004);
        fs::write(dir.join("unplanned"), [])?;
        assert!(crate::qc_build::bounded_members(&dir, 1004).is_err());
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn reopen_cli_has_no_write_permissions() {
        let parse = |extra: &[&str]| {
            crate::Cli::try_parse_from(
                [
                    "rigzen",
                    "tone",
                    "reopen",
                    "saved.yaml",
                    "--session",
                    "saved",
                    "--catalog",
                    "qc.json",
                ]
                .into_iter()
                .chain(extra.iter().copied()),
            )
        };
        assert!(parse(&[]).is_ok());
        assert!(parse(&["--device", "--xlr-disconnected", "--headphones-off"]).is_ok());
        for denied in [
            &["--xlr-disconnected"][..],
            &["--device", "--muted"],
            &["--device", "--approve", "a"],
            &["--position", "4"],
            &["--name", "More"],
            &["--simulate"],
        ] {
            assert!(parse(denied).is_err(), "{denied:?}");
        }
        let save = [
            "rigzen",
            "tone",
            "save",
            "edited.yaml",
            "--session",
            "visit",
            "--catalog",
            "qc.json",
            "--name",
            "More",
        ];
        assert!(crate::Cli::try_parse_from(save).is_err());
        assert!(crate::Cli::try_parse_from(save.into_iter().chain(["--position", "11"])).is_ok());
    }

    #[test]
    fn only_known_child_directories_can_be_ignored_by_a_finished_parent() {
        assert!(is_child("revisit-0123456789abcdef"));
        assert!(!is_child("revisit-0123456789abcdeg"));
        assert!(!is_child("revisit-0123"));
        assert!(!is_child("revisit-0123456789abcdef-extra"));
    }
}
