//! A player's complete working tone. The pinned draft selects the starting
//! sound. Only the settings that differ from that sound belong in the file.
use super::{LiveChange, LiveRequest, LiveSession, Target, wire_live};
use crate::h90::tone::Tone;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const FORMAT: &str = "rigzen.h90.live-tone";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Document {
    format: String,
    version: u8,
    program: Value,
    settings: Vec<LiveChange>,
}

/// Parsed private definition. Library compilation checks the references.
/// A session bound to that selection checks the requested working values.
pub struct LiveTone(Document);

impl LiveTone {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let raw: Value = crate::source::change_document(bytes)?;
        ensure!(
            raw.is_object()
                && raw["settings"]
                    .as_array()
                    .is_some_and(|v| v.iter().all(Value::is_object)),
            "expected an H90 live tone with a settings list"
        );
        let mut doc: Document = serde_json::from_value(raw)?;
        ensure!(
            doc.format == FORMAT && doc.version == 1,
            "expected {FORMAT} version 1"
        );
        doc.program = check_program(&doc.program)?;
        let mut controls = BTreeSet::new();
        ensure!(
            doc.settings.len() <= 64,
            "expected at most 64 H90 live settings"
        );
        for item in &doc.settings {
            ensure!(
                matches!(item.side, 'A' | 'B')
                    && !item.control.is_empty()
                    && item.control.trim() == item.control
                    && !item.control.chars().any(char::is_control)
                    && item.value.is_finite(),
                "invalid H90 live setting"
            );
            ensure!(
                controls.insert((item.side, &item.control)),
                "duplicate H90 live setting"
            );
        }
        Ok(Self(doc))
    }

    /// Feed this pinned draft through the normal private library compiler.
    pub fn program_bytes(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&self.0.program)?)
    }

    pub(super) fn settings(&self) -> &[LiveChange] {
        &self.0.settings
    }
}

// JSON clients commonly serialize 27.0 as 27. Allow only exact integer
// spellings of typed floating fields, keeping every key and array index.
fn same_fields(input: &Value, typed: &Value) -> bool {
    match (input, typed) {
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, v)| b.get(key).is_some_and(|w| same_fields(v, w)))
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(v, w)| same_fields(v, w))
        }
        (Value::Number(a), Value::Number(b)) if b.is_f64() && !a.is_f64() => a
            .as_i64()
            .is_some_and(|n| n.unsigned_abs() < (1_u64 << 53) && b.as_f64() == Some(n as f64)),
        _ => input == typed,
    }
}

fn check_program(program: &Value) -> Result<Value> {
    // Require the complete, canonical draft produced by NativeLibrary.
    // In particular, an ordinal alone would permit choosing a new example.
    let typed: Tone =
        serde_json::from_value(program.clone()).context("invalid H90 live tone draft")?;
    let canonical = serde_json::to_value(typed)?;
    ensure!(
        same_fields(program, &canonical)
            && program["format"] == "rigzen.h90.draft"
            && program["version"] == 1
            && program["mode"] == "program"
            && matches!(program["routing"].as_str(), Some("series" | "parallel"))
            && program["name"].as_str().is_some_and(|s| !s.is_empty()
                && s.len() <= 128
                && s.trim() == s
                && !s.chars().any(char::is_control)),
        "expected a complete pinned H90 library draft"
    );
    for (side, bank) in ["A", "B"]
        .into_iter()
        .zip(std::iter::once(&program["a"]).chain(program.get("b")))
    {
        let reference = &bank["reference"];
        // The nested reference binds the *source* side. A numeric origin
        // may be resolved only by the draft compiler, never on reopen.
        let pin = if let Some(origin) = reference.get("without_controllers") {
            ensure!(
                origin["side"] != side
                    && bank.get("assignments").is_none()
                    && bank.get("controls").is_none(),
                "expected an opposite-side H90 copy with shared settings only"
            );
            origin
        } else {
            reference
        };
        ensure!(
            bank["algorithm"].as_str().is_some_and(|s| !s.is_empty()
                && s.trim() == s
                && !s.chars().any(char::is_control)
                && s != "Thru")
                && pin["program"].as_u64().is_some_and(|n| n > 0)
                && matches!(pin["side"].as_str(), Some("A" | "B"))
                && pin["sha256"].as_str().is_some_and(|s| s.len() == 64
                    && s.bytes()
                        .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))),
            "missing or malformed H90 library reference"
        );
    }
    Ok(canonical)
}

fn setting(target: &Target, value: f64) -> LiveChange {
    LiveChange {
        side: target.side,
        control: target.control.clone(),
        value,
    }
}

// Prefer the short player-facing decimal (e.g. a tenth of a dB). Preserve
// the exact f32 image when rounding would put it outside the target range.
pub(super) fn observed(target: &Target, value: f32) -> Result<LiveChange> {
    let short = value.to_string().parse::<f64>()?;
    // A requested decimal endpoint can legitimately round to this wire
    // value. Preserve the existing file representation and journal digest
    // when the shorter number lies outside the original observed interval.
    let number = if short as f32 == value
        && (f64::from(target.min)..=f64::from(target.max)).contains(&short)
        && target.validate_requested(short).is_ok()
    {
        short
    } else {
        f64::from(value)
    };
    Ok(setting(target, number))
}

impl LiveSession {
    pub(super) fn changed_settings(&self) -> Result<Vec<(&Target, f32)>> {
        let rows = wire_live::rows(&self.current.working_data)?;
        let mut changed = Vec::new();
        for t in &self.targets {
            let row = rows
                .iter()
                .find(|row| row.address == t.address)
                .context("missing H90 live control")?;
            if row.value != t.current {
                changed.push((t, row.value));
            } else {
                ensure!(
                    row.position == t.position,
                    "restore the original H90 knob position first"
                );
            }
        }
        Ok(changed)
    }

    /// Export only the original source and net working changes. No device,
    /// playlist, slot, readback or authorization data is copied into the file.
    pub fn tone(&self) -> Result<Value> {
        ensure!(
            !self.restore_only,
            "restore the interrupted H90 revision before exporting a tone"
        );
        let mut settings = Vec::new();
        for (t, value) in self.changed_settings()? {
            settings.push(observed(t, value)?);
        }
        let doc = Document {
            format: FORMAT.into(),
            version: 1,
            program: self.source.clone(),
            settings,
        };
        let yaml = serde_saphyr::to_string(&doc)?;
        let parsed = LiveTone::parse(yaml.as_bytes())?;
        let definition = serde_json::to_value(doc)?;
        ensure!(
            serde_json::to_value(&parsed.0)? == definition,
            "H90 live tone changed during YAML round trip"
        );
        if self.targets.is_empty() {
            wire_live::same(&self.baseline, &self.current.working_data)?;
        } else {
            ensure!(
                self.plan(&self.complete_tone(&parsed)?)?.is_empty(),
                "reloading this H90 live tone would change the working sound"
            );
        }
        Ok(json!({"definition":definition, "yaml":yaml}))
    }

    /// A full tone replaces the prior settings. A missing override returns a
    /// changed control to its precise clean value through the normal planner.
    pub fn tone_request(&self, tone: &LiveTone) -> Result<LiveRequest> {
        let request = self.complete_tone(tone)?;
        self.plan(&request)?;
        Ok(request)
    }

    fn complete_tone(&self, tone: &LiveTone) -> Result<LiveRequest> {
        ensure!(
            tone.0.program == self.source,
            "H90 live tone belongs to a different pinned program"
        );
        let mut changes = tone.0.settings.clone();
        let edited = self.changed_settings()?;
        for &(t, _) in &edited {
            // An omitted override cannot authorize undoing a hand edit.
            if self.manual.protects(t) {
                continue;
            }
            if !changes
                .iter()
                .any(|c| c.side == t.side && c.control == t.control)
            {
                changes.push(setting(t, f64::from(t.current)));
            }
        }
        if changes.is_empty() {
            // Change requires a nonempty set. Repeat a verified observation,
            // including a protected hand edit if all overrides were omitted.
            if let Some(&(target, value)) = edited.first() {
                changes.push(observed(target, value)?);
            } else {
                let first = self
                    .targets
                    .first()
                    .context("no eligible H90 live controls")?;
                changes.push(setting(first, f64::from(first.current)));
            }
        }
        Ok(LiveRequest::Change { changes })
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::Rig;
    use super::*;

    const MIX: [u32; 3] = [0, 6, 0];
    const SIZE: [u32; 3] = [0, 6, 2];

    fn parse(definition: &Value) -> Result<LiveTone> {
        LiveTone::parse(&serde_json::to_vec(definition)?)
    }

    fn exported(session: &LiveSession) -> Result<Value> {
        let report = session.tone()?;
        let yaml = report["yaml"].as_str().unwrap();
        let tone = LiveTone::parse(yaml.as_bytes())?;
        let program: Value = serde_json::from_slice(&tone.program_bytes()?)?;
        assert_eq!(program, session.source);
        for parsed in [tone, parse(&report["definition"])?] {
            let req = session.tone_request(&parsed)?;
            assert!(matches!(req, LiveRequest::Change { .. }));
            assert!(session.plan(&req)?.is_empty());
        }
        Ok(report["definition"].clone())
    }

    #[test]
    fn live_tone_reopens_only_an_exact_pinned_controller_free_copy() -> Result<()> {
        use crate::h90::{
            builder::factory_tests::{count, setup},
            factory::Library,
            tone::NativeLibrary,
        };
        let (profile, directory, files) = setup()?;
        let library = Library::replay(
            &profile,
            2,
            count(3),
            directory,
            (1..=3).zip(files).collect(),
        )?;
        let writer = NativeLibrary::new(&library)?;
        let input = json!({"format":"rigzen.h90.draft","version":1,"name":"Opposite","routing":"series",
            "a":{"algorithm":"Rotary","reference":2},
            "b":{"algorithm":"Room","reference":{"without_controllers":3},"settings":{"input_gain_db":-0.5}}});
        let copy = writer.compile(&serde_json::to_vec(&input)?, None)?;
        assert!(copy.program.effects[1].assignments.is_empty());
        let doc = json!({"format":FORMAT,"version":1,"program":copy.report()["definition"],"settings":[]});
        let yaml = serde_saphyr::to_string(&doc)?;
        for parsed in [parse(&doc)?, LiveTone::parse(yaml.as_bytes())?] {
            let checked = writer.compile(&parsed.program_bytes()?, None)?;
            assert!(checked.program == copy.program);
            assert_eq!(checked.report()["definition"], doc["program"]);
            assert_eq!(checked.report()["assignment_actions"][1]["removed"], 2);
        }
        let origin = &doc["program"]["b"]["reference"]["without_controllers"];
        assert_eq!(origin["side"], "A");
        for (key, value) in [
            ("reference", json!(3)),
            ("reference", json!({"without_controllers":3})),
            (
                "reference",
                json!({"without_controllers":origin,"extra":true}),
            ),
            ("assignments", json!({})),
            ("assignments", json!({"Diffusion":{"remove":true}})),
            ("controls", json!({"Mix":15})),
        ] {
            let mut bad = doc.clone();
            bad["program"]["b"][key] = value;
            assert!(parse(&bad).is_err(), "{key}");
        }
        for (key, value) in [
            ("side", json!("B")),
            ("side", json!("Z")),
            ("program", json!(0)),
            ("sha256", json!("short")),
            ("extra", json!(true)),
        ] {
            let mut bad = doc.clone();
            bad["program"]["b"]["reference"]["without_controllers"][key] = value;
            assert!(parse(&bad).is_err(), "{key}");
        }
        let mut stale = doc.clone();
        stale["program"]["b"]["reference"]["without_controllers"]["sha256"] = json!("0".repeat(64));
        assert!(
            writer
                .compile(&parse(&stale)?.program_bytes()?, None)
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn json_clients_can_round_trip_integral_control_values() -> Result<()> {
        let mut session = Rig::new()?.session()?;
        session.source["a"]["controls"] = json!({"Mix":16.0});
        let mut doc = exported(&session)?;
        doc["program"]["a"]["controls"]["Mix"] = json!(16);
        let req = session.tone_request(&parse(&doc)?)?;
        assert!(session.plan(&req)?.is_empty());
        doc["program"]["a"]["controls"]["Mix"] = json!(17);
        assert!(session.tone_request(&parse(&doc)?).is_err());
        assert!(!same_fields(&json!({"x":null}), &json!({})));
        assert!(!same_fields(
            &json!([9007199254740993_i64]),
            &json!([9007199254740992.0])
        ));
        Ok(())
    }

    #[test]
    fn complete_tone_round_trips_and_omissions_revert_only_prior_edits() -> Result<()> {
        let rig = Rig::new()?;
        let mut session = rig.session()?;
        let original = exported(&session)?;
        assert_eq!(
            original,
            json!({"format":FORMAT, "version":1, "program":session.source, "settings":[]})
        );
        let mut desired = original.clone();
        desired["settings"] = json!([
            {"side":"A","control":"Mix","value":21.0},
            {"side":"A","control":"Size","value":32.0}
        ]);
        let mut edit = session.plan(&session.tone_request(&parse(&desired)?)?)?;
        assert_eq!(edit.len(), 2);
        let first = rig.marked(&[(MIX, 21.)])?;
        let both = rig.marked(&[(MIX, 21.), (SIZE, 32.)])?;
        edit.observe(&rig.events(MIX, 21), &first, None)?;
        edit.observe(&rig.events(SIZE, 32), &both, None)?;
        edit.finish(&mut session, rig.read(&both)?)?;
        let mut saved = exported(&session)?;
        assert_eq!(saved, desired);
        let clean = rig.session()?;
        let reload = clean.tone_request(&parse(&saved)?)?;
        assert_eq!(clean.plan(&reload)?.len(), 2);

        saved["settings"].as_array_mut().unwrap().remove(0);
        let restore = session.tone_request(&parse(&saved)?)?;
        let mut plan = session.plan(&restore)?;
        assert_eq!(plan.len(), 1);
        assert_eq!(plan.review()["steps"][0]["control"], "Mix");
        assert_eq!(plan.review()["steps"][0]["mode"], "display");
        assert_eq!(plan.review()["steps"][0]["to"], 16.);
        let size = rig.marked(&[(SIZE, 32.)])?;
        plan.observe(&rig.events(MIX, 16), &size, None)?;
        plan.finish(&mut session, rig.read(&size)?)?;
        assert_eq!(exported(&session)?, saved);

        let mut restore = session.plan(&session.tone_request(&parse(&original)?)?)?;
        assert_eq!(restore.len(), 1);
        assert_eq!(restore.review()["steps"][0]["control"], "Size");
        let back = rig.marked(&[])?;
        restore.observe(&rig.events(SIZE, 40), &back, None)?;
        restore.finish(&mut session, rig.read(&back)?)?;
        session.restored()?;
        assert_eq!(exported(&session)?, original);
        Ok(())
    }

    #[test]
    fn fractional_settings_preserve_wire_values_through_yaml_and_json() -> Result<()> {
        let program = Rig::new()?.session()?.source;
        let mut gain = Target {
            points: None,
            draft_control: None,
            address: [0, 4, 0],
            algorithm: "Room".into(),
            control: "input_gain_db".into(),
            side: 'A',
            current: 0.,
            min: -60.,
            max: 12.,
            step: Some(0.1),
            mode: "float".into(),
            default: Some(0.),
            position: None,
            unit: "dB".into(),
        };
        for (number, decimal) in [(-0.1f32, -0.1f64), (2.3, 2.3), (-32.7, -32.7)] {
            let change = observed(&gain, number)?;
            assert_eq!(change.value, decimal);
            let doc = Document {
                format: FORMAT.into(),
                version: 1,
                program: program.clone(),
                settings: vec![change],
            };
            let yaml = serde_saphyr::to_string(&doc)?;
            for parsed in [
                LiveTone::parse(yaml.as_bytes())?,
                LiveTone::parse(&serde_json::to_vec(&doc)?)?,
            ] {
                let read = parsed.0.settings[0].value;
                gain.validate_requested(read)?;
                assert_eq!((read as f32).to_bits(), number.to_bits());
            }
        }
        // A short decimal just above a nonintegral f32 maximum must keep
        // its exact observed value rather than move beyond the bound.
        gain.max = 2.3;
        assert_eq!(observed(&gain, 2.3)?.value, f64::from(2.3f32));
        Ok(())
    }

    #[test]
    fn interrupted_exercise_is_never_a_player_definition() -> Result<()> {
        let rig = Rig::new()?;
        let mut session = rig.session()?;
        let mut tone = parse(&exported(&session)?)?;
        let request = LiveRequest::Exercise {
            changes: vec![LiveChange {
                side: 'A',
                control: "Mix".into(),
                value: 21.,
            }],
        };
        let mut edit = session.plan(&request)?;
        let working = rig.marked(&[(MIX, 21.)])?;
        edit.observe(&rig.events(MIX, 21), &working, Some(&working))?;
        edit.interrupted(&mut session, rig.read(&working)?)?;
        assert!(session.tone().is_err());
        assert!(session.tone_request(&tone).is_err());
        tone.0.settings.push(LiveChange {
            side: 'A',
            control: "Mix".into(),
            value: 21.,
        });
        assert!(session.tone_request(&tone).is_err());
        Ok(())
    }

    #[test]
    fn rejects_malformed_drafts_duplicates_and_mismatched_programs() -> Result<()> {
        let session = Rig::new()?.session()?;
        let report = session.tone()?;
        let base = &report["definition"];
        for (path, bad) in [
            ("/format", json!("rigzen.h90.draft")),
            ("/version", json!(2)),
            ("/program", json!({})),
            ("/program/mode", json!("working")),
            ("/program/a/reference", json!(1)),
            ("/program/a/reference/program", json!(0)),
            ("/program/a/reference/side", json!("Z")),
            ("/program/a/reference/sha256", json!("wrong")),
            (
                "/settings",
                json!([
                    {"side":"A","control":"Mix","value":16},
                    {"side":"A","control":"Mix","value":21}
                ]),
            ),
            (
                "/settings",
                json!([{"side":"A","control":"Mix","value":16,"slot":1}]),
            ),
        ] {
            let mut doc = base.clone();
            *doc.pointer_mut(path).unwrap() = bad;
            assert!(parse(&doc).is_err(), "{path}");
        }
        let duplicate = format!("{}\nsettings: []\n", report["yaml"].as_str().unwrap());
        assert!(LiveTone::parse(duplicate.as_bytes()).is_err());
        let mut with_b = base.clone();
        with_b["program"]["b"] = json!({"algorithm":"Room"});
        assert!(parse(&with_b).is_err());
        let mut stale = base.clone();
        stale["program"]["a"]["reference"]["sha256"] = json!("0".repeat(64));
        assert!(session.tone_request(&parse(&stale)?).is_err());
        for (control, value) in [
            ("Mix", -1.),
            ("Mix", 16.00000001),
            ("Mix", 101.),
            ("Unlisted", 1.),
        ] {
            let mut bad = base.clone();
            bad["settings"] = json!([{"side":"A","control":control,"value":value}]);
            assert!(session.tone_request(&parse(&bad)?).is_err());
        }
        Ok(())
    }
}
