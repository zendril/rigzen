//! Bridge a resolved library entry to an existing, operator-pinned session.
//! The adapter owns its journal and native single-use permits. A library
//! ticket cannot replace either the native preflight or independent readback.
use super::*;

mod qc;

/// A QC editor supplies its last independently resolved definition. The H90
/// planner compares to a fresh observation of its own pinned selection.
pub enum Binding {
    Qc(String),
    H90,
}

pub enum Intent<'a> {
    Qc(Vec<Adjustment>),
    H90(&'a SoundDefinition),
}

impl Intent<'_> {
    pub fn h90_request(
        self,
        session: &crate::h90::install::LiveSession,
        library: &crate::h90::factory::Library,
    ) -> Result<(crate::h90::install::LiveRequest, Value)> {
        let Self::H90(definition) = self else {
            anyhow::bail!("expected an H90 sound")
        };
        let Configuration::H90Program(program) = &definition.configuration else {
            anyhow::bail!("expected an independent H90 program")
        };
        session.sound_request(library, program)
    }
}

pub struct Preview {
    pub plan: Value,
    pub pending_manual_changes: Value,
    pub refresh: Option<Value>,
}

impl Preview {
    pub fn qc(plan: Value) -> Self {
        Self {
            pending_manual_changes: plan["pending_manual_changes"].clone(),
            plan,
            refresh: None,
        }
    }
}

/// Implemented by the same attached editors as the device-specific tools.
/// No selection, placement, save, retry or arbitrary transport entry point.
pub trait Editor: Send {
    fn preview(&mut self, intent: Intent<'_>) -> Result<Preview>;
    fn apply(&mut self, native_id: &str, expires: Instant) -> Result<Value>;
    fn stopped(&self) -> bool {
        false
    }
    fn program_review(&self) -> Result<Value> {
        anyhow::bail!("expected an H90 acceptance review")
    }
    /// QC replays the local verified grid. H90 journals an independent
    /// unchanged refresh and checks the exact preceding program review.
    fn accept(&mut self, review_id: Option<&str>) -> Result<String>;
}

pub(super) struct Attachment {
    pub(super) key: Key,
    pub(super) target: Target,
    pub(super) previous: Option<Doc>,
    stopped: bool,
    editor: Box<dyn Editor>,
    pending: Value,
}

impl Attachment {
    pub(super) fn stopped(&self) -> bool {
        self.stopped || self.editor.stopped()
    }

    pub(super) fn status(&self, status: &mut Value, active: bool) {
        let enabled = active && !self.stopped();
        status["mode"] = json!("live_working_session");
        status["authorized_key"] = json!(self.key);
        status["device"] = json!(self.target);
        status["live_stopped"] = json!(self.stopped());
        status["device_write_allowed"] = json!(enabled);
        status["permissions"]["device_operations"] = if enabled {
            json!([
                "sound_live_preview",
                "sound_live_apply",
                "sound_live_accept"
            ])
        } else {
            json!([])
        };
        status["permissions"]["simulated_initial_placement"] = false.into();
        status["permissions"]["device_save"] = false.into();
        // Each live operation reports access and writes in its own receipt.
        // A local status query cannot assert anything about current hardware.
        if let Some(map) = status.as_object_mut() {
            map.remove("hardware_limitation");
            map.remove("device_access");
            map.remove("device_writes");
        }
        if active {
            status["pending_manual_changes"] = self.pending.clone();
        }
    }

    fn keys(&self) -> (&'static str, &'static str) {
        match self.target {
            Target::Qc => ("preview_id", "request_count"),
            Target::H90 => ("edit_id", "edit_count"),
            Target::Paired => unreachable!(),
        }
    }

    fn verify(&self, receipt: &Value, id: &str, count: u64) -> Result<()> {
        let (key, requests) = self.keys();
        ensure!(
            receipt[key] == id && receipt[requests] == count,
            "unexpected working receipt"
        );
        let verified = match self.target {
            Target::Qc => {
                receipt["working_sha256"].is_string()
                    && receipt["pending_manual_changes"] == self.pending
                    && (receipt["unchanged_outside_plan"] == true
                        || receipt["verified_readback"] == true)
            }
            Target::H90 if count == 0 => receipt["current_observation_verified"] == true,
            Target::H90 => {
                receipt["result_id"].is_string()
                    && receipt["verification"]["saved_programs_unchanged"] == 99
                    && receipt["verification"]["steps"]
                        .as_array()
                        .is_some_and(|steps| {
                            steps.len() as u64 == count
                                && steps.iter().all(|s| s["verified"] == true)
                        })
            }
            Target::Paired => false,
        };
        ensure!(
            verified,
            "missing working readback. Inspect the private journal before continuing"
        );
        Ok(())
    }
}

impl<L: Library> Session<L> {
    /// Consume a new session so no existing offline preview can be promoted.
    pub fn attach(mut self, key: &str, binding: Binding, editor: Box<dyn Editor>) -> Result<Self> {
        self.authority.check()?;
        ensure!(
            self.track.is_none() && self.live.is_none() && !self.authority.allow_routing,
            "attach a single settings-only editor before opening a sound"
        );
        ensure!(
            self.authority.lifetime <= Duration::from_secs(3600),
            "live sessions are limited to one hour"
        );
        let key = Key::parse(key)?;
        let (target, previous) = match binding {
            Binding::Qc(yaml) => {
                let prior = Document::canonical(&key, yaml.as_bytes())?;
                ensure!(
                    prior.sound.target == Target::Qc,
                    "expected a verified QC definition"
                );
                (Target::Qc, Some(prior))
            }
            Binding::H90 => (Target::H90, None),
        };
        self.live = Some(Attachment {
            key,
            target,
            previous,
            editor,
            stopped: false,
            pending: json!([]),
        });
        Ok(self)
    }

    pub fn is_attached(&self) -> bool {
        self.live.is_some()
    }

    pub(super) fn offline(&self) -> Result<()> {
        ensure!(!self.is_attached(), "simulation disabled in live sessions");
        Ok(())
    }

    fn working_editor(&mut self) -> Result<(&mut Authority, &mut Track, &mut Attachment)> {
        self.active()?;
        let live = self
            .live
            .as_mut()
            .context("no authorized working session")?;
        ensure!(
            !live.stopped(),
            "working session stopped. Inspect the journal and device. Do not retry"
        );
        let track = self
            .track
            .as_mut()
            .context("open the authorized key first")?;
        Ok((&mut self.authority, track, live))
    }

    pub fn live_preview(&mut self) -> Result<Value> {
        let (auth, t, live) = self.working_editor()?;
        t.stage(Phase::Validated);
        let intent = match &live.previous {
            Some(base) if live.target == Target::Qc => {
                Intent::Qc(qc::changes(&t.key, base, &t.draft)?)
            }
            _ if live.target == Target::H90 => Intent::H90(&t.draft.sound),
            _ => anyhow::bail!("missing applied QC definition"),
        };
        auth.check()?;
        let Preview {
            plan,
            refresh,
            pending_manual_changes,
        } = live.editor.preview(intent)?;
        ensure!(
            pending_manual_changes.is_array(),
            "missing manual setting review"
        );
        live.pending = pending_manual_changes;
        let (id_key, count_key) = live.keys();
        let can_apply = match live.target {
            Target::Qc => {
                plan["can_apply"] == true
                    && matches!(plan["phase"].as_str(), Some("inspect" | "settings"))
            }
            Target::H90 => plan["request"]["operation"] == "change" && plan["working_only"] == true,
            Target::Paired => false,
        };
        let mut report = json!({"can_apply":can_apply, "review":plan, "observation":refresh,
            "pending_manual_changes":live.pending, "device_access":true, "device_writes":0, "library_writes":0});
        if can_apply {
            let id = plan[id_key]
                .as_str()
                .context("missing native preview")?
                .to_owned();
            let count = plan[count_key]
                .as_u64()
                .context("missing native request count")?;
            let ticket = auth.issue(t, Grant::LiveApply { id, count }, &report)?;
            report["preview_id"] = ticket.into();
            report["planned_device_writes"] = count.into();
        } else {
            t.stage(Phase::Conflict);
        }
        report["status"] = self.status();
        Ok(report)
    }

    pub fn live_apply(&mut self, ticket: &str) -> Result<Value> {
        let (auth, t, live) = self.working_editor()?;
        let Grant::LiveApply { id, count } = t.require(Phase::Previewed, ticket)? else {
            anyhow::bail!("expected a live approval")
        };
        t.stage(Phase::Interrupted);
        auth.check()?;
        // A transport error can occur after the device changed. Neither
        // refreshing the file nor closing the key reopens this editor.
        live.stopped = true;
        let receipt = live
            .editor
            .apply(&id, auth.started + auth.lifetime)
            .context("working edit stopped. Inspect the journal and device. Do not retry")?;
        live.verify(&receipt, &id, count)?;
        t.applied = Some(t.draft.clone());
        live.previous = t.applied.clone();
        t.stage(Phase::Validated);
        live.stopped = false;
        let mut result = json!({"receipt":receipt,"device_access":true,"device_writes":count,"working_readback_verified":true,
            "pending_manual_changes":live.pending,"saved_on_device":false,"library_writes":0});
        if live.pending == json!([]) {
            // If resolution fails after a verified edit, retain the actual
            // receipt and never imply the operation can be sent again.
            let mut offer = || -> Result<String> {
                let review_id = if live.target == Target::H90 {
                    let review = live.editor.program_review()?;
                    ensure!(
                        review["proposed"] == t.draft.fields,
                        "verified H90 working settings differ from the library draft"
                    );
                    let id = review["review_id"]
                        .as_str()
                        .context("missing H90 program review")?
                        .to_owned();
                    result["program_review"] = review;
                    Some(id)
                } else {
                    None
                };
                auth.issue(t, Grant::LiveAccept(review_id), &result)
            };
            match offer() {
                Ok(id) => result["audition_id"] = id.into(),
                Err(error) => {
                    live.stopped = true;
                    t.stage(Phase::VerificationIncomplete);
                    result["acceptance_blocked"] = json!(format!(
                        "{error:#}. Keep the journal and do not repeat the edit"
                    ));
                }
            }
        }
        result["status"] = self.status();
        Ok(result)
    }

    pub fn live_accept(&mut self, ticket: &str) -> Result<Value> {
        let (auth, t, live) = self.working_editor()?;
        let Grant::LiveAccept(review_id) = t.require(Phase::Auditioning, ticket)? else {
            anyhow::bail!("expected a live audition")
        };
        t.stage(Phase::Validated);
        auth.check()?;
        let yaml = live.editor.accept(review_id.as_deref())?;
        let verified = Document::canonical(&t.key, yaml.as_bytes())?;
        ensure!(
            t.draft.same(&verified) && t.draft.fields == verified.fields,
            "working readback differs from the requested sound. Reconcile before acceptance"
        );
        auth.check()?;
        t.stage(Phase::Accepted);
        Ok(
            json!({"yaml":yaml,"device_access":review_id.is_some(),"device_writes":0,"library_writes":0,"saved_on_device":false,
            "unchanged_h90_refresh":review_id.is_some(),"status":self.status()}),
        )
    }
}
