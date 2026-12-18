//! A single private, append-only simulation log. No target archives, device
//! sessions or operator approvals can be loaded as simulated state.
use super::*;
use format::Rehearsal;
use std::io::Write;

const LOG: &str = "h90-rehearsal.jsonl";
pub(in crate::tone) fn exists(dir: &Path) -> Result<bool> {
    Ok(dir.join(LOG).try_exists()?)
}

fn replay(dir: &Path) -> Result<(Rehearsal, usize)> {
    let entries = fs::read_dir(dir)?
        .map(|e| e.map(|f| f.file_name()))
        .collect::<std::io::Result<Vec<_>>>()?;
    ensure!(
        entries.len() == 2 && entries.iter().all(|f| f == "session.lock" || f == LOG),
        "use a dedicated H90 simulation directory"
    );
    let bytes = archive::member(dir, LOG)?;
    ensure!(
        bytes.ends_with(b"\n"),
        "incomplete H90 simulation checkpoint"
    );
    let mut state = Rehearsal::default();
    let mut count = 0;
    for line in bytes.split_inclusive(|c| *c == b'\n') {
        let entry: Value = serde_json::from_slice(line)?;
        if let Some(turn) = entry.get("manual") {
            let side = serde_json::from_value(turn["side"].clone())?;
            let key = turn["control"]
                .as_str()
                .context("missing H90 manual control")?;
            let value = turn["value"].clone();
            let status = state.simulate_turn(side, key, value.clone())?;
            count += 1;
            ensure!(
                status["revision"] == count && manual_record(side, key, value, &status)? == line,
                "inconsistent simulated H90 turn"
            );
            continue;
        }
        let request = Patch::parse(&serde_json::to_vec(&entry["request"])?)?;
        let save = entry["save"]
            .as_bool()
            .context("invalid H90 simulation operation")?;
        let result = if save {
            state.save(&request)?
        } else {
            state.apply(&request, None)?
        };
        if !save {
            count += 1;
        }
        ensure!(
            result["revision"] == count && record(&request, save, &result)? == line,
            "H90 simulation checkpoint is inconsistent"
        );
    }
    Ok((state, bytes.len()))
}

fn record(request: &Patch, save: bool, report: &Value) -> Result<Vec<u8>> {
    let mut line = serde_json::to_vec(&json!({"version":1,"save":save,"request":request,
        "revision":report["revision"],"definition_id":report["definition_id"],"preview_id":report["preview_id"]}))?;
    line.push(b'\n');
    Ok(line)
}

pub(super) fn status(dir: &Path) -> Result<Value> {
    let _guard = lock(dir)?;
    replay(dir)?.0.status()
}

pub(super) fn run(opts: &Iteration, task: Task, tone: &Patch) -> Result<Value> {
    ensure!(
        !opts.device
            && !opts.muted
            && opts.h90_slot.is_none()
            && opts.confirm_active.is_none()
            && !opts.confirm_clean
            && opts.capture.is_none()
            && (task == Task::Preview || opts.simulate)
            && (task == Task::Apply || opts.approve.is_none()),
        "H90 rehearsal takes no device permissions. Specify --simulate for local changes"
    );
    let Some(dir) = opts.session.as_deref() else {
        ensure!(
            task == Task::Preview,
            "supply a private rehearsal --session"
        );
        return Rehearsal::default().preview(tone);
    };
    let fresh = !dir.try_exists()?;
    let guard = if fresh { None } else { Some(lock(dir)?) };
    let (mut rehearsal, size) = if fresh {
        (Rehearsal::default(), 0)
    } else {
        replay(dir)?
    };
    if task == Task::Preview {
        return rehearsal.preview(tone);
    }
    let save = task == Task::Save;
    let before = if fresh {
        Value::Null
    } else {
        rehearsal.status()?
    };
    let result = if save {
        rehearsal.save(tone)?
    } else {
        rehearsal.apply(tone, opts.approve.as_deref())?
    };
    let after = rehearsal.status()?;
    if before == after {
        return Ok(result);
    }
    let line = record(tone, save, &result)?;
    commit(dir, guard, size, line, after)?;
    Ok(result)
}

fn manual_record(side: char, key: &str, value: Value, status: &Value) -> Result<Vec<u8>> {
    let mut line = serde_json::to_vec(
        &json!({"version":1,"manual":{"side":side,"control":key,"value":value},
        "revision":status["revision"],"definition_id":status["definition_id"],"working_sha256":status["working_sha256"]}),
    )?;
    line.push(b'\n');
    Ok(line)
}

pub(in crate::tone) fn turn(dir: &Path, side: char, key: &str, value: Value) -> Result<Value> {
    let guard = lock(dir)?;
    let (mut current, size) = replay(dir)?;
    let before = current.status()?;
    let result = current.simulate_turn(side, key, value.clone())?;
    if before != result {
        let line = manual_record(side, key, value, &result)?;
        commit(dir, Some(guard), size, line, result.clone())?;
    }
    Ok(result)
}

fn commit(
    dir: &Path,
    guard: Option<fs::File>,
    size: usize,
    line: Vec<u8>,
    after: Value,
) -> Result<()> {
    ensure!(
        size + line.len() <= rigzen_core::MAX_INPUT_BYTES,
        "H90 simulation log too large"
    );
    let path = dir.join(LOG);
    let _guard = match guard {
        None => {
            let guard = create(dir)?;
            write_new(&path, &line)?;
            guard
        }
        Some(guard) => {
            let mut file = fs::OpenOptions::new().append(true).open(&path)?;
            file.write_all(&line)?;
            file.sync_all()?;
            guard
        }
    };
    ensure!(
        replay(dir)?.0.status()? == after,
        "H90 simulation log failed verification"
    );
    Ok(())
}
