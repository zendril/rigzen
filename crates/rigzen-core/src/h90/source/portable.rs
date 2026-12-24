//! A complete, offline H90 program. Resolve an example once, then rebuild
//! solely from typed settings. This module cannot produce a NativeDraft,
//! a device binding, a write permit or a physical save receipt.
use super::*;
use crate::h90::{Buffer, builder::Assignment as Record};
#[path = "portable_effect.rs"]
mod effect;
use effect::Part;
#[path = "replacement.rs"]
mod replacement;
#[cfg(test)]
#[path = "portable_tests.rs"]
mod tests;

const SIGNATURE: &str = "rigzen.h90.program";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PortableProgram {
    format: String,
    version: u8,
    firmware: String,
    pub(crate) name: String,
    routing: String,
    program: Properties,
    a: Part,
    b: Part,
    // Detect accidental changes to protected fields, including omissions.
    // This is never authentication or evidence about a device.
    settings_sha256: String,
}

impl PortableProgram {
    pub(crate) fn kill_dry_sources(&self) -> BTreeMap<&'static str, Option<bool>> {
        crate::h90::source::kill_dry_sources(&self.program, &self.a.properties, &self.b.properties)
    }

    /// Compare the entire independent program with a saved playlist entry
    /// whose references were resolved by the target effect directory.
    pub(in crate::h90) fn matches_saved(&self, bytes: &[u8], names: [&str; 2]) -> Result<bool> {
        if self.names() != names {
            return Ok(false);
        }
        let saved = Self::from_native(&NativeProgram::decode(bytes)?, names)?;
        Ok(serde_json::to_value(saved)? == serde_json::to_value(self)?)
    }

    pub(crate) fn from_source(source: &crate::h90::source::Definition) -> Result<Self> {
        let name = |side: &crate::h90::source::Side| -> Result<_> {
            match &side.algorithm {
                Some(a) => Ok(BOOK.code(a.code).context("unknown H90 algorithm")?.name),
                None => Ok(BOOK.thru.name),
            }
        };
        Self::from_native(
            &NativeProgram::decode(&source.encode()?)?,
            [name(&source.a)?, name(&source.b)?],
        )
    }

    pub(in crate::h90) fn names(&self) -> [&str; 2] {
        [&self.a.algorithm, &self.b.algorithm]
    }

    fn guard(&self, program: &NativeProgram) -> Result<String> {
        Ok(digest(&serde_json::to_vec(&(
            SIGNATURE,
            1,
            &self.firmware,
            self.names(),
            digest(&program.offline()?),
        ))?))
    }

    fn from_native(program: &NativeProgram, names: [&str; 2]) -> Result<Self> {
        let part = |i: usize| {
            Part::read(names[i], &program.effects[i])
                .with_context(|| format!("{} still requires its H90 library example", names[i]))
        };
        let mut source = Self {
            format: SIGNATURE.into(),
            version: 1,
            firmware: crate::firmware::H90.into(),
            name: program.name.clone(),
            routing: program.routing.clone(),
            program: program.program.clone(),
            a: part(0)?,
            b: part(1)?,
            settings_sha256: String::new(),
        };
        // Normalize JSON spelling only. Compare the entire original program,
        // including order, links, targets, flags, endpoints and exact scalars.
        let mut original = program.clone();
        for effect in &mut original.effects {
            if let Some(raw) = &mut effect.payload {
                let mut fields = Value::Object(Buffer::algorithm(raw)?);
                fields.sort_all_objects();
                *raw = serde_json::to_vec(&fields)?;
            }
        }
        source.settings_sha256 = source.guard(&original)?;
        ensure!(
            source.compile()? == original,
            "H90 program needs its original example to preserve all settings"
        );
        Ok(source)
    }

    fn compile(&self) -> Result<NativeProgram> {
        ensure!(
            self.format == SIGNATURE && self.version == 1 && self.firmware == crate::firmware::H90,
            "unsupported H90 program version or firmware"
        );
        ensure!(
            !self.name.is_empty()
                && self.name.trim() == self.name
                && self.name.len() <= 128
                && !self.name.chars().any(char::is_control)
                && matches!(self.routing.as_str(), "series" | "parallel"),
            "invalid H90 program name or routing"
        );
        let build = |part: &Part, side| {
            part.build(side).with_context(||
            format!("H90 {side} {} requires a compatible construction profile or the original library example",part.algorithm))
        };
        let program = NativeProgram {
            name: self.name.clone(),
            routing: self.routing.clone(),
            program: self.program.clone(),
            targets: targets(),
            effects: [build(&self.a, 'A')?, build(&self.b, 'B')?],
        };
        ensure!(
            self.guard(&program)? == self.settings_sha256,
            "H90 program settings changed. Resolve the edited draft again"
        );
        Ok(program)
    }

    pub(crate) fn parse(raw: &Value) -> Result<Self> {
        let source: Self = serde_json::from_value(raw.clone())?;
        ensure!(
            serde_json::to_value(&source)? == *raw,
            "unknown or inexact H90 program fields"
        );
        source.compile()?;
        Ok(source)
    }

    pub(crate) fn build(&self) -> Result<crate::source::Built> {
        let program = self.compile()?;
        let data = program.offline()?;
        let report = json!({"format":"rigzen.source-check","version":1,"offline_only":true,
            "hardware_ready":false,"device_write_allowed":false,"dependencies":self.dependencies(),
            "blockers":["h90_device_binding","device_save_and_recall"],
            "h90":{"name":self.name,"routing":self.routing,"sha256":digest(&data),"bytes":data.len(),
            "assignments":program.effects.each_ref().map(|e|e.assignments.len())}});
        Ok(crate::source::Built {
            files: BTreeMap::from([("h90-offline.pgm90", data)]),
            report,
        })
    }

    pub(crate) fn dependencies(&self) -> Value {
        json!({"h90":{"firmware":self.firmware,"algorithms":self.names(),"requires_library":false}})
    }

    fn swapped(&self) -> Result<Self> {
        ensure!(
            self.b.algorithm != BOOK.thru.name,
            "Thru must remain on H90 side B"
        );
        let mut program = self.compile()?;
        for (i, name) in self.names().into_iter().enumerate() {
            native_assignment::rebind(name, ['A', 'B'][i], ['B', 'A'][i], &mut program.effects[i])
                .with_context(|| {
                    format!("cannot preserve {name} assignments on the opposite side")
                })?;
        }
        program.effects.swap(0, 1);
        Self::from_native(&program, [&self.b.algorithm, &self.a.algorithm])
    }

    /// Only profile-checked, independently editable knobs may bridge a complete
    /// program to the live editor. Replaying those knobs must account for
    /// every difference, including protected controllers and routing.
    pub(in crate::h90) fn working_changes(&self, desired: &Self) -> Result<Vec<Adjustment>> {
        ensure!(
            self.names() == desired.names(),
            "H90 working edits cannot replace an effect"
        );
        let before = self.compile()?;
        let after = desired.compile()?;
        let mut changes = Vec::new();
        for (i, side) in ['A', 'B'].into_iter().enumerate() {
            native_edit::portable_changes(
                self.names()[i],
                side,
                &before.effects[i],
                &after.effects[i],
                &mut changes,
            )?;
        }
        let rebuilt = if changes.is_empty() {
            serde_json::to_value(self)?
        } else {
            serde_json::to_value(self.revised(&changes)?)?
        };
        ensure!(
            rebuilt == serde_json::to_value(desired)?,
            "H90 working edits must preserve the selected program, algorithms, routing and assignments"
        );
        Ok(changes)
    }

    pub(crate) fn revised(&self, changes: &[Adjustment]) -> Result<Self> {
        // A working or simulated sound session never edits the controller table.
        self.revise(changes, false)
    }

    fn revise(&self, changes: &[Adjustment], file_only: bool) -> Result<Self> {
        ensure!(!changes.is_empty(), "supply H90 changes");
        let mut program = self.compile()?;
        let mut seen = BTreeSet::new();
        let mut assignments = [Vec::new(), Vec::new()];
        let mut knobs = [Vec::new(), Vec::new()];
        for edit in changes {
            ensure!(edit.scene.is_none(), "H90 programs have no QC scene");
            match edit.at.as_str() {
                "A" => knobs[0].push(edit),
                "B" => knobs[1].push(edit),
                "a.assignments" | "b.assignments" => {
                    ensure!(
                        file_only,
                        "revise controllers separately with offline h90-resolve"
                    );
                    assignments[usize::from(edit.at == "b.assignments")].push(edit);
                }
                "layout" if edit.control == "routing" => {
                    ensure!(seen.insert(('R', "routing")), "duplicate H90 routing");
                    program.routing = edit
                        .value
                        .as_str()
                        .context("expected a routing name")?
                        .to_owned();
                }
                _ => bail!("unknown independent H90 revision location"),
            };
        }
        // Keep all originally assigned knobs locked for the entire request.
        // Do not let a removal or a knob alias bypass that protection.
        for (i, side) in ['A', 'B'].into_iter().enumerate() {
            let effect = &mut program.effects[i];
            let name = self.names()[i];
            if !knobs[i].is_empty() {
                native_edit::revise_portable(effect, name, side, &knobs[i], &mut seen)?;
            }
            if !assignments[i].is_empty() {
                native_assignment::revise_file(effect, name, side, &assignments[i], &mut seen)?;
            }
        }
        Self::from_native(&program, self.names())
    }

    pub(crate) fn control_tables(&self) -> Result<(Value, Value)> {
        let program = self.compile()?;
        Ok((
            native_edit::describe_portable(self.names(), &program)?,
            native_assignment::controller_assignments(self.names(), &program),
        ))
    }

    fn report(&self) -> Result<Value> {
        let definition = serde_json::to_value(self)?;
        let yaml = serde_saphyr::to_string(&definition)?;
        let read = Self::parse(&crate::source::change_document(yaml.as_bytes())?)?;
        let program = read.compile()?;
        ensure!(program == self.compile()?, "H90 YAML changed the program");
        let built = read.build()?;
        Ok(
            json!({"format":"rigzen.h90.resolved","version":1,"definition":definition,"yaml":yaml,
            "native_sha256":built.report["h90"]["sha256"],"algorithms":self.names(),"routing":self.routing,
            "editable_controls":native_edit::describe_portable(self.names(), &program)?,
            "controller_assignments":native_assignment::controller_assignments(self.names(), &program),
            "assignments":built.report["h90"]["assignments"],"native_roundtrip_verified":true,
            "requires_library":false,"requires_session":false,"device_access":false,"device_writes":0,
            "device_write_allowed":false,"hardware_verified":false,"saved":false,"recall_verified":false}),
        )
    }
}

// Reuse the registry and side-specific assignment rules without widening
// Tone::parse or the transport's much narrower set of approved layouts.
fn independent(mut doc: Tone) -> Result<PortableProgram> {
    doc.validate_arrangement(&draft::directory(None)?)?;
    let name = doc.name.as_deref().context("missing H90 program name")?;
    let construct = |bank: &mut Bank, side| -> Result<Effect> {
        ensure!(
            bank.reference.is_none(),
            "supply the pinned H90 library for side {side}"
        );
        let model = BOOK
            .named(&bank.algorithm)
            .context("no independent H90 model")?;
        bank.normalize_controls(model, side, Mode::Program, false, None)?;
        bank.assignments.get_or_insert_with(BTreeMap::new);
        let data = bank.side(side, name)?;
        let alg = data.algorithm.context("missing H90 algorithm")?;
        Ok(Effect {
            label: data.label,
            code: alg.code,
            properties: data.properties,
            payload: Some(serde_json::to_vec(&alg.payload()?)?),
            objects: vec![],
            assignments: alg
                .assignments
                .iter()
                .map(Record::from_mapping)
                .collect::<Result<_>>()?,
        })
    };
    let a = construct(&mut doc.a, 'A')?;
    let b = match &mut doc.b {
        Some(bank) => construct(bank, 'B')?,
        None => Effect {
            label: BOOK.thru.label.into(),
            code: BOOK.thru.code,
            properties: properties(false, &Overrides::new())?,
            payload: None,
            objects: vec![],
            assignments: vec![],
        },
    };
    let program = NativeProgram {
        name: name.into(),
        routing: doc.routing.context("missing routing")?,
        program: properties(true, &doc.program)?,
        targets: targets(),
        effects: [a, b],
    };
    PortableProgram::from_native(
        &program,
        [
            &doc.a.algorithm,
            doc.b.as_ref().map_or(BOOK.thru.name, |b| &b.algorithm),
        ],
    )
}

impl NativeDraft {
    pub(in crate::h90) fn portable(&self) -> Result<PortableProgram> {
        PortableProgram::from_native(&self.program, self.names.each_ref().map(String::as_str))
    }

    pub(in crate::h90) fn resolved_program(&self) -> Result<Value> {
        self.portable()?.report()
    }
}

/// Accept only pinned inputs when using a library. A live tone must go
/// through its checked selection, even when it reports no working edits.
pub fn resolve_program(bytes: &[u8], library: Option<&NativeLibrary>, swap: bool) -> Result<Value> {
    resolve_revision(bytes, library, swap, None)
}

pub fn resolve_revision(
    bytes: &[u8],
    library: Option<&NativeLibrary>,
    swap: bool,
    changes: Option<&[Adjustment]>,
) -> Result<Value> {
    let raw: Value = crate::source::change_document(bytes)?;
    ensure!(
        changes.is_none() || (!swap && raw["format"] == SIGNATURE),
        "revise a resolved H90 program separately from a swap"
    );
    let source = match raw["format"].as_str() {
        Some(SIGNATURE) => PortableProgram::parse(&raw)?,
        Some(FORMAT) => {
            let doc = Tone::parse(bytes)?;
            let data = doc.definition()?.encode()?;
            PortableProgram::from_native(
                &NativeProgram::decode(&data)?,
                [
                    &doc.a.algorithm,
                    doc.b.as_ref().map_or(BOOK.thru.name, |b| &b.algorithm),
                ],
            )?
        }
        Some(draft::FORMAT)
            if raw["a"].get("reference").is_some() || raw["b"].get("reference").is_some() =>
        {
            let draft = library
                .context("supply the H90 library for the pinned effects")?
                .compile(bytes, None)?;
            ensure!(
                !draft.guarded_selector && !draft.guarded_position,
                "resolve protected H90 settings through the exercised live session"
            );
            ensure!(
                draft.report["definition"] == raw,
                "review and use the complete pinned H90 draft first"
            );
            draft.portable()?
        }
        Some(draft::FORMAT) => independent(serde_json::from_value(raw)?)?,
        Some("rigzen.h90.live-tone") => {
            bail!("resolve working settings through their verified H90 selection")
        }
        _ => bail!("expected an H90 program or draft"),
    };
    if let Some(edits) = changes {
        let next = source.revise(edits, true)?;
        let mut report = next.report()?;
        let before = source.compile()?;
        let after = next.compile()?;
        report["assignment_changes"] = json!(
            [0, 1].map(|i| { native_assignment::changes(&before.effects[i], &after.effects[i]) })
        );
        report["changed"] =
            json!(report["definition"]["settings_sha256"] != source.settings_sha256);
        return Ok(report);
    }
    if swap {
        source.swapped()?.report()
    } else {
        source.report()
    }
}
