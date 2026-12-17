//! A deterministic, source-only collection generated without opening a file.
use super::*;

fn synthetic_session() -> Result<Session> {
    let index = serde_json::to_vec_pretty(&json!({
        "format":"rigzen.collection","version":1,"channel":6,"first_pc":0,
        "programs":[{"slot":1,"file":"first.json"},{"slot":12,"file":"second.json"}],
        "presets":{"split":{"file":"qc.json","on_load_slot":1,"manual":{"slot":12,"scene":"F"}}}
    }))?;
    let qc = qc::source::example_preset()?;
    let program = |parallel, cc| {
        let h = h90::source::example_room(parallel, cc);
        Source::assemble(None, Some(h), None, None, None)?.json()
    };
    let mut files = BTreeMap::from([
        (
            "qc.json",
            Source::assemble(Some(qc), None, None, None, None)?.json()?,
        ),
        ("first.json", program(false, None)?),
        ("second.json", program(true, Some(31))?),
    ]);
    let session = Session::from_collection("collection.json", &index, "split", false, |name| {
        files.remove(name).context("missing example member")
    })?;
    ensure!(files.is_empty(), "unexpected example member");
    Ok(session)
}

pub fn example_yaml() -> Result<String> {
    synthetic_session()?.yaml()
}

pub fn example() -> Result<Rehearsal> {
    let session = synthetic_session()?;
    let mut result = session.isolate()?;
    let r = &result.report;
    result.report = json!({
        "format":"rigzen.example","version":1,"synthetic":true,"offline_only":true,
        "index":r["index"],"preset":r["preset"],"program_slots":r["program_slots"],
        "files":r["files"],"output_sha256":r["output_sha256"],"pairings":r["pairings"],
        "standalone_rebuild_checked":true,"file_readback_verified":false,
        "hardware_ready":false,"device_write_allowed":false
    });
    Ok(result)
}
