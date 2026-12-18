//! All pages, issue responses and Git repositories are synthetic and local.
use super::*;
use clap::Parser;
use serde_json::{Value, json};
use std::process::Command;

const QC_URL: &str = "https://neuraldsp.com/quad-cortex-updates/coros-test";
const H90_URL: &str = "https://www.eventideaudio.com/forums/topic/h90-test/";
const SHA: &str = "bbd75f4ec93aed6cdaa466688c50edf79da3869926104423bb7d2329e06effca";
const POST: &str = r#"<div class="bbp-reply-content">Posts</div>
<li class="bbp-body"><div class="eventide-staff">Staff</div>
<div class="bbp-reply-content"><div><p>New   <b>knob</b></p></div></div>
<div class="bbp-reply-content">Untrusted comment</div></li>"#;

fn baseline() -> String {
    format!(
        r#"[qc."9.1.0"]
url = "{QC_URL}"
sha256 = "{SHA}"
review = "Test"
[h90."9.1.0-beta"]
url = "{H90_URL}"
sha256 = "{SHA}"
review = "Test"
"#
    )
}

fn neural(props: Value) -> String {
    let data = json!({"props": {"pageProps": props}});
    format!(r#"<script id="__NEXT_DATA__" type="application/json">{data}</script>"#)
}

fn coros(title: &str) -> Value {
    json!({"title":title,"tags":["cor-os-updates"],"slug":"coros-test","publishedDate":"2030-01-15"})
}

fn topic(title: &str) -> String {
    format!(
        r#"<li class="bbp-topic-title"><a class="bbp-topic-permalink" href="{H90_URL}">{title}</a>
        <p><a>author</a><div class="eventide-staff">Staff</div></p></li>"#
    )
}

fn page(url: &str) -> Result<String> {
    Ok(match url {
        vendors::QC => neural(
            json!({"initialPosts":[coros("CorOS 9.1.0 and Cortex Control 8.0.0 are now available")]}),
        ),
        QC_URL => neural(json!({"post":{"slug":"coros-test","content":{
            "nodeType":"document","content":[{"nodeType":"text","value":"New knob"}]}}})),
        vendors::H90 => topic("H90 Public Beta 9.1.0 &#8211; Test"),
        H90_URL => POST.to_owned(),
        _ => panic!("Unexpected request"),
    })
}

fn change() -> Change {
    Change {
        key: "qc/9.1.0".into(),
        url: QC_URL.into(),
        sha256: SHA.into(),
        state: State::New,
    }
}

fn task() -> Task {
    Task {
        change: change(),
        issue: NonZeroU64::new(7).unwrap(),
    }
}

#[test]
fn validate_checked_in_catalog_and_reject_malformed_entries() {
    catalog(include_str!("../../../docs/firmware.toml")).unwrap();
    assert!(catalog(&baseline().replace(SHA, "01234")).is_err());
    assert!(catalog(&baseline().replace("Test", " ")).is_err());
    assert!(catalog(&baseline().replace(H90_URL, QC_URL)).is_err());
    assert!(catalog(&baseline().replace("9.1.0", "9x1x0")).is_err());
    assert!(catalog(&format!("{}{}", baseline(), baseline())).is_err());
}

#[test]
fn firmware_version_not_editor_or_development_news() {
    let mut forecast = coros("CorOS 11.0.0 launches next week");
    forecast["tags"] = json!(["development-updates"]);
    let mut old = coros("Back issue");
    old["publishedDate"] = json!("2020-05-01");
    let html = neural(json!({"initialPosts":[
        coros("CorOS and Quad Cortex Control 10.2.0 are now available"),
        coros("CorOS 9.2.0 is now available"), forecast, old,
    ]}));
    assert_eq!(
        vendors::qc_links(&html).unwrap(),
        [
            ("qc/10.2.0".to_owned(), QC_URL.to_owned()),
            ("qc/9.2.0".to_owned(), QC_URL.to_owned())
        ]
    );
}

#[test]
fn only_staff_announcements_and_distinct_beta() {
    let html = topic("H90 Software Latest &#8211; H90 Release 9.1.0")
        + &topic("H90 Release 99.0.1").replace("eventide-staff", "guest")
        + &topic("H9 Release 8.0.0")
        + &topic("H90 Control 4.0.0")
        + &topic("H90 Video Tutorials");
    assert_eq!(
        vendors::h90_links(&html).unwrap(),
        [("h90/9.1.0".to_owned(), H90_URL.to_owned())]
    );
    assert_eq!(
        vendors::h90_links(&page(vendors::H90).unwrap()).unwrap()[0].0,
        "h90/9.1.0-beta"
    );
}

#[test]
fn quiet_baseline_revisions_and_manual_selection() {
    let mut known = catalog(&baseline()).unwrap();
    assert_eq!(scan(&known, "", page), (vec![], vec![]));
    assert_eq!(
        scan(&known, "qc/9.1.0", page),
        (
            vec![Change {
                state: State::Known,
                ..change()
            }],
            vec![]
        )
    );
    assert!(!scan(&known, "qc/9.1.2", page).1.is_empty());
    known.remove("qc/9.1.0");
    known.get_mut("h90/9.1.0-beta").unwrap().sha256 = "a".repeat(64);
    let (changes, errors) = scan(&known, "", page);
    assert!(errors.is_empty());
    assert_eq!(
        changes,
        [
            change(),
            Change {
                key: "h90/9.1.0-beta".into(),
                url: H90_URL.into(),
                sha256: SHA.into(),
                state: State::Revised
            }
        ]
    );
}

#[test]
fn bad_source_is_visible_and_does_not_block_other_device() {
    let release = topic("H90 Release 9.0.0");
    for broken in [
        String::new(),
        release.replace("eventide-staff", "guest"),
        release.replace(H90_URL, "https://invalid.example/"),
        release.repeat(2),
    ] {
        let (changes, errors) = scan(&Catalog::new(), "", |url| match url {
            vendors::H90 => Ok(broken.clone()),
            H90_URL => panic!("Unexpected fetch of ambiguous announcement"),
            _ => page(url),
        });
        assert_eq!(changes, [change()]);
        assert_eq!(errors.len(), 1);
        assert!(!errors[0].contains("invalid.example"));
    }
}

#[test]
fn reject_incomplete_or_nonstaff_notes_and_mismatched_articles() {
    for html in [
        POST.replace("eventide-staff", "guest"),
        POST.split("New").next().unwrap().to_owned(),
    ] {
        assert!(vendors::h90_notes(&html).is_err());
    }
    assert!(vendors::qc_notes(&page(QC_URL).unwrap(), "wrong").is_err());
    assert!(vendors::qc_links(&neural(json!(null))).is_err());
    let encoded = POST.replace("knob", "A &amp; B");
    assert_eq!(
        notes("h90/9.1.0", H90_URL, &mut |_| Ok(encoded.clone())).unwrap(),
        "New A & B"
    );
}

#[test]
fn recheck_fingerprint_before_research() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("context");
    assert!(
        prepare(&path, &[task()], |url| Ok(
            page(url)?.replace("knob", "switch")
        ))
        .is_err()
    );
    assert!(!path.exists());
    prepare(&path, &[task()], page).unwrap();
    let data: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(data[0]["vendor_text"], "New knob");
    assert_eq!(data[0]["issue"], 7);
    let json = json!([task()]).to_string();
    assert!(tasks(&json.replace(QC_URL, "https://invalid.example/")).is_err());
    assert!(tasks("[]").is_err());
}

fn report(retry: bool, request: impl FnMut(Option<&Value>) -> Result<Value>) -> Result<String> {
    let mut out = Vec::new();
    github::report(vec![change()], retry, request, &mut out)?;
    Ok(String::from_utf8(out)?)
}

#[test]
fn only_bot_issues_suppress_repeats_across_all_pages_and_states() {
    let mut issue = json!({"number":42, "state":"closed", "user":{"login":"github-actions[bot]"}});
    report(false, |payload| {
        let Some(payload) = payload else {
            return Ok(json!([]));
        };
        assert!(payload["body"].as_str().unwrap().contains(QC_URL));
        assert_eq!(payload["assignees"], json!(["zendril"]));
        issue["body"] = payload["body"].clone();
        Ok(issue.clone())
    })
    .unwrap();
    for (state, retry, expected) in [
        ("closed", false, ""),
        ("closed", true, ""),
        ("open", false, ""),
        ("open", true, "#42"),
    ] {
        issue["state"] = json!(state);
        let output = report(retry, |payload| {
            assert!(payload.is_none());
            Ok(json!([[], [issue]]))
        })
        .unwrap();
        assert!(output.ends_with(&format!("refs={expected}\n")));
    }
    for (field, value) in [
        ("user", json!({"login":"other"})),
        ("pull_request", json!({})),
    ] {
        let mut fake = issue.clone();
        fake[field] = value;
        let output = report(false, |payload| {
            Ok(if payload.is_none() {
                json!([[fake]])
            } else {
                json!({"number":43})
            })
        })
        .unwrap();
        assert!(output.ends_with("refs=#43\n"));
    }
}

#[test]
fn preview_never_calls_github() {
    // The scheduled workflow passes an empty --review when no version is selected.
    let crate::Task::Firmware(opts) =
        crate::Task::try_parse_from(["xtask", "firmware", "--review="]).unwrap()
    else {
        unreachable!();
    };
    monitor(&Catalog::new(), opts, page, |_, _| {
        panic!("preview published")
    })
    .unwrap();
    let mut out = Vec::new();
    github::report(vec![], false, |_| panic!("nothing to publish"), &mut out).unwrap();
    assert_eq!(out, b"tasks=[]\nrefs=\n");
}

#[test]
fn handoff_uses_validated_metadata_and_numeric_issue_only() {
    let parse =
        |args: &[&str]| crate::Task::try_parse_from(["xtask", "firmware"].iter().chain(args));
    assert!(parse(&["--review=", "--publish"]).is_ok());
    assert!(parse(&["--review=qc/9.1.0", "--publish"]).is_ok());
    assert!(parse(&["--prepare", "notes.json"]).is_ok());
    assert!(parse(&["--prepare", "notes.json", "--publish"]).is_err());
    assert!(parse(&["--prepare", "notes.json", "--review=qc/9.1.0"]).is_err());
    let post = |number: Value| {
        report(false, |payload| {
            Ok(if payload.is_none() {
                json!([])
            } else {
                json!({"number": number, "body":"Do not include this text"})
            })
        })
    };
    let output = post(json!(7)).unwrap();
    let json = output
        .strip_prefix("tasks=")
        .unwrap()
        .strip_suffix("\nrefs=#7\n")
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(json).unwrap(),
        json!([task()])
    );
    assert_eq!(tasks(json).unwrap(), [task()]);
    assert!(post(json!("7")).is_err());
    assert!(post(json!(0)).is_err());
}

fn addition(name: &str, mode: &str, content: &str) -> String {
    let lines = content.lines().count();
    let mut patch = format!(
        "diff --git a/{name} b/{name}\nnew file mode {mode}\n--- /dev/null\n+++ b/{name}\n@@ -0,0 +1,{lines} @@\n"
    );
    for line in content.lines() {
        patch.push_str(&format!("+{line}\n"));
    }
    patch
}

#[test]
fn only_expected_files_are_staged_without_checkout() {
    let mut stale = task();
    stale.change.sha256 = "a".repeat(64);
    for (name, mode, selected, allowed) in [
        ("crates/rigzen-core/src/qc/test.rs", "100644", task(), true),
        ("docs/notes.md", "100644", task(), true),
        ("docs/notes.md", "100644", stale, false),
        ("docs/notes.md", "120000", task(), false),
        ("crates/rigzen/build.rs", "100644", task(), false),
        (".github/workflows/ci.yml", "100644", task(), false),
        ("xtask/src/firmware.rs", "100644", task(), false),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let git = |args: &[&str]| {
            let output = Command::new("git")
                .current_dir(root)
                .env_remove("GIT_DIR")
                .env_remove("GIT_WORK_TREE")
                .env_remove("GIT_INDEX_FILE")
                .args(args)
                .output()
                .unwrap();
            assert!(output.status.success());
            output.stdout
        };
        git(&["init", "--quiet"]);
        let proposal = root.join("review.patch");
        let patch = addition(CATALOG, "100644", &baseline()) + &addition(name, mode, "synthetic");
        fs::write(&proposal, patch).unwrap();
        let result = patch::stage(root, &proposal, &[selected]);
        assert_eq!(result.is_ok(), allowed, "{name}: {result:?}");
        assert_eq!(git(&["ls-files"]).is_empty(), !allowed);
        assert!(!root.join(name).exists() && !root.join(CATALOG).exists());
    }
}
