//! The H90 has two distinct operations. Applying a definition can only
//! edit the currently selected program. Creating one requires a separate
//! reviewed save to an inactive, verified INIT entry. Saving a working
//! edit in place requires separate approval of the current slot.
use super::*;
use crate::{Device, live, stage};
pub(super) use rigzen_core::h90::tone::{self as format, Tone as Patch};
use rigzen_core::{
    h90::install::{ActiveSave, Creation, Policy, WorkingObservation},
    source::{Installer, Source},
};
use serde_json::json;

const START: &str = "h90-start.json";
const SAVE: &str = "h90-save.json";
const ACTIVE: &str = "active-save";
const ATTEMPT: &str = "active-save.attempt.json";

pub(super) fn models(algorithm: Option<&str>, path: Option<&Path>) -> Result<Value> {
    match path {
        Some(p) => archive::checked(p)?
            .working_observation()?
            .models(algorithm),
        None => Ok(format::discover(algorithm)),
    }
}

fn id<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v[key]
        .as_str()
        .with_context(|| format!("missing H90 {key}"))
}

fn same(dir: &Path, name: &str, record: &Value) -> Result<()> {
    ensure!(
        archive::member(dir, name)? == serde_json::to_vec_pretty(record)?,
        "inconsistent H90 evidence in {name}"
    );
    Ok(())
}

fn stored(dir: &Path) -> Result<Patch> {
    Patch::parse(&archive::member(dir, "definition.yaml")?)
}

fn target(dir: &Path) -> Result<archive::Checked> {
    let data = archive::checked(dir)?;
    ensure!(data.h90_target(), "expected H90 target evidence");
    Ok(data)
}

fn capture(dir: &Path) -> Result<archive::Checked> {
    live::read(Device::H90, Some(dir), true, true, None)?;
    target(dir)
}

fn current() -> Result<archive::Checked> {
    #[cfg(windows)]
    {
        live::current_h90()
    }
    #[cfg(not(windows))]
    {
        anyhow::bail!("live H90 changes require Windows")
    }
}

fn lock(dir: &Path) -> Result<fs::File> {
    ensure!(
        dir.symlink_metadata()?.is_dir(),
        "expected an H90 session directory"
    );
    let p = dir.join("session.lock");
    ensure!(p.symlink_metadata()?.is_file(), "invalid H90 session lock");
    let lock = fs::File::open(p)?;
    lock.try_lock()
        .context("another process is using this H90 session")?;
    Ok(lock)
}

fn create(dir: &Path) -> Result<fs::File> {
    stage::create(dir)?;
    write_new(&dir.join("session.lock"), &[])?;
    lock(dir)
}

fn save_files(dir: &Path) -> Result<bool> {
    Ok(dir.join(SAVE).try_exists()?
        || dir.join("delivery").try_exists()?
        || dir.join("baseline").try_exists()?
        || dir.join("candidate").try_exists()?)
}

pub(super) fn exists(dir: &Path) -> Result<bool> {
    Ok(dir.join(START).try_exists()? || save_files(dir)? || active_attempt(dir)?)
}

fn start(dir: &Path, tone: &Patch) -> Result<Value> {
    let checked = current()?;
    let obs = checked.working_observation()?;
    let mut review = obs.tone_update(tone, None)?.review().clone();
    if review["can_apply"] == true {
        let _lock = create(dir)?;
        checked.duplicate(&dir.join("initial"))?;
        review["start_id"] = review["preview_id"].clone();
        write_new(&dir.join("definition.yaml"), tone.yaml()?.as_bytes())?;
        write_new(&dir.join(START), &serde_json::to_vec_pretty(&review)?)?;
    }
    Ok(review)
}

struct History {
    start: String,
    count: usize,
    initial: WorkingObservation,
    verified_edit: bool,
    checked: archive::Checked,
    tone: Option<Patch>,
}

impl History {
    fn previous<'a>(
        &'a self,
        obs: &'a WorkingObservation,
    ) -> Option<(&'a WorkingObservation, &'a Patch)> {
        self.tone.as_ref().map(|t| (obs, t))
    }

    fn next(&self, dir: &Path) -> PathBuf {
        dir.join(format!("revision-{:06}", self.count + 1))
    }

    fn open(dir: &Path) -> Result<Self> {
        ensure!(
            !active_attempt(dir)?,
            "H90 session closed by a save attempt. Inspect tone status without retrying"
        );
        Self::replay(dir)
    }

    fn replay(dir: &Path) -> Result<Self> {
        ensure!(!save_files(dir)?, "use a separate H90 working session");
        let checked = target(&dir.join("initial"))?;
        let mut h = Self {
            start: String::new(),
            count: 0,
            initial: checked.working_observation()?,
            checked,
            verified_edit: false,
            tone: None,
        };
        let first = stored(dir)?;
        let mut review = h.initial.tone_update(&first, None)?.review().clone();
        h.start = id(&review, "preview_id")?.to_owned();
        review["start_id"] = h.start.clone().into();
        same(dir, START, &review)?;
        let revisions = fs::read_dir(dir)?
            .collect::<std::io::Result<Vec<_>>>()?
            .iter()
            .filter(|e| e.file_name().to_string_lossy().starts_with("revision-"))
            .count();
        for _ in 0..revisions {
            // A partial revision (including ambiguous delivery) poisons the
            // session. Recompute the preconditions and postconditions from
            // independent observations, never trust the recorded result.
            let step = h.next(dir);
            ensure!(step.symlink_metadata()?.is_dir(), "missing H90 revision");
            let tone = stored(&step)?;
            let previous = h.checked.working_observation()?;
            let before = if step.join("manual").try_exists()? {
                h.verified_edit = false;
                target(&step.join("manual"))?
            } else {
                h.checked
            };
            let obs = before.working_observation()?;
            let last = h.tone.as_ref().map(|t| (&previous, t));
            let plan = obs.tone_update(&tone, last)?;
            let key = id(plan.review(), "preview_id")?.to_owned();
            if h.count == 0 {
                ensure!(key == h.start, "initial H90 approval changed");
            }
            same(&step, "update.json", plan.review())?;
            let out = step.join("working");
            h.checked = if let Some(edit) = plan.approved(&key)? {
                ensure!(
                    out.symlink_metadata()?.is_dir(),
                    "missing H90 working evidence"
                );
                same(&out, "review.json", edit.review())?;
                let after = target(&out.join("after"))?;
                let mut proof = edit.verify(
                    &after.working_observation()?,
                    &archive::member(&out, "events.syx")?,
                )?;
                proof["offline_verification"] = false.into();
                same(&out, "result.json", &proof)?;
                h.verified_edit = true;
                after
            } else {
                ensure!(!out.try_exists()?, "unexpected working write");
                before
            };
            same(
                &step,
                "complete.json",
                &json!({"preview_id":key,"after":h.checked.fingerprint}),
            )?;
            h.count += 1;
            h.tone = Some(tone);
        }
        Ok(h)
    }

    fn save_review<'a>(&self, edited: &'a WorkingObservation) -> Result<ActiveSave<'a>> {
        ensure!(
            self.verified_edit,
            "the current H90 state needs a verified session edit"
        );
        edited.active_save(
            &self.initial,
            self.tone.as_ref().context("no accepted definition")?,
            &self.start,
            self.count,
        )
    }

    fn status(&self) -> Result<Value> {
        Ok(
            json!({"format":"rigzen.h90.session","start_id":self.start,"revisions":self.count,
            "yaml":self.tone.as_ref().map(Patch::yaml).transpose()?,
            "saves":0,"imports":0,"device_access":false,"freshness_proven":false}),
        )
    }
}

fn interrupted(phase: &str, reason: &str) -> Value {
    json!({"format":"rigzen.tone.interrupted","version":1,"mode":"h90","phase":phase,
        "reason":reason,"current_grid_known":false,"can_apply":false,"saved":null,
        "device_access":false,"automatic_retry":false,"freshness_proven":false,
        "action":"Keep the H90 and its journal intact. Inspect the device separately. Never repeat a possible edit or import."})
}

pub(super) fn status(dir: &Path) -> Result<Value> {
    let _lock = lock(dir)?;
    let (phase, result) = if save_files(dir)? {
        ("save", save_status(dir))
    } else if active_attempt(dir)? {
        ("active_save", active_status(dir))
    } else {
        ("working", History::open(dir).and_then(|h| h.status()))
    };
    Ok(result.unwrap_or_else(|e| interrupted(phase, &format!("{e:#}"))))
}

fn active_attempt(dir: &Path) -> Result<bool> {
    Ok(dir.join(ACTIVE).try_exists()? || dir.join(ATTEMPT).try_exists()?)
}

fn active_status(dir: &Path) -> Result<Value> {
    let h = History::replay(dir)?;
    let before = h.checked.working_observation()?;
    let plan = h.save_review(&before)?;
    let out = dir.join(ACTIVE);
    ensure!(
        out.symlink_metadata()?.is_dir(),
        "invalid H90 save evidence"
    );
    same(dir, ATTEMPT, plan.review())?;
    same(&out, "review.json", plan.review())?;
    let after = target(&out.join("after"))?.working_observation()?;
    let observed = plan.verify(&after, &archive::member(&out, "events.syx")?)?;
    let mut status = h.status()?;
    status["saves"] = 1.into();
    status["saved"] = true.into();
    status["closed"] = true.into();
    status["persistence"] = observed;
    Ok(status)
}

fn save_active(opts: &Iteration, dir: &Path, tone: &Patch) -> Result<Value> {
    ensure!(
        !opts.confirm_clean && !opts.simulate && opts.h90_slot.is_none(),
        "use a working session for active H90 saving"
    );
    let _lock = lock(dir)?;
    let h = History::open(dir)?;
    ensure!(
        h.tone.as_ref() == Some(tone),
        "apply the accepted definition in this H90 session before saving"
    );
    let before = h.checked.working_observation()?;
    let plan = h.save_review(&before)?;
    if !opts.device {
        ensure!(
            opts.approve.is_none() && opts.confirm_active.is_none() && !opts.muted,
            "offline H90 review needs no permissions"
        );
        return Ok(plan.review().clone());
    }
    let key = opts
        .approve
        .as_deref()
        .context("use a separate --approve SAVE_ID")?;
    let slot = opts
        .confirm_active
        .context("confirm replacement with --confirm-active SLOT")?;
    ensure!(
        opts.muted && plan.review()["save_id"] == key && plan.review()["slot"] == slot,
        "confirm the reviewed H90 save ID, exact active slot and muted monitoring"
    );
    #[cfg(windows)]
    {
        live::h90_save_active(
            &h.checked,
            plan,
            key,
            slot,
            &dir.join(ACTIVE),
            &dir.join(ATTEMPT),
        )
        .context("H90 save incomplete. Preserve the session, check tone status and do not resend")
    }
    #[cfg(not(windows))]
    anyhow::bail!("H90 active saving requires Windows")
}

fn run_update(
    dir: &Path,
    tone: &Patch,
    start_id: Option<&str>,
    apply: bool,
    preview_id: Option<&str>,
) -> Result<Value> {
    let _lock = lock(dir)?;
    let h = History::open(dir).context(
        "H90 history incomplete or invalid. Inspect before continuing. Do not retry a delivery",
    )?;
    ensure!(!apply || start_id.is_some(), "missing H90 session approval");
    if let Some(key) = start_id {
        ensure!(key == h.start, "wrong H90 editing session");
    }
    let prior = h.checked.working_observation()?;
    let fresh = current()?;
    let obs = fresh.working_observation()?;
    let plan = obs.tone_update(tone, h.previous(&prior))?;
    let mut result = plan.review().clone();
    if h.count == 0 {
        ensure!(
            result["preview_id"] == h.start,
            "initial H90 state or definition changed. Review again in a new session"
        );
    }
    result["start_id"] = h.start.clone().into();
    if !apply {
        return Ok(result);
    }
    ensure!(
        result["can_apply"] == true,
        "H90 update blocked. No edits sent. Review {}",
        result["blockers"]
    );
    let key = id(&result, "preview_id")?.to_owned();
    ensure!(preview_id.is_none_or(|p| p == key), "H90 preview is stale");
    let reviewed = serde_json::to_vec_pretty(plan.review())?;
    let trial = plan.approved(&key)?;
    let changed = fresh.fingerprint != h.checked.fingerprint;
    result["current_observation_verified"] = true.into();
    if trial.is_none() && !changed && h.tone.as_ref() == Some(tone) {
        return Ok(result);
    }
    let step = h.next(dir);
    stage::create(&step)?;
    write_new(&step.join("definition.yaml"), tone.yaml()?.as_bytes())?;
    write_new(&step.join("update.json"), &reviewed)?;
    if changed {
        fresh.duplicate(&step.join("manual"))?;
    }
    let after = if let Some(edit) = trial {
        let out = step.join("working");
        let proof = deliver(&fresh, edit, id(&result, "edit_id")?, &out)?;
        result["verification"] = proof["verification"].clone();
        target(&out.join("after"))?.fingerprint
    } else {
        fresh.fingerprint
    };
    write_new(
        &step.join("complete.json"),
        &serde_json::to_vec_pretty(&json!({"preview_id":key,"after":after}))?,
    )?;
    Ok(result)
}

fn deliver(
    before: &archive::Checked,
    edit: rigzen_core::h90::install::ParameterTrial<'_>,
    key: &str,
    dir: &Path,
) -> Result<Value> {
    #[cfg(windows)]
    {
        live::h90_edit(before, edit, key, dir)
    }
    #[cfg(not(windows))]
    {
        let _ = (before, edit, key, dir);
        anyhow::bail!("live H90 editing requires Windows")
    }
}

fn preview_creation(
    dir: &Path,
    source: &Source,
    baseline: &archive::Checked,
    slot: u8,
    new: bool,
) -> Result<Creation> {
    let playlist = baseline.installation_playlist()?;
    let installer = Installer::source(source, &Default::default(), Some(slot))?;
    // Bind the exact checked INIT bytes into the approval the operator
    // will see. The execution call never chooses a new digest or stage.
    let policy = Policy {
        allowed: [slot].into(),
        init_sha256: Some(playlist.init_digest(slot)?),
    };
    let plan = installer.h90_plan(&playlist, &policy)?;
    let stage = dir.join("candidate");
    if new {
        let staged = plan.stage(&playlist, id(plan.report(), "plan_id")?)?;
        plan.verify_stage(&staged)?;
        crate::source::install::write_stage(&stage, &staged)?;
    }
    let staged = crate::source::read_stage(&stage, plan.report())?;
    plan.creation(staged)
}

fn review_save(creation: &Creation) -> Value {
    let mut review = creation.preview().clone();
    review["save_id"] = review["create_id"].clone();
    review
}

// Reopen a reviewed save entirely from private evidence. An untrusted
// receipt, a saved candidate or a working observation cannot imply success.
fn save_status(dir: &Path) -> Result<Value> {
    ensure!(
        !dir.join(START).try_exists()? && !active_attempt(dir)?,
        "mixed H90 working and save sessions"
    );
    let header: Value = serde_json::from_slice(&archive::member(dir, SAVE)?)?;
    let slot: u8 = serde_json::from_value(header["slot"].clone())?;
    ensure!((1..=99).contains(&slot), "invalid H90 save destination");
    let yaml = stored(dir)?.yaml()?;
    let source = Source::parse(yaml.as_bytes())?;
    let baseline = target(&dir.join("baseline"))?;
    let creation = preview_creation(dir, &source, &baseline, slot, false)?;
    let review = review_save(&creation);
    same(dir, SAVE, &review)?;
    let key = id(&review, "save_id")?;
    let attempt = format!("h90-{key}.attempt.json");
    let delivery = dir.join("delivery");
    let mut data = json!({"format":"rigzen.h90.save_status","version":1,
        "slot":slot,"save_id":key,"yaml":yaml,"saved":null,"state":"reviewed",
        "device_access":false,"freshness_proven":false,"recall_verified":false,
        "automatic_retry":false,"saved_readback_verified":false,"device_write_proven":false});
    if !delivery.try_exists()? {
        ensure!(
            !dir.join(attempt).try_exists()?,
            "missing H90 delivery journal after intent"
        );
        return Ok(data);
    }
    let record = archive::member(dir, &attempt)?;
    let (proof, verified) =
        crate::h90_create::reconcile(&creation, &delivery, &delivery.join("after"), Some(&record))?;
    if verified {
        data["state"] = "saved_readback_matched".into();
        data["saved_readback_verified"] = true.into();
        data["saved"] = true.into();
    } else {
        data = interrupted(
            "save",
            "H90 response, saved program or preservation check incomplete",
        );
    }
    data["evidence"] = proof;
    Ok(data)
}

fn save(opts: &Iteration, dir: &Path, tone: &Patch, slot: u8) -> Result<Value> {
    let yaml = tone.yaml()?;
    let source = Source::parse(yaml.as_bytes())?;
    let new = !dir.try_exists()?;
    if opts.approve.is_some() {
        ensure!(
            !new && opts.confirm_clean && opts.muted,
            "H90 creation needs a reviewed save, --muted and --confirm-clean"
        );
    } else {
        ensure!(
            !opts.muted && !opts.confirm_clean,
            "save review takes no edit permissions"
        );
    }
    let _lock = if new { create(dir)? } else { lock(dir)? };
    ensure!(
        !dir.join(START).try_exists()? && !active_attempt(dir)?,
        "use a separate H90 save session"
    );
    let out = dir.join("delivery");
    ensure!(
        !out.try_exists()?,
        "H90 import already attempted. Inspect the journal without repeating"
    );
    let baseline = if new {
        write_new(&dir.join("definition.yaml"), yaml.as_bytes())?;
        capture(&dir.join("baseline"))?
    } else {
        target(&dir.join("baseline"))?
    };
    ensure!(stored(dir)? == *tone, "H90 definition changed after review");
    let creation = preview_creation(dir, &source, &baseline, slot, new)?;
    let review = review_save(&creation);
    if new {
        write_new(&dir.join(SAVE), &serde_json::to_vec_pretty(&review)?)?;
    }
    same(dir, SAVE, &review)?;
    let Some(key) = opts.approve.as_ref() else {
        return Ok(review);
    };
    let permit = creation.authorize(key, opts.confirm_clean)?;
    let attempt = dir.join(format!("h90-{key}.attempt.json"));
    ensure!(
        !attempt.try_exists()?,
        "prior H90 delivery intent. Do not retry"
    );
    #[cfg(windows)]
    {
        live::h90_create(permit, &out, &attempt)
    }
    #[cfg(not(windows))]
    {
        let _ = permit;
        anyhow::bail!("H90 program creation requires Windows")
    }
}

pub(super) fn run(opts: &Iteration, task: Task, bytes: &[u8]) -> Result<Value> {
    let tone = Patch::parse(bytes)?;
    ensure!(
        opts.mic_map.is_none() && opts.position.is_none() && !opts.simulate,
        "QC options do not apply to H90 programs"
    );
    if let Some(folder) = &opts.capture {
        ensure!(
            task == Task::Preview,
            "an H90 archive is for offline preview only"
        );
        let obs = target(folder)?.working_observation()?;
        let mut data = obs.tone_update(&tone, None)?.review().clone();
        data["device_access"] = false.into();
        data["freshness_proven"] = false.into();
        return Ok(data);
    }
    let dir = opts
        .session
        .as_deref()
        .context("supply a private session folder")?;
    if task == Task::Save && opts.h90_slot.is_none() {
        return save_active(opts, dir, &tone);
    }
    ensure!(
        opts.device && cfg!(windows),
        "preview offline with --capture, or use --device on Windows"
    );
    if task == Task::Save
        && let Some(slot) = opts.h90_slot
    {
        ensure!(
            opts.confirm_active.is_none(),
            "cannot combine active save and import"
        );
        return save(opts, dir, &tone, slot);
    }
    ensure!(
        opts.h90_slot.is_none() && !opts.confirm_clean && opts.confirm_active.is_none(),
        "only tone save accepts an H90 destination"
    );
    if task == Task::Preview {
        ensure!(
            opts.approve.is_none() && !opts.muted,
            "H90 preview takes no edit permissions"
        );
        if !dir.try_exists()? {
            return start(dir, &tone);
        }
        return run_update(dir, &tone, None, false, None);
    }
    ensure!(
        opts.muted && opts.approve.is_some(),
        "H90 changes require --muted and --approve START_ID"
    );
    run_update(dir, &tone, opts.approve.as_deref(), true, None)
}

pub(super) struct Editor {
    dir: PathBuf,
    id: String,
    expires: std::time::Instant,
    stopped: bool,
}

impl Editor {
    pub(super) fn attach(dir: PathBuf, id: String) -> Result<Self> {
        ensure!(cfg!(windows), "live H90 editing requires Windows");
        let history = status(&dir)?;
        ensure!(
            history["start_id"] == id && history["revisions"] != 0 && history["saves"] == 0,
            "attach only to an applied H90 session"
        );
        Ok(Self {
            dir,
            id,
            expires: std::time::Instant::now() + std::time::Duration::from_secs(3600),
            stopped: false,
        })
    }
    fn check(&self) -> Result<()> {
        ensure!(
            !self.stopped && std::time::Instant::now() < self.expires,
            "H90 session stopped or expired"
        );
        Ok(())
    }
    pub(super) fn status(&self) -> Result<Value> {
        self.check()?;
        let record = status(&self.dir)?;
        ensure!(
            record["start_id"] == self.id && record["saves"] == 0,
            "H90 session changed or closed"
        );
        Ok(record)
    }
    pub(super) fn models(&self, q: Option<&str>) -> Result<Value> {
        self.check()?;
        let _lock = lock(&self.dir)?;
        let h = History::open(&self.dir)?;
        ensure!(self.id == h.start, "H90 session changed");
        h.checked.working_observation()?.models(q)
    }
    pub(super) fn preview(&self, tone: &Patch) -> Result<Value> {
        self.check()?;
        run_update(&self.dir, tone, Some(&self.id), false, None)
    }
    pub(super) fn apply(&mut self, tone: &Patch, key: &str) -> Result<Value> {
        self.check()?;
        self.stopped = true;
        let data = run_update(&self.dir, tone, Some(&self.id), true, Some(key))?;
        ensure!(data["can_apply"] == true, "H90 edit no longer possible");
        self.stopped = false;
        Ok(data)
    }
}
