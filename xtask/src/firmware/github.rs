//! Only the fixed issue endpoint and reviewed public metadata cross the GitHub boundary.
use super::{Change, State, Task};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    env,
    fs::OpenOptions,
    io::Write,
    num::NonZeroU64,
    process::{Command, Stdio},
};

const REPO: &str = "zendril/rigzen";

fn api(payload: Option<&Value>) -> Result<Value> {
    let endpoint = format!("repos/{REPO}/issues");
    let mut gh = Command::new("gh");
    gh.args(["api", "--hostname", "github.com"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if payload.is_some() {
        gh.args([&endpoint, "--method", "POST", "--input", "-"])
            .stdin(Stdio::piped());
    } else {
        gh.arg(format!("{endpoint}?state=all&per_page=100"))
            .args(["--paginate", "--slurp"]);
    }
    let mut child = gh.spawn().context("Firmware alerts require GitHub CLI")?;
    if let Some(payload) = payload {
        serde_json::to_writer(child.stdin.take().context("Missing gh input")?, payload)?;
    }
    let output = child.wait_with_output()?;
    ensure!(output.status.success(), "GitHub issue request failed");
    Ok(serde_json::from_slice(&output.stdout)?)
}

fn new_issue(change: &Change, marker: &str) -> Value {
    let Change {
        key,
        url,
        sha256,
        state,
    } = change;
    let revision = if *state == State::Revised {
        " (updated notes)"
    } else {
        ""
    };
    let body = format!(
        "{marker}
@zendril Please review [the vendor announcement]({url}) for `{key}`.
The normalized text fingerprint is `{sha256}`.

- [ ] Check protocol, file format and model changes against previous versions. Keep unsupported live operations blocked.
- [ ] Identify new capabilities that could remove manual steps. Preserve the old path on older firmware.
- [ ] Check migrations of existing sources, collections, recipes and exports. Document any loss or blockers.
- [ ] Update `docs/firmware.toml`, test with synthetic inputs and open a draft PR. Record any outstanding hardware checks separately.

Follow [the firmware review guide](https://github.com/{REPO}/blob/main/docs/firmware.md).
Keep all rig data private. No device access or firmware installation."
    );
    json!({"title": format!("Review firmware {key}{revision}"), "body": body, "assignees": ["zendril"]})
}

fn issue_number(issue: &Value) -> Result<NonZeroU64> {
    issue["number"]
        .as_u64()
        .and_then(NonZeroU64::new)
        .context("Invalid issue number")
}

pub(super) fn report(
    changes: Vec<Change>,
    retry: bool,
    mut request: impl FnMut(Option<&Value>) -> Result<Value>,
    mut output: impl Write,
) -> Result<()> {
    let mut tasks = Vec::new();
    if !changes.is_empty() {
        let pages: Vec<Vec<Value>> = serde_json::from_value(request(None)?)?;
        let existing: Vec<_> = pages
            .into_iter()
            .flatten()
            .filter(|issue| {
                issue.get("pull_request").is_none()
                    && issue["user"]["login"] == "github-actions[bot]"
            })
            .collect();
        for change in changes {
            let marker = format!("<!-- rigzen-firmware {} {} -->", change.key, change.sha256);
            let found = existing.iter().find(|i| {
                i["body"]
                    .as_str()
                    .is_some_and(|body| body.starts_with(&marker))
            });
            let issue = if let Some(found) = found {
                let id = issue_number(found)?;
                println!("{} already reported in #{id}", change.key);
                if !retry || found["state"] != "open" {
                    continue;
                }
                id
            } else {
                let id = issue_number(&request(Some(&new_issue(&change, &marker)))?)?;
                println!("{} reported in #{id}", change.key);
                id
            };
            // Never reuse issue text, titles or comments as Codex input.
            tasks.push(Task { change, issue });
        }
    }
    let refs = tasks
        .iter()
        .map(|t| format!("#{}", t.issue))
        .collect::<Vec<_>>()
        .join(", ");
    writeln!(output, "tasks={}", serde_json::to_string(&tasks)?)?;
    writeln!(output, "refs={refs}")?;
    Ok(())
}

pub(super) fn publish(changes: Vec<Change>, retry: bool) -> Result<()> {
    ensure!(
        env::var("GITHUB_REPOSITORY").as_deref() == Ok(REPO)
            && env::var("GITHUB_REF").as_deref() == Ok("refs/heads/main"),
        "Publish only from {REPO} main"
    );
    let path = env::var_os("GITHUB_OUTPUT").context("Missing workflow output path")?;
    let output = OpenOptions::new().append(true).create(true).open(path)?;
    report(changes, retry, api, output)
}
