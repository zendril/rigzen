//! Parse only release announcements. Editor downloads and forum replies are not firmware.
use anyhow::{Context, Result, bail, ensure};
use html5gum::{DefaultEmitter, StartTag, Token, Tokenizer};
use regex::Regex;
use serde_json::Value;
use std::{
    io::Read,
    process::{Command, Stdio},
    str,
    sync::LazyLock,
};

pub(super) const QC: &str = "https://neuraldsp.com/quad-cortex-updates";
pub(super) const H90: &str = "https://www.eventideaudio.com/forums/forum/products/stompboxes/";
const TOPIC: &str = "https://www.eventideaudio.com/forums/topic/";
const VERSION: &str = r"[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,3}";
const MAX_PAGE: u64 = 2 * 1024 * 1024;

pub(super) fn validate(key: &str, url: &str) -> Result<()> {
    static KEY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!(r"^(qc|h90)/{VERSION}(-beta)?$")).unwrap());
    static SLUG: LazyLock<Regex> = LazyLock::new(|| Regex::new("^[a-z0-9-]{1,180}$").unwrap());
    let slug = if key.starts_with("qc/") {
        url.strip_prefix(QC).and_then(|s| s.strip_prefix("/coros-"))
    } else {
        url.strip_prefix(TOPIC)
            .and_then(|s| s.strip_prefix("h90-"))
            .and_then(|s| s.strip_suffix('/'))
    };
    ensure!(
        KEY.is_match(key) && slug.is_some_and(|s| SLUG.is_match(s)),
        "Unexpected firmware version or release URL"
    );
    Ok(())
}

pub(super) fn fetch(url: &str) -> Result<String> {
    // Ignore user curl settings. No redirects, even to another vendor URL.
    let mut child = Command::new("curl")
        .args([
            "--disable",
            "--silent",
            "--fail",
            "--proto",
            "=https",
            "--max-time",
            "25",
            "--write-out",
            "%{http_code}",
            "--url",
            url,
        ])
        .env_remove("GH_TOKEN")
        .stdout(Stdio::piped())
        .spawn()
        .context("Firmware checks require curl")?;
    let mut data = Vec::new();
    let read = child
        .stdout
        .take()
        .context("Missing curl output")?
        .take(MAX_PAGE + 4)
        .read_to_end(&mut data);
    let status = child.wait()?;
    let len = read?;
    ensure!(
        status.success() && len <= MAX_PAGE as usize + 3 && data.ends_with(b"200"),
        "Failed or oversized firmware response"
    );
    data.truncate(len - 3);
    Ok(String::from_utf8(data)?)
}

fn tokens(html: &str) -> impl Iterator<Item = Token> {
    let mut emitter = DefaultEmitter::default();
    // Keep script text raw, including Next.js JSON and embedded HTML examples.
    emitter.naively_switch_states(true);
    Tokenizer::new_with_emitter(html, emitter).flatten()
}

fn attr<'a>(tag: &'a StartTag<()>, name: &[u8]) -> &'a str {
    tag.attributes
        .get(name)
        .and_then(|s| str::from_utf8(&s.value).ok())
        .unwrap_or_default()
}

fn class(tag: &StartTag<()>, name: &str) -> bool {
    attr(tag, b"class")
        .split_ascii_whitespace()
        .any(|s| s == name)
}

fn page_props(html: &str) -> Result<Value> {
    let mut data = tokens(html);
    for token in data.by_ref() {
        if let Token::StartTag(tag) = token
            && tag.name == b"script"
            && attr(&tag, b"id") == "__NEXT_DATA__"
        {
            break;
        }
    }
    let mut json = Vec::new();
    for token in data {
        match token {
            Token::String(s) => json.extend_from_slice(&s.value),
            Token::EndTag(tag) if tag.name == b"script" => {
                let mut page: Value = serde_json::from_slice(&json)?;
                return page
                    .pointer_mut("/props/pageProps")
                    .map(Value::take)
                    .context("Missing page properties");
            }
            _ => {}
        }
    }
    bail!("Missing Neural DSP page data")
}

fn key(device: &str, version: &str, title: &str) -> String {
    let beta = if title.to_ascii_lowercase().contains("beta") {
        "-beta"
    } else {
        ""
    };
    format!("{device}/{version}{beta}")
}

pub(super) fn qc_links(html: &str) -> Result<Vec<(String, String)>> {
    let title_pattern = Regex::new(&format!(
        r"(?i)^CorOS (?:and (?:Quad )?Cortex Control )?v?({VERSION})\b"
    ))?;
    let mut links = Vec::new();
    let page = page_props(html)?;
    for post in page["initialPosts"].as_array().context("Missing posts")? {
        if !post["tags"]
            .as_array()
            .context("Missing tags")?
            .iter()
            .any(|t| t == "cor-os-updates")
        {
            continue;
        }
        // Start at the 4.1.0 announcement, including later fixes to older branches.
        let day = post["publishedDate"]
            .as_str()
            .and_then(|s| s.get(..10))
            .context("Missing date")?;
        day.parse::<toml::value::Datetime>()?;
        if day < "2026-08-26" {
            continue;
        }
        let title = post["title"].as_str().context("Missing title")?;
        let version = title_pattern
            .captures(title)
            .context("Unrecognized CorOS announcement")?;
        ensure!(
            title.to_ascii_lowercase().contains("available"),
            "Expected release announcement"
        );
        let slug = post["slug"].as_str().context("Missing CorOS article")?;
        links.push((key("qc", &version[1], title), format!("{QC}/{slug}")));
    }
    Ok(links)
}

fn rich_text(node: &Value, body: &mut String) -> Result<()> {
    if node["nodeType"] == "text" {
        body.push_str(node["value"].as_str().context("Missing text")?);
        body.push(' ');
    }
    if let Some(nodes) = node.get("content") {
        for child in nodes.as_array().context("Malformed article")? {
            rich_text(child, body)?;
        }
    }
    Ok(())
}

pub(super) fn qc_notes(html: &str, url: &str) -> Result<String> {
    let post = &page_props(html)?["post"];
    let slug = post["slug"].as_str().context("Missing CorOS article")?;
    ensure!(format!("{QC}/{slug}") == url, "Mismatched article");
    let mut body = String::new();
    rich_text(&post["content"], &mut body)?;
    Ok(body)
}

pub(super) fn h90_links(html: &str) -> Result<Vec<(String, String)>> {
    let announcement = Regex::new(r"(?i)^H90 (Software|Release|Firmware|Public Beta)\b")?;
    let version = Regex::new(&format!(r"\b({VERSION})\b"))?;
    let mut links = Vec::new();
    let mut page = tokens(html);
    while let Some(token) = page.next() {
        if !matches!(token, Token::StartTag(t) if t.name == b"li" && class(&t, "bbp-topic-title")) {
            continue;
        }
        let mut staff = false;
        let mut link = false;
        let mut url = String::new();
        let mut title = String::new();
        for token in page.by_ref() {
            match token {
                Token::StartTag(t) if t.name == b"a" && class(&t, "bbp-topic-permalink") => {
                    link = true;
                    url = attr(&t, b"href").to_owned();
                }
                Token::EndTag(t) if t.name == b"a" => link = false,
                Token::String(s) if link => title.push_str(str::from_utf8(&s.value)?),
                Token::StartTag(t) if t.name == b"div" && class(&t, "eventide-staff") => {
                    staff = true
                }
                Token::EndTag(t) if t.name == b"li" => break,
                _ => {}
            }
        }
        let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
        if staff && announcement.is_match(&title) {
            let found = version
                .captures(&title)
                .context("Unrecognized H90 announcement")?;
            links.push((key("h90", &found[1], &title), url));
        }
    }
    Ok(links)
}

pub(super) fn h90_notes(html: &str) -> Result<String> {
    // The table header also uses bbp-reply-content. Only the first post counts.
    let mut posts = tokens(html).skip_while(
        |token| !matches!(token, Token::StartTag(t) if t.name == b"li" && class(t, "bbp-body")),
    );
    let mut staff = false;
    for token in posts.by_ref() {
        if let Token::StartTag(t) = token
            && t.name == b"div"
        {
            if class(&t, "bbp-reply-content") {
                ensure!(staff, "Missing staff attribution");
                break;
            }
            staff |= class(&t, "eventide-staff");
        }
    }
    let mut body = String::new();
    let mut depth = 1;
    for token in posts {
        match token {
            Token::StartTag(t) if t.name == b"div" => depth += 1,
            Token::EndTag(t) if t.name == b"div" => {
                depth -= 1;
                if depth == 0 {
                    return Ok(body);
                }
            }
            Token::String(s) => {
                body.push_str(str::from_utf8(&s.value)?);
                body.push(' ');
            }
            _ => {}
        }
    }
    bail!("Missing or incomplete H90 post")
}
