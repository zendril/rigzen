//! One directory per working session, never one per sound revision at
//! the user interface. The private journal is append-only. Before touching
//! a device, replay intent and independent evidence, not recorded commands.
use super::*;
use crate::{Device, live, qc_build, stage};
use rigzen_core::{
    qc::wire::VacantGrid,
    tone::{Insertion, Placement, Session, Start, Update},
};
use serde_json::json;

const START: &str = "tone-start.json";

pub(super) fn equal(folder: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    ensure!(
        archive::member(folder, name)? == bytes,
        "tone evidence changed at {name}"
    );
    Ok(())
}

pub(super) fn text_key<'a>(data: &'a Value, key: &str) -> Result<&'a str> {
    data[key].as_str().with_context(|| format!("missing {key}"))
}

fn stored(dir: &Path) -> Result<Tone> {
    Tone::from_checkpoint(&archive::member(dir, "tone.json")?)
}

pub(super) fn vacant(dir: &Path) -> Result<VacantGrid> {
    archive::checked(dir)?.vacant()
}

pub(super) fn exists(dir: &Path) -> Result<bool> {
    Ok(dir.join(START).try_exists()?)
}

struct Journal<'a> {
    dir: &'a Path,
    position: u8,
    id: String,
    _lock: fs::File,
}

impl<'a> Journal<'a> {
    fn open(dir: &'a Path) -> Result<Self> {
        ensure!(
            dir.symlink_metadata()?.is_dir(),
            "expected a private QC session directory"
        );
        // Windows denies a second read of a locked file. Use a separate
        // lock, shared by the CLI and the explicitly attached editor.
        let path = dir.join("session.lock");
        ensure!(path.symlink_metadata()?.is_file(), "invalid session lock");
        let lock = fs::File::open(path)?;
        lock.try_lock()
            .context("another process is using this QC session")?;
        let review: Value = serde_json::from_slice(&archive::member(dir, START)?)?;
        let position = serde_json::from_value(review["position"].clone())?;
        let id = text_key(&review, "start_id")?.to_owned();
        Ok(Self {
            dir,
            position,
            id,
            _lock: lock,
        })
    }

    fn start(&self) -> Result<Start> {
        let tone = stored(self.dir)?;
        let s = prepare(self.dir, &tone, self.position)?;
        equal(self.dir, START, &serde_json::to_vec_pretty(s.review())?)?;
        ensure!(
            s.review()["start_id"] == self.id,
            "tone start changed while checking"
        );
        Ok(s)
    }

    fn placement(&self) -> Result<Placement> {
        let switch = self.dir.join("switch");
        let permit = self.start()?.selection(&self.id)?;
        equal(&switch, "selection.json", &permit.record()?)?;
        equal(&switch, "intent.json", crate::DELIVERY_INTENT)?;
        let before = archive::checked(&switch.join("before"))?.qc()?;
        let blank = vacant(&switch.join("after"))?;
        let result = permit.verify_vacant(&before, &blank)?;
        equal(&switch, "result.json", &serde_json::to_vec_pretty(&result)?)?;
        self.start()?.placement(&self.id, before, blank)
    }
    fn placed(&self) -> Result<Session> {
        let plan = self.placement()?;
        let phase = self.dir.join("placement");
        check_steps(&phase, plan.review())?;
        plan.verify(
            &archive::member(&phase, "build.json")?,
            &archive::member(&phase, "result.json")?,
            |n| qc_build::observation(&phase, n),
            vacant(&self.dir.join("defaults"))?,
        )
    }

    fn editing(&self) -> Result<()> {
        ensure!(
            !self.dir.join("finish").try_exists()?,
            "a save was attempted. Use tone status offline and do not repeat"
        );
        Ok(())
    }

    fn revision(&self, n: usize) -> PathBuf {
        self.dir.join(format!("revision-{n:06}"))
    }

    fn count(&self) -> Result<usize> {
        let mut count = 0;
        for item in fs::read_dir(self.dir)? {
            let item = item?;
            let name = item.file_name();
            let key = name.to_str().context("unexpected tone session entry")?;
            let kind = item.file_type()?;
            match key {
                "tone.json" | START | "session.lock" if kind.is_file() => continue,
                "before" | "check" | "switch" | "placement" | "defaults" | "finish"
                    if kind.is_dir() =>
                {
                    continue;
                }
                s if s.starts_with("revision-") && kind.is_dir() => count += 1,
                _ => anyhow::bail!("unexpected QC session entry"),
            }
        }
        ensure!(count <= 999999, "excessive session length");
        for n in 1..=count {
            ensure!(
                self.revision(n).symlink_metadata()?.is_dir(),
                "incomplete tone revision chain"
            );
        }
        Ok(count)
    }

    fn reload(&self, count: usize) -> Result<Session> {
        let mut session = self.placed()?;
        for n in 1..=count {
            let dir = self.revision(n);
            let tone = stored(&dir)?;
            let adds = n > 1 && session.needs_insertion(&tone);
            for path in ["placement", "defaults"] {
                ensure!(
                    dir.join(path).try_exists()? == adds,
                    "missing or unexpected insertion phase"
                );
            }
            let update = if adds {
                replay_insertion(session, &tone, &dir)?
            } else if n == 1 {
                ensure!(
                    tone.id()? == stored(self.dir)?.id()?,
                    "initial definition changed"
                );
                session.initial()?
            } else {
                let observed = vacant(&dir.join("observed"))?;
                // Rebuild the permit and prove its exact shape before trusting any journal data.
                let recorded: Value =
                    serde_json::from_slice(&archive::member(&dir, "update.json")?)?;
                if recorded["mic_level_trial"] == true {
                    session.replay_mic_levels(&tone, observed)?
                } else {
                    session.preview(&tone, observed)?
                }
            };
            equal(
                &dir,
                "update.json",
                &serde_json::to_vec_pretty(update.review())?,
            )?;
            let changes = dir.join("changes");
            let record = if update.review()["request_count"] == 0 {
                ensure!(!changes.try_exists()?, "unexpected write for no-op");
                None
            } else {
                check_steps(&changes, update.review())?;
                Some((
                    archive::member(&changes, "build.json")?,
                    archive::member(&changes, "result.json")?,
                ))
            };
            session = update.verify(
                record.as_ref().map(|(a, b)| (a.as_slice(), b.as_slice())),
                |i| qc_build::observation(&changes, i),
                vacant(&dir.join("verified"))?,
            )?;
        }
        Ok(session)
    }

    fn begin(&self, tone: &Tone) -> Result<Value> {
        let initial = self.start()?;
        ensure!(
            initial.review()["definition_id"] == tone.id()?
                && stored(self.dir)?.checkpoint()? == tone.checkpoint()?,
            "the reviewed starting definition has changed"
        );
        for path in ["switch", "placement", "defaults", "finish"] {
            ensure!(
                !self.dir.join(path).try_exists()?,
                "incomplete prior QC start. Preserve the grid and journal. Do not repeat selection or placement"
            );
        }
        live::select(initial.selection(&self.id)?, &self.dir.join("switch"))?;
        let place = self.placement()?;
        let id = text_key(place.review(), "build_id")?.to_owned();
        let structural = place.review()["request_count"].clone();
        live::build_working(place.authorize(&id)?, &self.dir.join("placement"))?;
        live::read(
            Device::Qc,
            Some(&self.dir.join("defaults")),
            false,
            true,
            Some(self.position),
        )?;
        let update = self.placed()?.initial()?;
        let mut result = self.apply(1, tone, update)?;
        result["placement_requests"] = structural;
        result["preset_switches"] = json!(1);
        Ok(result)
    }

    fn reserve(&self, n: usize, tone: &Tone, observed: &VacantGrid) -> Result<PathBuf> {
        let dir = self.revision(n);
        ensure!(
            n <= 999999 && self.count()? + 1 == n,
            "concurrent update or session revision limit"
        );
        stage::create(&dir)?;
        write_new(
            &dir.join("tone.json"),
            &serde_json::to_vec(&tone.checkpoint()?)?,
        )?;
        if n > 1 {
            live::save_vacant(observed, &dir.join("observed"))?;
        }
        Ok(dir)
    }

    fn commit(
        &self,
        n: usize,
        tone: &Tone,
        revision: Revision,
        preview: Option<&str>,
    ) -> Result<Value> {
        match revision {
            Revision::Settings(update) => {
                if let Some(key) = preview {
                    update.require_preview(key)?;
                }
                self.apply(n, tone, *update)
            }
            Revision::Insert(insert) => {
                let key =
                    preview.context("review the insertion preview before adding QC blocks")?;
                insert.require_preview(key)?;
                let placed = insert.review().clone();
                let dir = self.reserve(n, tone, insert.observed())?;
                live::build_working(insert.authorize(key)?, &dir.join("placement"))?;
                live::read(
                    Device::Qc,
                    Some(&dir.join("defaults")),
                    false,
                    true,
                    Some(self.position),
                )?;
                let update = replay_insertion(self.reload(n - 1)?, tone, &dir)?;
                ensure!(
                    update.review()["insertion_preview_id"] == key,
                    "insertion changed during readback. Preserve the QC and journal"
                );
                let mut report = self.apply(n, tone, update)?;
                report["placement"] = placed["changes"].clone();
                report["insertions"] = placed["insertions"].clone();
                report["settings_requests"] = report["request_count"].clone();
                report["request_count"] = json!(
                    placed["insertions"]
                        .as_u64()
                        .context("missing insertion count")?
                        + report["settings_requests"]
                            .as_u64()
                            .context("missing settings count")?
                );
                Ok(report)
            }
        }
    }

    fn apply(&self, n: usize, tone: &Tone, update: Update) -> Result<Value> {
        let mut result = update.review().clone();
        ensure!(
            result["can_apply"] == true,
            "manual QC conflict: {}. No changes sent",
            result["conflicts"]
        );
        let change_count = result["request_count"]
            .as_u64()
            .context("missing request count")?;
        let inserted = result.get("insertion_preview_id").is_some();
        if !inserted
            && change_count == 0
            && n > 1
            && result["previous_definition_id"] == tone.id()?
            && result["working_changed_since_last_revision"] == false
        {
            result["revision"] = json!(n - 1);
            result["working_sha256"] = result["before_sha256"].clone();
            result["unchanged_outside_plan"] = true.into();
            result["saved"] = false.into();
            result["working_grid_already_matches"] =
                json!(result["pending_manual_changes"] == json!([]));
            return Ok(result);
        }
        let dir = if inserted {
            let dir = self.revision(n);
            ensure!(
                n > 1 && self.count()? == n && stored(&dir)?.id()? == tone.id()?,
                "insertion revision changed before settings"
            );
            dir
        } else {
            self.reserve(n, tone, update.observed())?
        };
        write_new(
            &dir.join("update.json"),
            &serde_json::to_vec_pretty(&result)?,
        )?;
        if change_count > 0 {
            let permit = update.authorize(text_key(&result, "build_id")?)?;
            live::build_working(permit, &dir.join("changes"))?;
        }
        live::read(
            Device::Qc,
            Some(&dir.join("verified")),
            false,
            true,
            Some(self.position),
        )?;
        let checked = self.reload(n)?;
        let status = checked.status()?;
        ensure!(
            status["definition_id"] == tone.id()?,
            "tone definition changed during verification"
        );
        result["working_sha256"] = status["working_sha256"].clone();
        result["unchanged_outside_plan"] = true.into();
        result["saved"] = false.into();
        Ok(result)
    }

    fn save(&self, session: Session, tone: &Tone, approve: Option<&str>) -> Result<Value> {
        let plan = session.save_plan(tone)?;
        let Some(id) = approve else {
            return Ok(plan.review().clone());
        };
        let finish = self.dir.join("finish");
        ensure!(
            self.count()? > 0 && !finish.try_exists()?,
            "preserve the earlier save attempt. Do not repeat CREATE"
        );
        // Refuse stale approvals before reserving the one-shot CREATE.
        plan.authorize(id)?;
        plan.verify_tone_before_save(id, &live::observe_tone(self.position)?)?;
        let result = qc_build::finish_tone(&plan, id, &finish, true)?;
        equal(&finish, "result.json", &serde_json::to_vec_pretty(&result)?)?;
        let verified = qc_build::finish_tone(&plan, id, &finish, false)?;
        ensure!(
            verified["round_trip_checked"] == true && verified["qc"] == result["qc"],
            "saved observations did not replay"
        );
        Ok(result)
    }
}

// The caller must have started and verified an unsaved tone with the
// CLI. No tool parameter can choose a session, position or save ID.
// Attachment verifies private evidence offline, including after restart.
pub(super) struct Editor {
    dir: PathBuf,
    id: String,
    count: usize,
    current: Tone,
    allow_inserts: bool,
    pub(super) expires: std::time::Instant,
}

impl Editor {
    pub(super) fn attach(dir: PathBuf, id: String, allow_inserts: bool) -> Result<(Self, Vec<u8>)> {
        ensure!(cfg!(windows), "interactive QC editing requires Windows");
        let journal = Journal::open(&dir)?;
        journal.editing()?;
        ensure!(journal.id == id, "expected the reviewed session start_id");
        let count = journal.count()?;
        ensure!(
            count > 0,
            "apply and verify the first revision with the CLI first"
        );
        let current = stored(&journal.revision(count))?;
        let session = journal.reload(count)?;
        ensure!(
            session.status()?["definition_id"] == current.id()?,
            "session changed while attaching"
        );
        let catalog = archive::checked(&dir.join("check"))?
            .qc_catalog()?
            .to_owned();
        drop(journal);
        Ok((
            Self {
                dir,
                id,
                count,
                current,
                allow_inserts,
                expires: std::time::Instant::now() + std::time::Duration::from_secs(3600),
            },
            catalog,
        ))
    }

    pub(super) fn current(&self) -> &Tone {
        &self.current
    }

    fn open(&self) -> Result<(Journal<'_>, Session)> {
        ensure!(
            std::time::Instant::now() < self.expires,
            "QC editing authorization expired"
        );
        let journal = Journal::open(&self.dir)?;
        journal.editing()?;
        ensure!(
            journal.id == self.id && journal.count()? == self.count,
            "QC session changed in another client. Reconnect to the reviewed session"
        );
        let session = journal.reload(self.count)?;
        ensure!(
            session.status()?["definition_id"] == self.current.id()?,
            "QC definition changed"
        );
        Ok((journal, session))
    }

    pub(super) fn status(&self) -> Result<Value> {
        let (_, session) = self.open()?;
        let mut data = session.status()?;
        data["last_verified_only"] = true.into();
        data["permits_save"] = false.into();
        data["permits_insertions"] = self.allow_inserts.into();
        Ok(data)
    }

    pub(super) fn resolve(&self, expected: &str) -> Result<tone::Resolution> {
        let (_journal, session) = self.open()?;
        session.resolve_sound(expected)
    }

    pub(super) fn preview(&self, tone: &Tone) -> Result<Value> {
        let (journal, session) = self.open()?;
        let update = observe(
            session,
            tone,
            journal.position,
            Access::Assistant {
                allow_inserts: self.allow_inserts,
            },
        )?;
        Ok(update.review().clone())
    }

    pub(super) fn apply(&mut self, tone: &Tone, id: &str) -> Result<Value> {
        let (journal, session) = self.open()?;
        let update = observe(
            session,
            tone,
            journal.position,
            Access::Assistant {
                allow_inserts: self.allow_inserts,
            },
        )?;
        ensure!(
            std::time::Instant::now() < self.expires,
            "QC editing authorization expired"
        );
        let report = journal.commit(self.count + 1, tone, update, Some(id))?;
        let count = journal.count()?;
        drop(journal);
        self.count = count;
        self.current = tone.clone();
        Ok(report)
    }
}

enum Revision {
    Settings(Box<Update>),
    Insert(Box<Insertion>),
}

impl Revision {
    fn review(&self) -> &Value {
        match self {
            Self::Settings(u) => u.review(),
            Self::Insert(i) => i.review(),
        }
    }
}

enum Access {
    Preview,
    Session,
    Exact,
    Assistant { allow_inserts: bool },
}

fn observe(session: Session, tone: &Tone, position: u8, access: Access) -> Result<Revision> {
    tone.require_device_controls()?;
    let insert = session.needs_insertion(tone);
    ensure!(
        !insert
            || !matches!(
                access,
                Access::Assistant {
                    allow_inserts: false
                }
            ),
        "this QC session permits settings only. Ask the operator to authorize block insertion"
    );
    // Validate the selected operator menu on reversals as well as new keys.
    let cached = session.preview_cached(tone)?;
    tone.require_mic_menu(&cached)?;
    let exact = insert || Tone::needs_mic_preview(&cached);
    match access {
        Access::Session => ensure!(
            !exact,
            "this insertion or cabinet change needs the exact preview_id from tone preview"
        ),
        Access::Exact => ensure!(exact, "expected the approved start_id for this session"),
        Access::Preview | Access::Assistant { .. } => {}
    }
    let actual = live::observe_tone(position)?;
    let revision = if insert {
        Revision::Insert(Box::new(session.insertion(tone, actual)?))
    } else {
        let update = session.preview(tone, actual)?;
        update.require_safe_adoption(&cached)?;
        Revision::Settings(Box::new(update))
    };
    tone.require_mic_menu(revision.review())?;
    Ok(revision)
}

fn replay_insertion(session: Session, tone: &Tone, dir: &Path) -> Result<Update> {
    let phase = dir.join("placement");
    let insertion = session.insertion(tone, vacant(&dir.join("observed"))?)?;
    check_steps(&phase, insertion.review())?;
    insertion.verify(
        &archive::member(&phase, "build.json")?,
        &archive::member(&phase, "result.json")?,
        |n| qc_build::observation(&phase, n),
        vacant(&dir.join("defaults"))?,
    )
}

fn prepare(dir: &Path, tone: &Tone, position: u8) -> Result<Start> {
    tone.start(
        archive::checked(&dir.join("before"))?.qc()?,
        archive::checked(&dir.join("check"))?.qc()?,
        position,
    )
}

pub(super) fn check_steps(phase: &Path, review: &Value) -> Result<()> {
    let count = qc_build::inspect_steps(phase, false, true)?;
    ensure!(
        count > 0 && review["request_count"] == count,
        "unexpected tone request count"
    );
    Ok(())
}

// A partial attempt is never a checkpoint. Report the last independently
// replayed revision separately so callers can recover its definition without
// assuming it still describes the QC or resuming a possible delivery.
pub(super) fn interrupted(phase: &str, previous: Option<Value>, reason: &str) -> Value {
    json!({"format":"rigzen.tone.interrupted","version":1,"mode":"qc",
        "phase":phase,"reason":reason,"last_verified":previous,
        "current_grid_known":false,"saved":null,"can_apply":false,
        "device_access":false,"automatic_retry":false,
        "action":"Preserve the device and journal. Inspect before recovery. Never resend a possible write, selection or save."})
}

pub(super) fn resolve(dir: &Path, expected: &str) -> Result<tone::Resolution> {
    let journal = Journal::open(dir)?;
    if dir.join("finish").try_exists()? {
        ensure!(
            verified_status(&journal)?["saved"] == true,
            "incomplete QC save evidence"
        );
    }
    journal.reload(journal.count()?)?.resolve_sound(expected)
}

pub(super) fn status(dir: &Path) -> Result<Value> {
    let journal = Journal::open(dir)?;
    verified_status(&journal)
}

fn verified_status(journal: &Journal<'_>) -> Result<Value> {
    let dir = journal.dir;
    let n = journal.count()?;
    let finish = dir.join("finish");
    if n == 0 {
        let start = journal.start()?;
        for phase in ["finish", "defaults", "placement", "switch"] {
            if dir.join(phase).try_exists()? {
                return Ok(interrupted(
                    phase,
                    None,
                    "The first revision was never verified",
                ));
            }
        }
        return Ok(start.review().clone());
    }
    let session = match journal.reload(n) {
        Ok(session) => session,
        Err(e) => {
            let previous = if n > 1 {
                Some(journal.reload(n - 1)?.status()?)
            } else {
                None
            };
            return Ok(interrupted(
                &format!("revision-{n:06}"),
                previous,
                &format!("{e:#}"),
            ));
        }
    };
    let mut result = session.status()?;
    if finish.try_exists()? {
        let tone = stored(&journal.revision(n))?;
        let save = session.save_plan(&tone)?;
        let id = text_key(save.review(), "save_id")?;
        let proof = match qc_build::finish_tone(&save, id, &finish, false) {
            Ok(proof) => proof,
            Err(e) => {
                return Ok(interrupted(
                    "save_or_recall",
                    Some(result),
                    &format!("{e:#}"),
                ));
            }
        };
        result["saved"] = true.into();
        result["persistence"] = proof["qc"].clone();
    }
    Ok(result)
}

pub(super) fn run(options: &Iteration, task: Task, dir: &Path, tone: &Tone) -> Result<Value> {
    if options.device {
        tone.require_device_controls()?;
        ensure!(
            cfg!(windows),
            "interactive QC device sessions require Windows"
        );
    }
    let approval = options.approve.as_deref();
    if task == Task::Preview {
        ensure!(
            approval.is_none() && !options.muted,
            "preview takes no write permissions"
        );
    } else if options.device {
        ensure!(
            options.muted && approval.is_some(),
            "live changes require --muted and --approve with the session, insertion preview or separate save ID"
        );
    } else {
        ensure!(
            task == Task::Save && !options.muted && approval.is_none(),
            "a QC session is offline until --device is explicit"
        );
    }
    if let Some(position) = options.position {
        ensure!(
            task == Task::Preview && options.device && !dir.try_exists()?,
            "--position is only for starting a new QC session preview"
        );
        stage::create(dir)?;
        write_new(&dir.join("session.lock"), &[])?;
        write_new(
            &dir.join("tone.json"),
            &serde_json::to_vec(&tone.checkpoint()?)?,
        )?;
        for key in ["before", "check"] {
            live::read(Device::Qc, Some(&dir.join(key)), false, true, None)?;
        }
        let start = prepare(dir, tone, position)?;
        write_new(
            &dir.join(START),
            &serde_json::to_vec_pretty(start.review())?,
        )?;
        return Ok(start.review().clone());
    }
    ensure!(
        exists(dir)?,
        "start with tone preview, a new --session folder, --device and --position"
    );
    let journal = Journal::open(dir)?;
    journal.editing()?;
    let n = journal.count()?;
    if n == 0 {
        ensure!(
            task == Task::Apply,
            "the initial tone has not yet been applied"
        );
        ensure!(
            approval == Some(&journal.id),
            "expected the approved start_id for this session"
        );
        return journal.begin(tone);
    }
    let session = journal.reload(n)?;
    if task == Task::Save {
        return journal.save(session, tone, approval);
    }
    if !options.device {
        return session.preview_cached(tone);
    }
    let exact = approval != Some(&journal.id);
    let access = if task == Task::Preview {
        Access::Preview
    } else if exact {
        Access::Exact
    } else {
        Access::Session
    };
    let update = observe(session, tone, journal.position, access)?;
    if task == Task::Preview {
        return Ok(update.review().clone());
    }
    ensure!(
        exact || !Tone::needs_mic_preview(update.review()),
        "microphone changes need the new preview_id"
    );
    journal.commit(n + 1, tone, update, if exact { approval } else { None })
}
