//! One conversation over a single independent sound. The default session
//! is offline. An operator can attach one existing working editor at startup.
//! Library files never grant access to that editor or to a device save.
use super::{Configuration, SoundDefinition, Target, fingerprint, recovery};
use crate::{digest, source::Adjustment};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, Instant},
};

mod document;
use document::{Doc, Document, Origin, diff};
pub mod live;
mod persistence;
#[cfg(test)]
mod tests;
mod working;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Yaml,
    Json,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Stored {
    pub format: Format,
    pub bytes: Vec<u8>,
}

/// Stable library identity. No path syntax, extensions or case aliases.
#[derive(Serialize)]
pub struct Key(String);

impl Key {
    pub fn parse(name: &str) -> Result<Self> {
        ensure!(
            (1..=80).contains(&name.len())
                && name.as_bytes()[0].is_ascii_alphanumeric()
                && name.bytes().all(|b| b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || matches!(b, b'_' | b'-'))
                && !matches!(name, "con" | "prn" | "aux" | "nul")
                && !(name.len() == 4
                    && (name.starts_with("com") || name.starts_with("lpt"))
                    && name.as_bytes()[3].is_ascii_digit()),
            "use a portable lowercase sound key with letters, digits, hyphens or underscores"
        );
        Ok(Self(name.to_owned()))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Implementations must compare the exact file again under a writer lock
/// and publish atomically. None means create exclusively.
pub trait Library {
    fn read(&self, key: &Key) -> Result<Option<Stored>>;
    fn publish(&self, key: &Key, expected: Option<&Stored>, next: &Stored) -> Result<()>;
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
    Validated,
    Previewed,
    Auditioning,
    Conflict,
    Accepted,
    SavePreviewed,
    Saved,
    Recalled,
    LibraryConflict,
    Interrupted,
    VerificationIncomplete,
}

// Keep the operation and the exact reviewed publication in one single-use grant.
enum Grant {
    Audition,
    Accept,
    LiveApply { id: String, count: u64 },
    LiveAccept(Option<String>),
    Publish(Stored),
}

impl Grant {
    fn phase(&self) -> Phase {
        match self {
            Self::Audition | Self::LiveApply { .. } => Phase::Previewed,
            Self::Accept | Self::LiveAccept(_) => Phase::Auditioning,
            Self::Publish(_) => Phase::SavePreviewed,
        }
    }
}
struct Ticket {
    id: String,
    grant: Grant,
}

struct Track {
    key: Key,
    origin: Origin,
    original: Option<Stored>,
    baseline: Option<Doc>,
    draft: Doc,
    applied: Option<Doc>,
    working: Option<Doc>,
    manual: BTreeMap<String, Adjustment>,
    phase: Phase,
    ticket: Option<Ticket>,
    uncertain: Option<Stored>,
}

impl Track {
    fn stage(&mut self, phase: Phase) {
        self.phase = phase;
        self.ticket = None;
    }
    fn require(&mut self, phase: Phase, id: &str) -> Result<Grant> {
        ensure!(
            self.phase == phase,
            "no pending decision for this operation"
        );
        match self.ticket.take() {
            Some(ticket) if ticket.grant.phase() == phase && ticket.id == id => Ok(ticket.grant),
            _ => {
                self.stage(Phase::Validated);
                anyhow::bail!("stale decision. Request a fresh preview")
            }
        }
    }

    fn check_file(&mut self, library: &impl Library) -> Result<Option<Stored>> {
        match library.read(&self.key) {
            Ok(data) if self.original == data => Ok(data),
            Ok(_) => {
                self.stage(Phase::LibraryConflict);
                anyhow::bail!("library changed. Close and reopen before revising")
            }
            Err(e) => {
                self.stage(Phase::Interrupted);
                Err(e.context("library read interrupted. Refresh before continuing"))
            }
        }
    }
}

struct Authority {
    session_id: String,
    started: Instant,
    lifetime: Duration,
    allow_library_write: bool,
    allow_routing: bool,
    sequence: u64,
}
impl Authority {
    fn valid(&self) -> bool {
        self.started.elapsed() < self.lifetime
    }
    fn check(&self) -> Result<()> {
        ensure!(self.valid(), "session expired. Start a new process");
        Ok(())
    }
    fn issue(&mut self, t: &mut Track, grant: Grant, detail: &Value) -> Result<String> {
        self.check()?;
        self.sequence = self.sequence.checked_add(1).context("session exhausted")?;
        let phase = grant.phase();
        let id = fingerprint(
            "decision",
            &(
                &self.session_id,
                self.sequence,
                &t.key,
                phase,
                &t.draft.sound.revision,
                detail,
            ),
        )?;
        t.stage(phase);
        t.ticket = Some(Ticket {
            id: id.clone(),
            grant,
        });
        Ok(id)
    }
}

/// All grants are startup-only. A new process cannot reuse an old review.
pub struct Session<L> {
    library: L,
    authority: Authority,
    track: Option<Track>,
    live: Option<live::Attachment>,
}

impl<L: Library> Session<L> {
    pub fn new(
        library: L,
        ttl_seconds: u64,
        allow_library_write: bool,
        allow_routing: bool,
    ) -> Result<Self> {
        ensure!(
            (1..=86400).contains(&ttl_seconds),
            "session lifetime must be 1 to 86400 seconds"
        );
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes)
            .map_err(|_| anyhow::anyhow!("cannot create session identifier"))?;
        Ok(Self {
            library,
            authority: Authority {
                session_id: digest(&bytes),
                started: Instant::now(),
                lifetime: Duration::from_secs(ttl_seconds),
                allow_library_write,
                allow_routing,
                sequence: 0,
            },
            track: None,
            live: None,
        })
    }

    pub fn status(&self) -> Value {
        let auth = &self.authority;
        let active = auth.valid();
        let mut result = json!({"format":"rigzen.sound.session","version":1,"session_id":auth.session_id,
            "expires_in_seconds":auth.lifetime.saturating_sub(auth.started.elapsed()).as_secs_f64().ceil() as u64,
            "phase":if active {"empty"} else {"expired"},"mode":"offline_simulation",
            "permissions":{"device_operations":[],"library_write":active && auth.allow_library_write,
                "simulated_initial_placement":active,"change_routing":active && auth.allow_routing
                    && self.track.as_ref().is_none_or(|t|t.draft.sound.target==Target::H90),
                "insertions":false,"structural_changes":false},
            "device_access":false,"device_writes":0,"device_write_allowed":false,
            "saved_on_device":false,"recall_verified":false,"audio_verified":false});
        if let Some(t) = self.track.as_ref().filter(|_| active) {
            result["phase"] = json!(t.phase);
            result["key"] = json!(t.key);
            result["device"] = json!(t.draft.sound.target);
            result["name"] = json!(t.draft.sound.name);
            result["revision"] = json!(t.draft.sound.revision);
            result["origin"] = json!(t.origin);
            result["pending_manual_changes"] = json!(t.manual.keys().collect::<Vec<_>>());
            result["applied_revision"] = json!(t.applied.as_ref().map(|d| &d.sound.revision));
            result["library_sha256"] = json!(t.original.as_ref().map(|s| digest(&s.bytes)));
            result["library_recall_verified"] = json!(t.phase == Phase::Recalled);
            if t.draft.sound.target == Target::H90 {
                result["hardware_limitation"] = json!(
                    "Physical audition may require creating a persistent H90 program first. That requires separate operator authorization outside this session."
                );
            }
        }
        if let Some(live) = &self.live {
            live.status(&mut result, active);
        }
        result
    }

    pub fn discover(
        &self,
        device: &str,
        model: Option<u32>,
        algorithm: Option<&str>,
    ) -> Result<Value> {
        self.authority.check()?;
        let mut report = match device {
            "qc" if algorithm.is_none() => {
                let mut data = crate::tone::discover(model, None)?;
                if let Some(info) = data["authoring"].as_object_mut() {
                    for key in ["revisions", "add_blocks", "save"] {
                        info.remove(key);
                    }
                }
                data["defaults"] = json!(
                    "Omitted settings use synthetic placement values. Review the complete grid returned by sound_create."
                );
                if model.is_none() {
                    data["example_yaml"] = crate::tone::example()?.into();
                }
                data
            }
            "h90" if model.is_none() => {
                let mut data = crate::h90::tone::discover(algorithm);
                if let Some(info) = data.as_object_mut() {
                    for key in [
                        "working_yaml",
                        "working_revision",
                        "working_entry_required_for_changes",
                        "persistence",
                        "editable_defaults",
                        "adjust",
                    ] {
                        info.remove(key);
                    }
                }
                data
            }
            _ => anyhow::bail!("use qc with optional model or h90 with optional algorithm"),
        };
        report["scope"] = json!("offline_authoring");
        report["session"] = json!({
            "device_operations": [],
            "adjustments": if device=="qc" {
                "Registered grid and lane controls, supported bypasses and scenes"
            } else {
                "Supported portable program knobs on A or B. Routing requires a startup grant"
            },
            "change_routing": device=="h90" && self.authority.allow_routing,
            "requires_independent_definition": true
        });
        report["device_write_allowed"] = json!(false);
        Ok(report)
    }

    fn start(&mut self, name: &str, definition: Option<&[u8]>) -> Result<Value> {
        self.authority.check()?;
        ensure!(self.track.is_none(), "close the current sound first");
        let key = Key::parse(name)?;
        if let Some(live) = &self.live {
            ensure!(
                definition.is_none() && name == live.key.as_str() && !live.stopped(),
                "open only the authorized existing key in an active working session"
            );
        }
        let original = self.library.read(&key)?;
        let bytes = match (definition, &original) {
            (Some(_), Some(_)) => anyhow::bail!("sound already exists. Open it instead"),
            (Some(bytes), None) => bytes,
            (None, Some(file)) => &file.bytes,
            _ => anyhow::bail!("sound does not exist"),
        };
        let (draft, origin) = Document::prepare(&key, bytes)?;
        if let Some(live) = &self.live {
            ensure!(
                matches!(origin, Origin::Independent) && draft.sound.target == live.target,
                "use a resolved independent library definition for the attached device"
            );
        }
        let mut result = json!({"validated":true,"draft":draft.fields});
        if let Configuration::H90Program(program) = &draft.sound.configuration {
            let (controls, assignments) = program.control_tables()?;
            result["editable_controls"] = controls;
            result["controller_assignments"] = assignments;
        }
        self.track = Some(Track {
            key,
            origin,
            baseline: original.as_ref().map(|_| draft.clone()),
            original,
            draft,
            applied: self.live.as_ref().and_then(|live| live.previous.clone()),
            working: None,
            manual: BTreeMap::new(),
            phase: Phase::Validated,
            ticket: None,
            uncertain: None,
        });
        result["status"] = self.status();
        Ok(result)
    }

    pub fn create(&mut self, key: &str, definition: &[u8]) -> Result<Value> {
        self.start(key, Some(definition))
    }
    pub fn open(&mut self, key: &str) -> Result<Value> {
        self.start(key, None)
    }

    pub fn close(&mut self) -> Value {
        let uncertain = self.track.take().is_some_and(|t| t.uncertain.is_some());
        json!({"closed":true,"check_library_before_retry":uncertain,"device_writes":0})
    }

    pub fn dependencies(&self) -> Result<Value> {
        self.authority.check()?;
        let t = self
            .track
            .as_ref()
            .context("create or open a sound first")?;
        recovery::Review::default().sound(&t.draft.sound)
    }

    fn active(&mut self) -> Result<(&mut Authority, &mut Track)> {
        self.authority.check()?;
        let t = self
            .track
            .as_mut()
            .context("create or open a sound first")?;
        ensure!(
            !matches!(
                t.phase,
                Phase::Interrupted | Phase::VerificationIncomplete | Phase::LibraryConflict
            ),
            "session interrupted or file changed. Refresh or reopen before continuing"
        );
        t.check_file(&self.library)?;
        Ok((&mut self.authority, t))
    }
}
