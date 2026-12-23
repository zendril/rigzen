//! Run both interfaces against one private, synthetic library. Only the
//! accepted definition survives process exit.
use super::*;
use std::{
    io::Lines,
    process::{Child, ChildStdout},
};

struct Client {
    process: Child,
    replies: Lines<BufReader<ChildStdout>>,
    mcp: bool,
    id: u32,
}

impl Drop for Client {
    fn drop(&mut self) {
        // Release the temporary working directory even if a test fails.
        if std::thread::panicking() {
            let _ = self.process.kill();
            let _ = self.process.wait();
        }
    }
}

impl Client {
    fn start(f: &Fixture, mcp: bool, write: bool) -> Self {
        let mut command = f.command(&["sound", "--library"]);
        command.arg(f.0.canonicalize().unwrap());
        if write {
            command.arg("--allow-library-write");
        }
        if mcp {
            command.arg("--mcp");
        }
        let mut process = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let replies = BufReader::new(process.stdout.take().unwrap()).lines();
        let mut client = Self {
            process,
            replies,
            mcp,
            id: 0,
        };
        if mcp {
            client.rpc("initialize",json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}));
            let notification = json!({"jsonrpc":"2.0","method":"notifications/initialized"});
            writeln!(client.process.stdin.as_mut().unwrap(), "{notification}").unwrap();
        }
        client
    }
    fn send(&mut self, message: Value) -> Value {
        writeln!(self.process.stdin.as_mut().unwrap(), "{message}").unwrap();
        serde_json::from_str(&self.replies.next().unwrap().unwrap()).unwrap()
    }
    fn rpc(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        let answer =
            self.send(json!({"jsonrpc":"2.0","id":self.id,"method":method,"params":params}));
        assert_eq!(answer["id"], self.id);
        assert!(answer.get("error").is_none(), "{answer}");
        answer["result"].clone()
    }
    fn request(&mut self, name: &str, args: Value) -> Value {
        if self.mcp {
            let result = self.rpc("tools/call", json!({"name":name,"arguments":args}));
            assert_ne!(result["isError"], true, "{result}");
            result["structuredContent"].clone()
        } else {
            let reply = self.send(json!({"op":name,"args":args}));
            assert!(reply.get("error").is_none(), "{reply}");
            reply
        }
    }
    fn review(&mut self) -> Value {
        let preview = self.request("sound_preview", json!({}));
        let audition = self.request(
            "sound_audition",
            json!({"preview_id":preview["preview_id"]}),
        );
        let accepted = self.request(
            "sound_accept",
            json!({"audition_id":audition["audition_id"]}),
        );
        assert_eq!(accepted["library_writes"], 0);
        self.request("sound_save_preview", json!({}))
    }
    fn keep(&mut self, review: &Value) -> Value {
        self.request(
            "sound_save",
            json!({"save_preview_id":review["save_preview_id"]}),
        )
    }
    fn finish(mut self) {
        assert!(self.process.wait().unwrap().success());
    }
}

#[test]
fn cli_to_mcp_restart_revises_one_definition_without_runtime_data() {
    let f = Fixture::empty();
    let mut cli = Client::start(&f, false, true);
    let example = cli.request("sound_discover", json!({"device":"h90","algorithm":"Room"}));
    cli.request(
        "sound_create",
        json!({"key":"hall","definition":example["program_yaml"]}),
    );
    let review = cli.review();
    assert_eq!(fs::read_dir(&f.0).unwrap().count(), 0);
    let kept = cli.keep(&review);
    let recalled = cli.request("sound_recall", json!({}));
    assert_eq!(recalled["status"]["library_recall_verified"], true);
    assert_eq!(recalled["status"]["saved_on_device"], false);
    cli.finish();

    let file = f.0.join("hall.yaml");
    let first = fs::read_to_string(&file).unwrap();
    assert!(first.contains("rigzen.h90.program"));
    let mut mcp = Client::start(&f, true, true);
    let opened = mcp.request("sound_open", json!({"key":"hall"}));
    assert_eq!(opened["status"]["revision"], kept["status"]["revision"]);
    assert_ne!(opened["status"]["session_id"], kept["status"]["session_id"]);
    mcp.request(
        "sound_adjust",
        json!({"changes":[{"at":"A","control":"Mix","value":31}]}),
    );
    let update = mcp.review();
    assert_eq!(update["changes"].as_object().unwrap().len(), 1);
    assert_eq!(fs::read_to_string(&file).unwrap(), first);
    assert_eq!(mcp.keep(&update)["library_writes"], 1);
    mcp.finish();
    let final_file = fs::read_to_string(&file).unwrap();
    assert_ne!(final_file, first);
    for forbidden in [
        "session_id",
        "preview_id",
        "device_writes",
        "audition_id",
        "library_sha256",
    ] {
        assert!(!final_file.contains(forbidden));
    }
    assert_eq!(fs::read_dir(&f.0).unwrap().count(), 1);
    let mut readonly = Client::start(&f, true, false);
    let tools = readonly.rpc("tools/list", json!({}));
    let names: Vec<_> = tools["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"sound_open") && !names.contains(&"sound_save"));
    assert_eq!(
        readonly.rpc(
            "tools/call",
            json!({"name":"sound_open","arguments":{"key":"hall","path":"elsewhere"}})
        )["isError"],
        true
    );
    readonly.request("sound_open", json!({"key":"hall"}));
    assert_eq!(readonly.review()["can_save"], false);
    readonly.finish();
}

#[test]
fn external_changes_duplicate_files_and_invalid_paths_fail_closed() {
    let f = Fixture::empty();
    let path = f.0.join("room.json");
    save(
        &path,
        json!({"format":"rigzen.h90","version":1,"mode":"program","name":"Room",
        "routing":"series","a":{"algorithm":"Room","controls":{"Mix":25,"Decay":1.5},
        "assignments":{"Diffusion":{"expression":[0,1]}}}}),
    );
    let mut cli = Client::start(&f, false, true);
    let open = json!({"op":"sound_open","args":{"key":"room"}});
    assert!(cli.send(json!({"op":"sound_open","args":{"key":"../room"}}))["error"].is_string());
    fs::write(f.0.join("room.yaml"), b"invalid").unwrap();
    assert!(cli.send(open)["error"].is_string());
    fs::remove_file(f.0.join("room.yaml")).unwrap();
    cli.request("sound_open", json!({"key":"room"}));
    let review = cli.review();
    assert_eq!(review["format"], "json");
    cli.keep(&review);
    assert_eq!(get(&path)["format"], "rigzen.h90.program");
    cli.request(
        "sound_adjust",
        json!({"changes":[{"at":"A","control":"Mix","value":28}]}),
    );
    let update = cli.review();
    let externally_edited = format!("{}\n", fs::read_to_string(&path).unwrap());
    fs::write(&path, &externally_edited).unwrap();
    let result =
        cli.send(json!({"op":"sound_save","args":{"save_preview_id":update["save_preview_id"]}}));
    assert_eq!(result["status"]["phase"], "library_conflict");
    assert_eq!(fs::read_to_string(path).unwrap(), externally_edited);
    cli.finish();
}

#[test]
fn concurrent_creators_and_an_interrupted_writer_cannot_replace_a_sound() {
    let f = Fixture::empty();
    let mut first = Client::start(&f, false, true);
    let mut second = Client::start(&f, false, true);
    let args = json!({"key":"room","definition":rigzen_core::h90::tone::EXAMPLE});
    first.request("sound_create", args.clone());
    second.request("sound_create", args);
    let stale = second.review();
    let review = first.review();
    let marker = f.0.join(".rigzen-room.pending");
    fs::write(&marker, b"reserved").unwrap();
    let save = |review: &Value| json!({"op":"sound_save","args":{"save_preview_id":review["save_preview_id"]}});
    assert_eq!(
        first.send(save(&review))["status"]["phase"],
        "verification_incomplete"
    );
    assert_eq!(fs::read(&marker).unwrap(), b"reserved");
    assert!(!f.0.join("room.yaml").exists());
    fs::remove_file(marker).unwrap();
    assert_eq!(
        first.send(json!({"op":"sound_refresh","args":{}}))["status"]["phase"],
        "interrupted"
    );
    first.request("sound_refresh", json!({}));
    let fresh = first.review();
    first.keep(&fresh);
    first.finish();
    let before = fs::read(f.0.join("room.yaml")).unwrap();
    assert_eq!(
        second.send(save(&stale))["status"]["phase"],
        "library_conflict"
    );
    second.finish();
    assert_eq!(fs::read(f.0.join("room.yaml")).unwrap(), before);
}

#[cfg(unix)]
#[test]
fn library_does_not_follow_a_link_to_a_valid_definition() {
    let f = Fixture::empty();
    let other = Fixture::empty();
    let file = other.0.join("room.yaml");
    fs::write(&file, rigzen_core::h90::tone::EXAMPLE).unwrap();
    std::os::unix::fs::symlink(file, f.0.join("room.yaml")).unwrap();
    let mut cli = Client::start(&f, false, true);
    assert!(cli.send(json!({"op":"sound_open","args":{"key":"room"}}))["error"].is_string());
    cli.finish();
}
