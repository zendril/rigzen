//! Reviewed live changes on a single, independently recalled native program.
//! The operator supplies paths. A repeated selection can additionally
//! reference checked sibling journals through its local continuation record.
use crate::{archive, h90_factory, read, rig_install};
use anyhow::{Context, Result, ensure};
use clap::Args;
use rigzen_core::h90::{
    factory::Library,
    install::{
        ClosedLibraryReturn, LiveRequest, LiveRevision, LiveSession, LiveTone, RecallObservation,
        RestoredLibrary,
    },
    tone::{NativeDraft, NativeLibrary},
};
use serde_json::Value;
use std::path::{Path, PathBuf};
mod mcp;
pub(crate) use mcp::attach_sound;
mod save;
pub(crate) use save::{RecordedSave, Save, recorded};

pub(crate) const MAX_HISTORY: usize = 128;

#[derive(Args)]
pub(crate) struct Edit {
    /// Original pinned library definition or a live tone containing it.
    source: PathBuf,
    #[arg(long)]
    library: PathBuf,
    /// Journal from the matching outward library selection.
    #[arg(long)]
    selection: PathBuf,
    /// Up to 128 verified revisions, earliest first. The final entry is reserved for restoration.
    #[arg(long)]
    history: Vec<PathBuf>,
    /// Offline JSON request for an assignment in a separately named draft.
    /// Supply name, side, control, assignment and optional setting after removal.
    #[arg(long,conflicts_with_all=["changes","restore","revision","verify","mcp","exercise","exercise_knobs","exercise_positions","save_trial","audition","refresh","execute"])]
    assignment_draft: Option<String>,
    /// Offline only. Compare one accepted edit with a separate saved copy at a former INIT.
    #[arg(long, requires = "history", conflicts_with_all = ["assignment_draft","changes","restore","revision","verify","refresh","mcp","exercise","exercise_knobs","exercise_positions","save_trial","audition","execute"])]
    inspect_taper: Option<PathBuf>,
    /// Verify an ordinary outward selection of the observed saved copy, offline.
    #[arg(long, requires = "inspect_taper")]
    taper_recall: Option<PathBuf>,
    /// JSON changes with side, control and value (number or one of the exact display_choices).
    #[arg(long, conflicts_with_all = ["restore", "verify", "revision"])]
    changes: Option<String>,
    /// YAML or JSON document with an operation and a list of changes.
    #[arg(long, conflicts_with_all = ["restore", "verify"])]
    revision: Option<PathBuf>,
    /// Preview the complete settings in a live tone. Omitted controls revert to the recalled values.
    #[arg(long, conflicts_with_all=["changes","restore","revision","verify","mcp"])]
    audition: bool,
    /// Verify a fresh repeat and exactly reverse every change.
    #[arg(long, requires = "changes")]
    exercise: bool,
    /// Propose one reversible test per eligible effect knob on both sides, excluding gains and bypass.
    #[arg(long, conflicts_with_all=["changes","restore","revision","verify","mcp","exercise","audition","refresh"])]
    exercise_knobs: bool,
    /// Test only listed legacy knob positions, optionally narrowed by --changes. Each test reverses.
    /// An additional_position_trial requires its own --changes entry by itself and the previous history.
    #[arg(long, conflicts_with_all=["restore","revision","verify","mcp","exercise","exercise_knobs","save_trial","audition","refresh"])]
    exercise_positions: bool,
    /// Propose a working edit using knobs with checked native save fields. No save or recall.
    #[arg(long, conflicts_with_all=["history","changes","restore","revision","verify","mcp","exercise","exercise_knobs","audition","refresh"])]
    save_trial: bool,
    /// Revert only this verified session's edits.
    #[arg(long, requires = "history", conflicts_with = "verify")]
    restore: bool,
    /// Recompute a journal offline after replaying the supplied history.
    #[arg(long, conflicts_with = "execute")]
    verify: Option<PathBuf>,
    /// Read the selected H90 and its 99 programs into a new folder. Protect eligible manual changes.
    #[arg(long, conflicts_with_all=["changes","restore","revision","verify","execute","mcp","audition"])]
    refresh: Option<PathBuf>,
    /// Serve this selection over stdio with offline control discovery and previews.
    #[arg(long, conflicts_with_all = ["changes", "revision", "restore", "exercise", "verify", "execute"])]
    mcp: bool,
    /// Permit one approved working revision at a time from MCP on Windows.
    #[arg(long, requires_all = ["mcp", "muted", "out"], group = "h90_live_output")]
    allow_edits: bool,
    /// Apply one explicitly approved CLI revision to the working program on Windows.
    #[arg(long, requires_all = ["muted", "approve", "out"], group = "h90_live_output")]
    execute: bool,
    /// Confirm monitoring is isolated throughout the operation or MCP session.
    #[arg(long, requires = "h90_live_output")]
    muted: bool,
    /// Exact edit_id from the offline preview.
    #[arg(long, requires = "execute", conflicts_with = "mcp")]
    approve: Option<String>,
    /// New private journal folder. Attached MCP creates numbered revisions inside it.
    #[arg(long, requires = "h90_live_output")]
    out: Option<PathBuf>,
}

pub(crate) fn step_name(index: usize, part: &str) -> String {
    format!("step-{index:03}-{part}.syx")
}

fn replay(session: &mut LiveSession, dir: &Path, strict: bool) -> Result<Value> {
    ensure!(
        dir.symlink_metadata()?.is_dir(),
        "expected H90 revision folder"
    );
    if dir.join("refresh.json").try_exists()? {
        ensure!(
            std::fs::read_dir(dir)?.count() == 2,
            "unexpected files in H90 observation"
        );
        let recorded = archive::member(dir, "refresh.json")?;
        let report =
            session.refresh(archive::checked(&dir.join("after"))?.working_observation()?)?;
        ensure!(
            recorded == serde_json::to_vec_pretty(&report)?,
            "H90 observation differs from recorded history"
        );
        return Ok(report);
    }
    let bytes = archive::member(dir, "review.json")?;
    let review: Value = serde_json::from_slice(&bytes)?;
    let request: LiveRequest = serde_json::from_value(review["request"].clone())?;
    let mut plan = session.replay_plan(&request, &bytes)?;
    if strict || matches!(request, LiveRequest::ExercisePositions { .. }) {
        delivery_marker(dir, &review)?;
    }
    let recorded = crate::h90_library_create::result_recorded(dir)?;
    let after = archive::checked(&dir.join("after"))?.working_observation()?;
    let mut expected =
        std::collections::BTreeSet::from(["review.json".to_string(), "after".to_string()]);
    let mut independent_final = false;
    let mut recheck = None;
    for i in 1..=plan.len() {
        if !recorded && !dir.join(step_name(i, "events")).try_exists()? {
            break;
        }
        ensure!(!independent_final, "missing intermediate H90 observation");
        expected.insert(step_name(i, "events"));
        // An exercise can also stop after the snapshot, before the
        // repeat. Retain that snapshot and require two matching full reads.
        // Never replace a surviving repeat, even if it fails validation.
        if !recorded
            && plan.needs_repeat()
            && !dir.join(step_name(i, "repeat")).try_exists()?
            && dir.join("recheck").try_exists()?
        {
            let snapshot = step_name(i, "snapshot");
            let first = if dir.join(&snapshot).try_exists()? {
                let original = archive::member(dir, &snapshot)?;
                if !matches!(request, LiveRequest::ExercisePositions { .. }) {
                    check_retained_probe(dir, &review, &original)?;
                }
                expected.insert(snapshot);
                original
            } else {
                archive::member(&dir.join("after"), "snapshot.syx")?
            };
            expected.insert("recheck".to_owned());
            recheck = Some((i, first));
            break;
        }
        if plan.needs_repeat() {
            expected.insert(step_name(i, "repeat"));
        }
        let member = |part| archive::member(dir, &step_name(i, part));
        let repeat = plan.needs_repeat().then(|| member("repeat")).transpose()?;
        let snapshot =
            if !recorded && repeat.is_none() && !dir.join(step_name(i, "snapshot")).try_exists()? {
                independent_final = true;
                archive::member(&dir.join("after"), "snapshot.syx")?
            } else {
                expected.insert(step_name(i, "snapshot"));
                member("snapshot")?
            };
        plan.observe(&member("events")?, &snapshot, repeat.as_deref())
            .with_context(|| format!("H90 recorded step {i}"))?;
    }
    if !recorded {
        let change = matches!(request, LiveRequest::Change { .. });
        let restore = matches!(request, LiveRequest::Restore {});
        let checked_position = matches!(request, LiveRequest::ExercisePositions { .. })
            && recheck.is_none()
            && dir.join("recheck").try_exists()?;
        if change || restore || checked_position {
            // Never accept an abbreviated ordinary change as an exercise
            // or as a completed, saveable edit. Require both full reads and
            // the original delivery marker even when every step survived.
            delivery_marker(dir, &review)?;
            expected.insert("recheck".to_owned());
        }
        for f in std::fs::read_dir(dir)? {
            let name = f?
                .file_name()
                .into_string()
                .map_err(|_| anyhow::anyhow!("invalid H90 journal member"))?;
            ensure!(
                expected.remove(&name),
                "unexpected H90 journal member after interruption"
            );
        }
        ensure!(expected.is_empty(), "incomplete H90 observation");
        if change {
            return plan.rechecked_change(
                session,
                after,
                archive::checked(&dir.join("recheck"))?.working_observation()?,
            );
        }
        if restore {
            ensure!(
                !independent_final,
                "missing original H90 restoration snapshot"
            );
            return plan.rechecked_position_restore(
                session,
                after,
                archive::checked(&dir.join("recheck"))?.working_observation()?,
            );
        }
        if let Some((i, first)) = recheck {
            let second = dir.join("recheck");
            return plan.rechecked_probe(
                session,
                &archive::member(dir, &step_name(i, "events"))?,
                after,
                &first,
                archive::checked(&second)?.working_observation()?,
                &archive::member(&second, "snapshot.syx")?,
            );
        }
        if checked_position {
            ensure!(!independent_final, "missing H90 position snapshot");
            return plan.rechecked_position_probe(
                session,
                after,
                archive::checked(&dir.join("recheck"))?.working_observation()?,
            );
        }
        return plan.interrupted(session, after);
    }
    ensure!(
        !strict || std::fs::read_dir(dir)?.count() == expected.len() + 1,
        "unexpected H90 revision journal members"
    );
    let report = plan.finish(session, after)?;
    ensure!(
        archive::member(dir, "result.json")? == serde_json::to_vec_pretty(&report)?,
        "H90 revision receipt differs from independently replayed observations"
    );
    Ok(report)
}

fn resume(
    draft: &NativeDraft,
    first: &RecallObservation,
    selection: &Path,
    history: &[PathBuf],
) -> Result<LiveSession> {
    let prior = crate::h90_select::previous(draft, first, selection)?;
    ensure!(history.len() <= MAX_HISTORY, "too many H90 revisions");
    let clean = archive::checked(&selection.join("after"))?.working_observation()?;
    let mut session = draft.audition_session(first, clean, prior.as_ref())?;
    for (i, root) in history.iter().enumerate() {
        replay(&mut session, root, prior.is_some())
            .with_context(|| format!("invalid H90 history at revision {}", i + 1))?;
    }
    Ok(session)
}

// Only called with strict replay results. The core has verified the delivery
// evidence, original notification and both complete reads. The missing
// repeat can close a prior session only when the final, separate restoration
// delivered the exact inverse from that one-movement exercise. For position
// probes the UI units may differ, so compare the encoded property.
fn closed_probe(probe: &Value, restore: &Value) -> bool {
    let checked = &probe["rechecked_probe"];
    let inverse = &probe["steps"][1];
    let actual = &restore["steps"][0];
    matches!(
        probe["request"]["operation"].as_str(),
        Some("exercise" | "exercise_positions")
    ) && probe["edit_count"] == 2
        && probe["require_restoration"] == true
        && probe["interrupted_after"] == 1
        && checked["step"] == 1
        && checked["restoration_required"] == true
        && probe["verification"]["steps"][0]["verified"] == true
        && probe["verification"]["working_restored"] == false
        && inverse["reverse"] == true
        && inverse["property_sha256"].is_string()
        && restore["request"]["operation"] == "restore"
        && restore["edit_count"] == 1
        && actual["reverse"] == true
        && actual["property_sha256"] == inverse["property_sha256"]
        && restore["verification"]["steps"][0]["verified"] == true
        && restore["verification"]["working_restored"] == true
}

/// Replay the prior session only to validate its return. No measurements
/// from that session transfer to the next audition.
pub(crate) fn prior_restoration(
    draft: &NativeDraft,
    first: &RecallObservation,
    selection: &Path,
    history: &[PathBuf],
    previous: Option<&ClosedLibraryReturn>,
) -> Result<Option<RestoredLibrary>> {
    if history.is_empty() {
        return Ok(None);
    }
    ensure!(history.len() <= MAX_HISTORY, "too many prior H90 revisions");
    let clean = archive::checked(&selection.join("after"))?.working_observation()?;
    let mut session = draft.audition_session(first, clean, previous)?;
    let mut needs_restore = false;
    for (i, dir) in history.iter().enumerate() {
        let complete = crate::h90_library_create::result_recorded(dir)?;
        let checked = replay(&mut session, dir, true)?;
        ensure!(
            !needs_restore || complete && checked["request"]["operation"] == "restore",
            "missing completed H90 restoration after a stopped position"
        );
        if !complete && checked["rechecked_probe"].is_object() {
            let [restore] = &history[i + 1..] else {
                anyhow::bail!("expected one final H90 restoration after the stopped exercise");
            };
            ensure!(
                crate::h90_library_create::result_recorded(restore)?
                    && closed_probe(&checked, &replay(&mut session, restore, true)?),
                "missing completed inverse of the stopped H90 exercise"
            );
            break;
        }
        needs_restore = !complete;
        ensure!(
            complete || checked["rechecked_position_probe"].is_object(),
            "incomplete H90 revision cannot support another audition"
        );
    }
    ensure!(!needs_restore, "unfinished H90 position recovery");
    Ok(Some(session.restored()?))
}

pub(crate) fn restored(
    draft: &NativeDraft,
    first: &RecallObservation,
    selection: &Path,
    history: &[PathBuf],
) -> Result<RestoredLibrary> {
    if let Some((dir, prior)) = history.split_last()
        && let Some(review) = interrupted_position_review(dir)?
    {
        let session = resume(draft, first, selection, &[])?;
        return Ok(position_return(session, selection, prior, dir, &review)?.1);
    }
    if let [dir] = history
        && let Some(review) = interrupted_delay_review(dir)?
    {
        let session = resume(draft, first, selection, &[])?;
        return Ok(delay_return(session, dir, &review)?.1);
    }
    resume(draft, first, selection, history)?.restored()
}

// A stopped two-step timing movement is never usable history. Inspect the
// retained witnesses only for an offline report or a guarded discard.
struct PositionJournal {
    review: Vec<u8>,
    delivery: Vec<u8>,
}

fn interrupted_position_review(dir: &Path) -> Result<Option<PositionJournal>> {
    if !dir.join("recheck").try_exists()? || !dir.join(step_name(2, "snapshot")).try_exists()? {
        return Ok(None);
    }
    let raw = archive::member(dir, "review.json")?;
    let review: Value = serde_json::from_slice(&raw)?;
    if review["request"]["operation"] != "exercise_positions" || review["edit_count"] != 2 {
        return Ok(None);
    }
    ensure!(
        dir.symlink_metadata()?.is_dir()
            && !crate::h90_library_create::result_recorded(dir)?
            && std::fs::read_dir(dir)?.count() == 8,
        "expected one stopped H90 position pair, forward repeat and two full reads"
    );
    Ok(Some(PositionJournal {
        review: raw,
        delivery: delivery_marker(dir, &review)?,
    }))
}

// Only inspect a freshly replayed report. This is local to an audited
// discard and cannot supply a receipt for another audition or a save.
fn fully_reversed_position(report: &Value) -> bool {
    let proof = &report["verification"];
    report["request"]["operation"] == "exercise_positions"
        && report["reconstructed_from_observations"] == true
        && report["require_restoration"] == true
        && report["edit_count"] == 2
        && report["interrupted_after"] == 2
        && proof["working_restored"] == true
        && proof["zero_write_repeats"] == 1
        && proof["saved_programs_unchanged"] == 99
        && proof["steps"]
            .as_array()
            .is_some_and(|steps| steps.len() == 2 && steps.iter().all(|s| s["verified"] == true))
}

fn position_return(
    mut session: LiveSession,
    selection: &Path,
    history: &[PathBuf],
    dir: &Path,
    journal: &PositionJournal,
) -> Result<(Value, RestoredLibrary)> {
    ensure!(history.len() < MAX_HISTORY, "too many H90 revisions");
    crate::h90_select::position_origin(selection, history, dir)?;
    for prior in history {
        let recorded = crate::h90_library_create::result_recorded(prior)?;
        let checked = replay(&mut session, prior, true)?;
        if !recorded {
            // The final inventory may have failed after the exact reversal.
            // Require every original witness plus the separate full read.
            // This prior movement cannot add a measured control to the session.
            ensure!(
                fully_reversed_position(&checked)
                    && archive::member(prior, &step_name(1, "snapshot"))?
                        == archive::member(prior, &step_name(1, "repeat"))?
                    && archive::member(prior, &step_name(2, "snapshot"))?
                        == archive::member(&prior.join("after"), "snapshot.syx")?,
                "stopped H90 position requires complete prior revisions"
            );
        }
    }
    let step = |index, part| archive::member(dir, &step_name(index, part));
    let stopped = step(2, "snapshot")?;
    for folder in ["after", "recheck"] {
        ensure!(
            archive::member(&dir.join(folder), "snapshot.syx")? == stopped,
            "stopped H90 position differs from an independent read"
        );
    }
    session.interrupted_position_return(
        &journal.review,
        &journal.delivery,
        [
            &step(1, "events")?,
            &step(1, "snapshot")?,
            &step(1, "repeat")?,
        ],
        [&step(2, "events")?, &stopped],
        archive::checked(&dir.join("after"))?.working_observation()?,
        archive::checked(&dir.join("recheck"))?.working_observation()?,
    )
}

// For an interrupted ordinary exercise, retain the original forward
// snapshot. The full reads must both reproduce it before the core replays
// the notification, validates the restoration boundary and checks all slots.
fn check_retained_probe(dir: &Path, review: &Value, original: &[u8]) -> Result<()> {
    ensure!(
        review["request"]["operation"] == "exercise" && !original.is_empty(),
        "expected an interrupted H90 exercise snapshot"
    );
    delivery_marker(dir, review)?;
    for folder in ["after", "recheck"] {
        ensure!(
            archive::member(&dir.join(folder), "snapshot.syx")? == original,
            "H90 exercise snapshot differs from independent read"
        );
    }
    Ok(())
}

fn delivery_marker(dir: &Path, review: &Value) -> Result<Vec<u8>> {
    let id = review["edit_id"].as_str().context("missing H90 edit ID")?;
    let parent = dir.parent().context("missing H90 journal parent")?;
    ensure!(
        id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid H90 delivery marker"
    );
    let bytes = archive::member(parent, &format!("h90-live-{id}.attempt.json"))?;
    ensure!(
        bytes == crate::DELIVERY_INTENT,
        "invalid H90 delivery marker"
    );
    Ok(bytes)
}

// This exceptional journal cannot become a usable live history. It may
// only be inspected offline or bound to the original guarded return.
fn interrupted_delay_review(dir: &Path) -> Result<Option<Vec<u8>>> {
    if !dir.join("recheck").try_exists()? || !dir.join(step_name(1, "repeat")).try_exists()? {
        return Ok(None);
    }
    let raw = archive::member(dir, "review.json")?;
    let review: Value = serde_json::from_slice(&raw)?;
    if review["request"]["operation"] != "exercise"
        || review["request"]["changes"][0]["control"] != "Pre Delay"
        || review["edit_count"] != 2
    {
        return Ok(None);
    }
    ensure!(
        dir.symlink_metadata()?.is_dir() && std::fs::read_dir(dir)?.count() == 6,
        "expected exactly one interrupted H90 delay step and two full reads"
    );
    delivery_marker(dir, &review)?;
    Ok(Some(raw))
}

fn delay_return(
    session: LiveSession,
    dir: &Path,
    review: &[u8],
) -> Result<(Value, RestoredLibrary)> {
    session.interrupted_pre_delay_return(
        review,
        &archive::member(dir, &step_name(1, "events"))?,
        &archive::member(dir, &step_name(1, "snapshot"))?,
        &archive::member(dir, &step_name(1, "repeat"))?,
        archive::checked(&dir.join("after"))?.working_observation()?,
        archive::checked(&dir.join("recheck"))?.working_observation()?,
    )
}

/// Selection always refers to the original saved program. Adjustments in
/// the live tone require an independent preview and approval after recall.
pub(crate) fn original(input: &[u8]) -> Result<Vec<u8>> {
    match LiveTone::parse(input) {
        Ok(tone) => tone.program_bytes(),
        Err(_) => Ok(input.to_vec()),
    }
}

pub(crate) fn require_recall_feedback(feedback: &Value) -> Result<()> {
    ensure!(
        feedback["working_body_match"] == true && feedback["property_value_match"] == true,
        "require matching H90 recall notifications"
    );
    Ok(())
}

pub(crate) fn open(
    source: &[u8],
    library: &Path,
    selection: &Path,
    history: &[PathBuf],
) -> Result<(LiveSession, Library)> {
    let intent: Value = serde_json::from_slice(&archive::member(selection, "intent.json")?)?;
    let slot: u8 = serde_json::from_value(intent["slot"].clone())?;
    ensure!(
        (1..=99).contains(&slot) && intent["library_trial"] == "recall",
        "expected a library recall"
    );
    let (first, feedback) = rig_install::recorded_library(selection, slot)?;
    require_recall_feedback(&feedback)?;
    let lib = h90_factory::load(library, first.before.device_profile()?)?;
    let draft = NativeLibrary::new(&lib)?.compile(&original(source)?, None)?;
    Ok((resume(&draft, &first, selection, history)?, lib))
}

fn check_history(history: usize, request: &LiveRequest, empty: bool) -> Result<()> {
    ensure!(
        history > 0 || !matches!(request, LiveRequest::Restore {}),
        "no recorded H90 revisions to restore"
    );
    // A matching request produces no journal. At the limit it can still
    // perform a fresh equality check without extending the history.
    if empty {
        return Ok(());
    }
    ensure!(history < MAX_HISTORY, "H90 session history is full");
    ensure!(
        history < MAX_HISTORY - 1 || matches!(request, LiveRequest::Restore {}),
        "the last H90 history entry is reserved for restoration"
    );
    Ok(())
}

fn plan(session: &LiveSession, request: &LiveRequest, history: usize) -> Result<LiveRevision> {
    let revision = session.plan(request)?;
    check_history(history, request, revision.is_empty())?;
    Ok(revision)
}

fn refresh(session: &mut LiveSession, history: usize, out: &Path) -> Result<Value> {
    ensure!(
        history < MAX_HISTORY - 1,
        "reserve the last history entry for restoration"
    );
    #[cfg(windows)]
    {
        crate::live::h90_refresh(session, out)
    }
    #[cfg(not(windows))]
    {
        let _ = (session, out);
        anyhow::bail!("H90 working observations require Windows")
    }
}

fn apply(
    session: &mut LiveSession,
    request: &LiveRequest,
    history: usize,
    id: &str,
    dir: &Path,
) -> Result<Value> {
    apply_before(session, request, history, id, dir, None)
}

fn apply_before(
    session: &mut LiveSession,
    request: &LiveRequest,
    history: usize,
    id: &str,
    dir: &Path,
    expires: Option<std::time::Instant>,
) -> Result<Value> {
    let revision = plan(session, request, history)?;
    ensure!(
        revision.review()["edit_id"] == id,
        "stale H90 edit approval"
    );
    #[cfg(windows)]
    {
        crate::live::h90_revision(session, revision, id, dir, expires)
    }
    #[cfg(not(windows))]
    {
        let _ = (dir, expires);
        anyhow::bail!("live H90 editing requires Windows")
    }
}

impl Edit {
    pub(crate) fn dispatch(self) -> Result<()> {
        if self.mcp {
            ensure!(
                self.allow_edits == self.muted && self.allow_edits == self.out.is_some(),
                "live H90 MCP requires --allow-edits, --muted and --out together"
            );
            let (session, library) = open(
                &read(&self.source)?,
                &self.library,
                &self.selection,
                &self.history,
            )?;
            return mcp::serve(session, library, self.history.len(), self.out);
        }
        println!("{}", serde_json::to_string_pretty(&self.run()?)?);
        Ok(())
    }

    pub(crate) fn run(self) -> Result<Value> {
        let source = read(&self.source)?;
        if let Some(dir) = &self.verify
            && let Some(review) = interrupted_position_review(dir)?
        {
            let (session, _) = open(&source, &self.library, &self.selection, &[])?;
            let mut report =
                position_return(session, &self.selection, &self.history, dir, &review)?.0;
            report["offline_verification"] = true.into();
            return Ok(report);
        }
        let (mut session, library) = open(&source, &self.library, &self.selection, &self.history)?;
        if let Some(dir) = &self.inspect_taper {
            let [edit] = self.history.as_slice() else {
                anyhow::bail!("use one complete H90 change journal directly after selection");
            };
            let review: Value = serde_json::from_slice(&archive::member(edit, "review.json")?)?;
            ensure!(
                review["request"]["operation"] == "change"
                    && review["edit_count"] == 1
                    && crate::h90_library_create::result_recorded(edit)?,
                "expected one complete H90 working change"
            );
            delivery_marker(edit, &review)?;
            let recall = self
                .taper_recall
                .as_deref()
                .map(save::reference_recall)
                .transpose()?;
            return session.inspect_taper(
                &library,
                &LiveTone::parse(&source)?,
                &archive::checked(dir)?.installation_playlist()?,
                recall.as_ref(),
            );
        }
        if let Some(input) = self.assignment_draft {
            let value = rigzen_core::source::Adjustment::literal(input)?;
            let request: mcp::AssignmentDraft = serde_json::from_value(value)?;
            return request.plan(&session, &library);
        }
        if let Some(dir) = self.refresh {
            return refresh(&mut session, self.history.len(), &dir);
        }
        if let Some(dir) = self.verify {
            let mut report = if self.history.is_empty()
                && let Some(review) = interrupted_delay_review(&dir)?
            {
                delay_return(session, &dir, &review)?.0
            } else {
                replay(
                    &mut session,
                    &dir,
                    crate::h90_select::has_previous(&self.selection)?,
                )?
            };
            report["offline_verification"] = true.into();
            return Ok(report);
        }
        let request = if self.save_trial {
            session.save_trial(&library)?
        } else if self.exercise_knobs {
            session.knob_exercise()?
        } else if self.exercise_positions {
            session.position_exercise(
                self.changes
                    .as_deref()
                    .map(serde_json::from_str)
                    .transpose()?,
            )?
        } else if self.audition {
            session.tone_request(&LiveTone::parse(&source)?)?
        } else if let Some(path) = self.revision {
            LiveRequest::parse(&read(&path)?)?
        } else if let Some(s) = self.changes {
            let changes = mcp::live_changes(
                serde_json::from_str(&s)?,
                (!self.exercise).then_some(&session),
            )?;
            if self.exercise {
                LiveRequest::Exercise { changes }
            } else {
                LiveRequest::Change { changes }
            }
        } else if self.restore {
            LiveRequest::Restore {}
        } else {
            ensure!(!self.execute, "provide a revision to execute");
            return controls(&session, &library);
        };
        if !self.execute {
            return plan(&session, &request, self.history.len())?
                .preview_with_saving(&session, &library);
        }
        ensure!(self.muted, "isolate monitoring before editing");
        let id = self.approve.context("missing H90 revision ID")?;
        let out = self.out.context("missing H90 journal path")?;
        apply(&mut session, &request, self.history.len(), &id, &out)
    }
}

fn controls(session: &LiveSession, library: &Library) -> Result<Value> {
    let mut report = session.controls_with_saving(library)?;
    report["tone"] = if report["restoration_required"] == true {
        Value::Null
    } else {
        session.tone()?
    };
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::{LiveRequest, MAX_HISTORY, check_history};
    use crate::Cli;
    use clap::Parser;

    #[test]
    fn taper_inspection_requires_a_history_and_cannot_open_a_device() {
        let accepts = |extra: &[&str]| {
            Cli::try_parse_from(
                [
                    "rigzen",
                    "h90-live",
                    "tone.yaml",
                    "--library",
                    "examples",
                    "--selection",
                    "selected",
                ]
                .into_iter()
                .chain(extra.iter().copied()),
            )
            .is_ok()
        };
        let mut args = vec!["--inspect-taper", "reference"];
        assert!(!accepts(&args));
        assert!(!accepts(&[
            "--history",
            "changed",
            "--taper-recall",
            "outward"
        ]));
        args.extend(["--history", "changed"]);
        assert!(accepts(&args));
        args.extend(["--taper-recall", "outward"]);
        assert!(accepts(&args));
        for conflict in [
            &["--mcp"][..],
            &["--refresh", "fresh"],
            &["--changes", "[]"],
            &["--verify", "observed"],
            &["--audition"],
            &[
                "--execute",
                "--muted",
                "--approve",
                "approval",
                "--out",
                "run",
            ],
        ] {
            assert!(!accepts(&[args.as_slice(), conflict].concat()));
        }
    }

    #[test]
    fn discard_accepts_only_a_fully_reversed_prior_position_without_a_receipt() {
        let report = serde_json::json!({
            "request":{"operation":"exercise_positions"},
            "reconstructed_from_observations":true,
            "require_restoration":true, "interrupted_after":2, "edit_count":2,
            "verification":{"steps":[{"verified":true},{"verified":true}],
                "working_restored":true, "saved_programs_unchanged":99, "zero_write_repeats":1}
        });
        assert!(super::fully_reversed_position(&report));
        for field in [
            "/request/operation",
            "/reconstructed_from_observations",
            "/require_restoration",
            "/interrupted_after",
            "/edit_count",
            "/verification/steps/0/verified",
            "/verification/steps/1/verified",
            "/verification/working_restored",
            "/verification/saved_programs_unchanged",
            "/verification/zero_write_repeats",
        ] {
            let mut partial = report.clone();
            *partial.pointer_mut(field).unwrap() = false.into();
            assert!(!super::fully_reversed_position(&partial), "{field}");
        }
    }

    #[test]
    fn stopped_position_needs_original_complete_journal_and_delivery_claim() -> anyhow::Result<()> {
        use std::{
            fs,
            time::{SystemTime, UNIX_EPOCH},
        };
        let root = std::env::temp_dir().join(format!(
            "rigzen-stopped-position-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
        ));
        let edit = root.join("stopped");
        fs::create_dir_all(edit.join("after"))?;
        fs::create_dir(edit.join("recheck"))?;
        let id = "d".repeat(64);
        let marker = root.join(format!("h90-live-{id}.attempt.json"));
        let raw = serde_json::to_vec(&serde_json::json!({
            "edit_id":id,"edit_count":2,"request":{"operation":"exercise_positions","changes":[{}]}
        }))?;
        fs::write(edit.join("review.json"), &raw)?;
        let check = || super::interrupted_position_review(&edit);
        for (n, part) in [
            (1, "events"),
            (1, "snapshot"),
            (2, "events"),
            (2, "snapshot"),
        ] {
            fs::write(edit.join(super::step_name(n, part)), b"synthetic")?;
        }
        assert!(check().is_err());
        fs::write(edit.join(super::step_name(1, "repeat")), b"synthetic")?;
        assert!(check().is_err());
        for invalid in [
            b"".as_slice(),
            b"unconfirmed",
            br#"{"automatic_retry":true}"#,
        ] {
            fs::write(&marker, invalid)?;
            assert!(check().is_err());
        }
        fs::write(&marker, crate::DELIVERY_INTENT)?;
        let valid = check()?.unwrap();
        assert_eq!(valid.review, raw);
        assert_eq!(valid.delivery, crate::DELIVERY_INTENT);
        fs::write(edit.join("result.json"), b"{}")?;
        assert!(check().is_err());
        fs::remove_file(edit.join("result.json"))?;
        fs::write(edit.join(super::step_name(2, "repeat")), b"unexpected")?;
        assert!(check().is_err());
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn interrupted_delay_requires_only_the_original_members_and_delivery_marker()
    -> anyhow::Result<()> {
        use std::{
            fs,
            time::{SystemTime, UNIX_EPOCH},
        };
        let dir = std::env::temp_dir().join(format!(
            "rigzen-stopped-delay-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
        ));
        fs::create_dir(&dir)?;
        let edit = dir.join("edit");
        fs::create_dir(&edit)?;
        let check = || super::interrupted_delay_review(&edit);
        let id = "a".repeat(64);
        let marker = dir.join(format!("h90-live-{id}.attempt.json"));
        let raw = serde_json::to_vec(&serde_json::json!({
            "edit_id":id, "edit_count":2,
            "request":{"operation":"exercise","changes":[{"control":"Pre Delay"}]}
        }))?;
        fs::write(edit.join("review.json"), &raw)?;
        for part in ["events", "snapshot", "repeat"] {
            fs::write(edit.join(super::step_name(1, part)), b"synthetic")?;
        }
        fs::create_dir(edit.join("after"))?;
        assert!(check()?.is_none());
        fs::create_dir(edit.join("recheck"))?;
        assert!(check().is_err());
        fs::write(&marker, b"unverified")?;
        assert!(check().is_err());
        fs::write(&marker, crate::DELIVERY_INTENT)?;
        assert_eq!(check()?, Some(raw));
        fs::write(edit.join(super::step_name(2, "events")), b"unexpected")?;
        assert!(check().is_err());
        fs::remove_file(edit.join(super::step_name(2, "events")))?;
        fs::write(edit.join("result.json"), b"{}")?;
        assert!(check().is_err());
        fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn an_interrupted_repeat_requires_the_marker_and_both_exact_snapshots() -> anyhow::Result<()> {
        use std::{
            fs,
            time::{SystemTime, UNIX_EPOCH},
        };
        let root = std::env::temp_dir().join(format!(
            "rigzen-stopped-repeat-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
        ));
        let edit = root.join("probe");
        let id = "b".repeat(64);
        let review = serde_json::json!({"edit_id":id,"request":{"operation":"exercise"}});
        let check = || super::check_retained_probe(&edit, &review, b"original");
        for folder in ["after", "recheck"] {
            fs::create_dir_all(edit.join(folder))?;
            fs::write(edit.join(folder).join("snapshot.syx"), b"original")?;
        }
        assert!(check().is_err());
        let marker = root.join(format!("h90-live-{id}.attempt.json"));
        fs::write(&marker, b"invalid")?;
        assert!(check().is_err());
        fs::write(marker, crate::DELIVERY_INTENT)?;
        check()?;
        for folder in ["after", "recheck"] {
            let file = edit.join(folder).join("snapshot.syx");
            fs::write(&file, b"different")?;
            assert!(check().is_err());
            fs::remove_file(&file)?;
            assert!(check().is_err());
            fs::write(file, b"original")?;
        }
        let mut wrong = review.clone();
        wrong["request"]["operation"] = "change".into();
        assert!(super::check_retained_probe(&edit, &wrong, b"original").is_err());
        fs::remove_dir_all(&root)?;
        Ok(())
    }

    #[test]
    fn a_rechecked_forward_probe_must_end_with_its_original_inverse() {
        use serde_json::json;
        let mut probe = json!({
            "request":{"operation":"exercise"}, "edit_count":2, "require_restoration":true,
            "interrupted_after":1, "rechecked_probe":{"step":1, "restoration_required":true},
            "steps":[{},{"reverse":true,"property_sha256":"inverse"}],
            "verification":{"steps":[{"verified":true}],"working_restored":false}
        });
        let restore = json!({
            "request":{"operation":"restore"}, "edit_count":1,
            "steps":[{"reverse":true,"property_sha256":"inverse"}],
            "verification":{"steps":[{"verified":true}],"working_restored":true}
        });
        for op in ["exercise", "exercise_positions"] {
            probe["request"]["operation"] = op.into();
            assert!(super::closed_probe(&probe, &restore));
        }
        for field in [
            "/request/operation",
            "/edit_count",
            "/interrupted_after",
            "/rechecked_probe",
            "/verification/steps/0/verified",
            "/steps/1/property_sha256",
            "/verification/working_restored",
        ] {
            let mut altered = probe.clone();
            *altered.pointer_mut(field).unwrap() = serde_json::Value::Null;
            assert!(!super::closed_probe(&altered, &restore), "{field}");
        }
        for field in [
            "/request/operation",
            "/edit_count",
            "/steps/0/reverse",
            "/steps/0/property_sha256",
            "/verification/working_restored",
            "/verification/steps/0/verified",
        ] {
            let mut altered = restore.clone();
            *altered.pointer_mut(field).unwrap() = "different".into();
            assert!(!super::closed_probe(&probe, &altered), "{field}");
        }
    }

    #[test]
    fn reserve_room_for_a_verified_restoration() {
        for request in [
            LiveRequest::Change { changes: vec![] },
            LiveRequest::Exercise { changes: vec![] },
        ] {
            assert!(check_history(MAX_HISTORY - 2, &request, false).is_ok());
            assert!(check_history(MAX_HISTORY - 1, &request, false).is_err());
            assert!(check_history(MAX_HISTORY, &request, false).is_err());
            assert!(check_history(MAX_HISTORY, &request, true).is_ok());
        }
        let restore = LiveRequest::Restore {};
        assert!(check_history(0, &restore, true).is_err());
        assert!(check_history(MAX_HISTORY - 1, &restore, false).is_ok());
        assert!(check_history(MAX_HISTORY, &restore, false).is_err());
        assert!(check_history(MAX_HISTORY, &restore, true).is_ok());
    }

    #[test]
    fn reject_unscoped_live_requests() {
        let parse = |args: &[&str]| {
            Cli::try_parse_from(
                [
                    "rigzen",
                    "h90-live",
                    "source",
                    "--library",
                    "lib",
                    "--selection",
                    "select",
                ]
                .into_iter()
                .chain(args.iter().copied()),
            )
        };
        assert!(parse(&[]).is_ok());
        assert!(parse(&["--changes", "[]", "--exercise"]).is_ok());
        assert!(parse(&["--assignment-draft", "{}"]).is_ok());
        for other in [
            "--exercise-positions",
            "--exercise-knobs",
            "--save-trial",
            "--mcp",
            "--audition",
            "--execute",
        ] {
            assert!(parse(&["--assignment-draft", "{}", other]).is_err());
        }
        assert!(parse(&["--assignment-draft", "{}", "--changes", "[]"]).is_err());
        assert!(parse(&["--exercise-positions"]).is_ok());
        assert!(parse(&["--changes", "[]", "--exercise-positions"]).is_ok());
        for other in ["--exercise-knobs", "--save-trial", "--mcp", "--audition"] {
            assert!(parse(&["--exercise-positions", other]).is_err());
        }
        assert!(parse(&["--audition"]).is_ok());
        assert!(parse(&["--save-trial"]).is_ok());
        assert!(parse(&["--save-trial", "--exercise-knobs"]).is_err());
        assert!(parse(&["--save-trial", "--history", "step"]).is_err());
        assert!(parse(&["--save-trial", "--changes", "[]"]).is_err());
        assert!(parse(&["--save-trial", "--execute"]).is_err());
        assert!(parse(&["--audition", "--changes", "[]"]).is_err());
        assert!(parse(&["--audition", "--mcp"]).is_err());
        assert!(parse(&["--refresh", "outside"]).is_ok());
        for option in [
            vec!["--mcp"],
            vec!["--changes", "[]"],
            vec!["--audition"],
            vec!["--verify", "dir"],
            vec!["--revision", "r"],
        ] {
            assert!(parse(&[&["--refresh", "outside"][..], &option].concat()).is_err());
        }
        assert!(parse(&["--restore"]).is_err());
        assert!(parse(&["--exercise"]).is_err());
        assert!(parse(&["--history", "step", "--restore", "--changes", "[]"]).is_err());
        assert!(parse(&["--revision", "r", "--verify", "run"]).is_err());
        let args = [
            "--changes",
            "[]",
            "--execute",
            "--approve",
            "id",
            "--muted",
            "--out",
            "run",
        ];
        assert!(parse(&args).is_ok());
        for i in [2, 3, 5, 6] {
            assert!(parse(&[&args[..i], &args[i + 1..]].concat()).is_err());
        }
    }
}
