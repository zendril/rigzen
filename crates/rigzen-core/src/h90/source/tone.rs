//! Standalone H90 authoring. All device addresses, types, target tables
//! and program metadata are derived here. Working requests can never
//! become native programs or acquire a destination.
use super::*;
use crate::h90::{
    effects,
    general::property_name,
    models::{BOOK, Kind, Model},
};

#[path = "display.rs"]
mod display;
#[path = "draft.rs"]
mod draft;
#[path = "native.rs"]
mod native;
#[path = "regression.rs"]
mod regression;
#[path = "rehearsal.rs"]
mod rehearsal;
#[path = "revision.rs"]
mod revision;
pub(in crate::h90) fn validate_profile(
    input: crate::h90::profile::Sections<'_>,
    catalog: &crate::h90::profile::Catalog,
) -> Result<()> {
    let display = display::load(input)?;
    ensure!(
        display
            .keys()
            .all(|name| catalog.book.named(name).is_none() && name != catalog.book.thru.name),
        "ambiguous H90 display and standalone profiles"
    );
    native::validate_profile(input, catalog, &display)
}

pub use draft::draft;
pub(crate) use native::PortableProgram;
pub use native::{NativeDraft, NativeLibrary, resolve_program, resolve_revision};
pub use regression::regression;
pub use rehearsal::Rehearsal;
pub(in crate::h90) use revision::Delta;
type Overrides = BTreeMap<String, Value>;

pub(crate) const FORMAT: &str = "rigzen.h90";
pub const EXAMPLE: &str = r#"format: rigzen.h90
version: 1
mode: program
name: Example
routing: series
a:
  algorithm: Room
  controls: {Mix: 24, Decay: 1.5}
  assignments:
    Diffusion: {expression: [0, 1]}
"#;
pub const WORKING: &str = r#"format: rigzen.h90
version: 1
mode: working
a:
  algorithm: Room
  controls: {Mix: 24}
"#;

#[derive(Serialize, Deserialize, PartialEq, Clone, Copy, Default)]
#[serde(rename_all = "snake_case")]
enum Mode {
    #[default]
    Program,
    Working,
}

#[derive(Serialize, Deserialize, PartialEq, Clone)]
#[serde(deny_unknown_fields)]
pub struct Tone {
    format: String,
    version: u8,
    #[serde(default)]
    mode: Mode,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    routing: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    program: Overrides,
    a: Bank,
    #[serde(skip_serializing_if = "Option::is_none")]
    b: Option<Bank>,
}

#[derive(Serialize, Deserialize, PartialEq, Clone)]
#[serde(deny_unknown_fields)]
struct Bank {
    algorithm: String,
    /// Only a library-backed draft can retain a reference to an example.
    #[serde(skip_serializing_if = "Option::is_none")]
    reference: Option<native::Reference>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    settings: Overrides,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    controls: BTreeMap<String, ControlValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    assignments: Option<BTreeMap<String, Assignment>>,
}

// Preserve human-readable choices in the author's YAML. Resolve them
// through the exact same registry as numeric input at the device boundary.
#[derive(Serialize, Deserialize, PartialEq, Clone)]
#[serde(untagged, deny_unknown_fields)]
enum ControlValue {
    Number(f64),
    Label(String),
    /// An exact saved-file comparison. This is never a numeric input
    /// domain or evidence of a working movement on its own.
    Measured {
        measured: f64,
        #[serde(skip_serializing_if = "Option::is_none")]
        position: Option<f64>,
    },
}

impl ControlValue {
    fn number(&self, field: &crate::h90::edit::Field) -> Result<f64> {
        match self {
            Self::Number(n) => Ok(*n),
            Self::Measured { .. } => anyhow::bail!("expected an ordinary H90 setting"),
            Self::Label(text) => {
                let labels = field
                    .labels
                    .with_context(|| format!("{} needs a number", field.name))?;
                let index = labels
                    .iter()
                    .position(|label| label == text)
                    .with_context(|| format!("{} needs one of {labels:?}", field.name))?;
                Ok(index as f64)
            }
        }
    }
}

#[derive(Serialize, Deserialize, PartialEq, Clone)]
#[serde(untagged, deny_unknown_fields)]
enum Assignment {
    Hot { hot_switch: u8, end: f64 },
    Pedal { expression: [f64; 2] },
    Cc { midi_cc: u8, range: [f64; 2] },
    // Native operations refer to the pinned library effect. An omitted
    // declaration never deletes its original assignment.
    Add { add: Box<Assignment> },
    Remove { remove: bool },
    Restore { restore: bool },
    RemoveAll { remove_all: bool },
}

fn quantize(value: f64) -> Scalar {
    Scalar::Float(f64::from(value as f32))
}

impl Assignment {
    fn resolve(&self, model: &Model, side: char, key: &str) -> Result<Mapping> {
        let target = model
            .mappings
            .iter()
            .find(|t| t.key == key && t.sides.contains(&side))
            .with_context(|| format!("no supported assignment for {side}.{key}"))?;
        self.resolve_binding(target, side)
    }

    fn resolve_binding(&self, target: &crate::h90::models::Target, side: char) -> Result<Mapping> {
        let key = target.key;
        ensure!(target.sides.contains(&side), "unsupported assignment side");
        let mut m = Mapping {
            knob: target.knob,
            control: key.into(),
            kind: String::new(),
            hot_switch: None,
            source_code: None,
            cc: None,
            start: Scalar::Float(0.),
            end: Scalar::Float(0.),
        };
        let [start, end] = match (target.kind, self) {
            (Kind::HotSwitch, Self::Hot { hot_switch: 2, end }) => {
                m.kind = "hot_switch".into();
                m.hot_switch = Some(2);
                [0., *end]
            }
            (Kind::Expression, Self::Pedal { expression }) => {
                m.kind = "expression".into();
                m.source_code = Some(u8::from(side == 'B'));
                *expression
            }
            (Kind::Midi, Self::Cc { midi_cc, range }) if target.editable_cc.contains(midi_cc) => {
                m.kind = "midi_cc".into();
                m.cc = Some(*midi_cc);
                *range
            }
            _ => bail!("unsupported assignment for {side}.{key}"),
        };
        ensure!(
            [start, end]
                .iter()
                .all(|v| (0.0..=1.).contains(v) && (*v == 0. || *v as f32 != 0.)),
            "normalized assignment endpoints must be in 0..1"
        );
        m.start = quantize(start);
        m.end = quantize(end);
        m.record()?;
        Ok(m)
    }
}

impl Model {
    fn control_by_name(&self, name: &str) -> Result<&crate::h90::edit::Field> {
        let mut hits = self
            .controls
            .iter()
            .filter(|f| name == f.name || name == f.key || name == author::label(f));
        let field = hits
            .next()
            .with_context(|| format!("unknown {} control {name}", self.name))?;
        ensure!(
            hits.next().is_none(),
            "ambiguous {} control {name}",
            self.name
        );
        Ok(field)
    }
    fn resolve<'a, T>(
        &self,
        input: &'a BTreeMap<String, T>,
    ) -> Result<BTreeMap<&'static str, &'a T>> {
        let mut out = BTreeMap::new();
        for (name, val) in input {
            let field = self.control_by_name(name)?;
            ensure!(
                out.insert(field.key, val).is_none(),
                "duplicate or ambiguous {} control {name}",
                self.name
            );
        }
        Ok(out)
    }
}

impl Bank {
    fn manual_value(&self, key: &str, raw: f32) -> Result<Value> {
        let field = BOOK
            .named(&self.algorithm)
            .context("unknown H90 algorithm")?
            .control_by_name(key)?;
        let exact = f64::from(raw);
        ensure!(
            effects::valid(field, exact),
            "invalid manual H90 value for {key}"
        );
        if let Some(names) = field.labels
            && let Some((_, label)) = names
                .iter()
                .enumerate()
                .find(|(i, _)| (*i as f32).to_bits() == raw.to_bits())
        {
            return Ok(json!(label));
        }
        // Widening a native float directly to f64 exposes digits the player
        // never entered. Only shorten it if the control and its bits agree.
        let short: f64 = raw.to_string().parse()?;
        if effects::valid(field, short) && (short as f32).to_bits() == raw.to_bits() {
            Ok(json!(short))
        } else {
            Ok(json!(exact))
        }
    }

    fn normalize(
        &mut self,
        side: char,
        mode: Mode,
        draft: bool,
        changes: Option<&mut Vec<Value>>,
    ) -> Result<&'static Model> {
        ensure!(
            draft || self.reference.is_none(),
            "native references require an H90 library draft"
        );
        let model = BOOK
            .named(&self.algorithm)
            .with_context(|| format!("unknown H90 algorithm on {side}"))?;
        self.normalize_controls(model, side, mode, draft, changes)?;
        self.normalize_assignments(model, side, mode, draft)?;
        Ok(model)
    }

    fn normalize_controls(
        &mut self,
        model: &'static Model,
        side: char,
        mode: Mode,
        draft: bool,
        mut changes: Option<&mut Vec<Value>>,
    ) -> Result<()> {
        let specified = model.resolve(&self.controls)?;
        let mut controls = BTreeMap::new();
        for (index, f) in model.controls.iter().enumerate() {
            let input = match (specified.get(f.key), mode) {
                (Some(val), _) => (*val).clone(),
                (None, Mode::Working) => continue,
                (None, Mode::Program) if draft => continue,
                (None, Mode::Program) => {
                    let default = *model
                        .initial
                        .get(f.key)
                        .with_context(|| format!("supply {side}.{} explicitly", f.name))?;
                    if let Some(log) = changes.as_mut()
                        && let Some(start) = model.editable_default(side, index)
                        && start != default
                    {
                        log.push(json!({"side":side,"control":f.name,"unit":f.unit,"default":default,"value":start}));
                        ControlValue::Number(start)
                    } else {
                        ControlValue::Number(default)
                    }
                }
            };
            let val = input.number(f)?;
            ensure!(
                effects::valid(f, val) && effects::valid(f, f64::from(val as f32)),
                "invalid {side}.{} ({}..{} {})",
                f.name,
                f.min,
                f.max,
                f.unit
            );
            controls.insert(f.name.to_owned(), input);
        }
        self.controls = controls;
        Ok(())
    }

    fn normalize_assignments(
        &mut self,
        model: &Model,
        side: char,
        mode: Mode,
        draft: bool,
    ) -> Result<()> {
        match mode {
            Mode::Working => ensure!(
                self.assignments.is_none() && self.settings.is_empty(),
                "working changes cannot set assignments or effect properties"
            ),
            Mode::Program if draft && self.assignments.as_ref().is_none_or(BTreeMap::is_empty) => {
                self.assignments = None;
            }
            Mode::Program => {
                let assignments = self
                    .assignments
                    .as_ref()
                    .filter(|m| !m.is_empty())
                    .with_context(|| {
                        format!("native H90 creation requires a supported assignment on {side}")
                    })?;
                let spec = model.resolve(assignments)?;
                let mut named = BTreeMap::new();
                for f in &model.controls {
                    if let Some(a) = spec.get(f.key) {
                        if draft && self.reference.is_some() {
                            match a {
                                Assignment::Add { add } => {
                                    add.resolve(model, side, f.key)?;
                                }
                                Assignment::Remove { remove: true }
                                | Assignment::Restore { restore: true } => (),
                                _ => {
                                    a.resolve(model, side, f.key)?;
                                }
                            }
                        } else {
                            a.resolve(model, side, f.key)?;
                        }
                        named.insert(f.name.to_owned(), (*a).clone());
                    }
                }
                self.assignments = Some(named);
            }
        }
        Ok(())
    }

    fn side(&self, letter: char, name: &str) -> Result<Side> {
        let m = BOOK
            .named(&self.algorithm)
            .context("unknown H90 algorithm")?;
        let input = self.assignments.as_ref().context("missing assignments")?;
        let mut assignments = Vec::new();
        let mut controls = Settings::new();
        for f in &m.controls {
            let v = self.controls.get(f.name).context("missing H90 setting")?;
            controls.insert(f.key.to_owned(), quantize(v.number(f)?));
            if let Some(a) = input.get(f.name) {
                assignments.push(a.resolve(m, letter, f.key)?);
            }
        }
        Ok(Side {
            label: m.name.to_owned(),
            properties: properties(false, &self.settings)?,
            algorithm: Some(Algorithm {
                code: m.code,
                name: m.name.into(),
                version: m.version.into(),
                product: m.product.into(),
                preset_name: name.into(),
                controls,
                assignments,
                auxiliary: Settings::new(),
            }),
        })
    }
}

// System and insert properties retain the versioned baseline. Only the
// named, scoped settings in the model registry accept user values.
fn properties(program: bool, values: &Overrides) -> Result<Properties> {
    let mut table: Properties = (0..=28)
        .filter_map(|id| {
            let (name, kind) = property_name(program, id)?;
            let scalar = match kind {
                1 => PropertyValue::Float(match (program, id) {
                    (true, 15 | 16) => 100.,
                    (true, 17) | (false, 5) => 1.,
                    _ => 0.,
                }),
                3 => PropertyValue::Integer(0),
                _ => unreachable!(),
            };
            Some((
                id,
                Property {
                    name: name.to_owned(),
                    scalar,
                },
            ))
        })
        .collect();
    for key in values.keys() {
        ensure!(
            BOOK.settings
                .iter()
                .any(|f| f.key == key && f.index(program).is_some()),
            "unknown H90 {} property {key}",
            if program { "program" } else { "effect" }
        );
    }
    for f in &BOOK.settings {
        if let Some(id) = f.index(program) {
            table.get_mut(&id).context("unknown H90 property")?.scalar =
                f.encode(values.get(f.key).unwrap_or(&f.default))?;
        }
    }
    Ok(table)
}

fn targets() -> [Targets; 2] {
    let general = (0..6)
        .map(|i| {
            let object = ["alg-in-gain-obj", "alg-out-gain-obj", "alg-tails-obj"][i as usize % 3];
            (
                i,
                Target {
                    bank: 4,
                    side_index: (i / 3) as u8,
                    object: object.into(),
                },
            )
        })
        .collect();
    let bypass = (0..6)
        .map(|i| {
            let (bank, side_index) = [(1, 0), (5, 0), (5, 1)][i as usize % 3];
            let object = if i < 3 {
                "activeBypassLatching-obj"
            } else {
                "activeBypassMomentary-obj"
            };
            (
                i,
                Target {
                    bank,
                    side_index,
                    object: object.into(),
                },
            )
        })
        .collect();
    [general, bypass]
}

impl Tone {
    pub fn recognizes(bytes: &[u8]) -> bool {
        crate::source::change_document::<Value>(bytes).is_ok_and(|v| v["format"] == FORMAT)
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        Self::read_tone(bytes, None)
    }

    /// Record defaults filled by the program parser. Resolve aliases with
    /// the same registry as normalization, including labels carrying units.
    pub(crate) fn inherited(&self, raw: &Value) -> Result<BTreeMap<String, Value>> {
        let original: Self = serde_json::from_value(raw.clone())?;
        let mut inherited = BTreeMap::new();
        if original.routing.is_none() {
            inherited.insert("/routing".into(), json!(self.routing));
        }
        if original.b.is_none() {
            inherited.insert("/b/algorithm".into(), json!(BOOK.thru.name));
        }
        let mut settings = |prefix: &str, program: bool, values: &Overrides| {
            for f in &BOOK.settings {
                if f.index(program).is_some() && !values.contains_key(f.key) {
                    inherited.insert(format!("{prefix}/{}", f.key), f.default.clone());
                }
            }
        };
        settings("/program", true, &original.program);
        settings("/a/settings", false, &original.a.settings);
        if let Some(b) = &original.b {
            settings("/b/settings", false, &b.settings);
        }
        for (side, bank) in [("a", Some(&original.a)), ("b", original.b.as_ref())] {
            let Some(bank) = bank else { continue };
            let model = BOOK
                .named(&bank.algorithm)
                .context("missing H90 algorithm")?;
            let supplied = model.resolve(&bank.controls)?;
            for field in &model.controls {
                if !supplied.contains_key(field.key) {
                    let key = field.name.replace('~', "~0").replace('/', "~1");
                    inherited.insert(
                        format!("/{side}/controls/{key}"),
                        json!(model.initial[field.key]),
                    );
                }
            }
        }
        Ok(inherited)
    }

    /// Offline authoring only. Never applied implicitly by preview, execution,
    /// journal replay, or a request targeting an existing working program.
    pub fn check_document(bytes: &[u8], editable_defaults: bool) -> Result<(Self, Value)> {
        let mut changes = Vec::new();
        let tone = Self::read_tone(bytes, editable_defaults.then_some(&mut changes))?;
        let mut report = tone.check()?;
        if editable_defaults {
            report["editable_defaults"] = json!({"omitted_controls_only":true,
                "changes":changes,"scope":"new_program","hardware_verified":false});
        }
        Ok((tone, report))
    }

    fn validate_name(&self) -> Result<()> {
        if let Some(name) = &self.name {
            ensure!(
                !name.is_empty()
                    && name.trim() == name
                    && name.len() <= 128
                    && !name.chars().any(char::is_control),
                "invalid H90 name"
            );
        }
        Ok(())
    }

    fn read_tone(bytes: &[u8], mut changes: Option<&mut Vec<Value>>) -> Result<Self> {
        let mut tone: Self = crate::source::change_document(bytes)?;
        ensure!(
            tone.format == FORMAT && tone.version == 1,
            "expected rigzen.h90 version 1"
        );
        tone.validate_name()?;
        ensure!(
            changes.is_none() || tone.mode == Mode::Program,
            "editable defaults apply only to new H90 programs"
        );
        let a = tone
            .a
            .normalize('A', tone.mode, false, changes.as_deref_mut())?;
        let b = tone
            .b
            .as_mut()
            .map(|s| s.normalize('B', tone.mode, false, changes))
            .transpose()?;
        let shape = BOOK
            .layout([a.code, b.map_or(BOOK.thru.code, |m| m.code)])
            .context("unsupported H90 effect pair")?;
        match tone.mode {
            Mode::Program => {
                let routing = tone.routing.get_or_insert_with(|| "series".to_owned());
                ensure!(
                    shape.create.contains(&routing.as_str()),
                    "unsupported H90 creation routing"
                );
                tone.definition()?.encode()?;
            }
            Mode::Working => {
                ensure!(
                    tone.routing.is_none() && tone.program.is_empty(),
                    "working requests cannot change routing or program settings"
                );
                ensure!(
                    !tone.a.controls.is_empty()
                        || tone.b.as_ref().is_some_and(|b| !b.controls.is_empty()),
                    "supply at least one working control"
                );
            }
        }
        Ok(tone)
    }

    pub(crate) fn definition(&self) -> Result<Definition> {
        ensure!(
            self.mode == Mode::Program,
            "working changes are never standalone imports"
        );
        let name = self.name.as_ref().context("H90 program needs a name")?;
        let b = match &self.b {
            Some(bank) => bank.side('B', name)?,
            None => Side {
                label: BOOK.thru.label.into(),
                properties: properties(false, &Overrides::new())?,
                algorithm: None,
            },
        };
        Ok(Definition {
            name: name.to_owned(),
            routing: self.routing.clone().context("missing routing")?,
            program: properties(true, &self.program)?,
            targets: targets(),
            a: self.a.side('A', name)?,
            b,
        })
    }

    pub(in crate::h90) fn requests(&self, saved: &Definition) -> Result<Vec<variation::Knob>> {
        ensure!(
            self.name.as_ref().is_none_or(|n| n == &saved.name),
            "selected H90 name differs"
        );
        ensure!(
            saved.b.algorithm.is_some() == self.b.is_some(),
            "selected H90 layout differs"
        );
        if self.mode == Mode::Program {
            // A complete program can be reused after installation. Nothing
            // except the explicit effect controls can change in place.
            let mut requested = self.definition()?;
            for (side, base) in [(&mut requested.a, &saved.a), (&mut requested.b, &saved.b)] {
                if let (Some(a), Some(b)) = (&mut side.algorithm, &base.algorithm) {
                    a.controls.clone_from(&b.controls);
                }
            }
            ensure!(
                &requested == saved,
                "H90 layout, assignments or protected settings differ. Use mode working for a controls-only request"
            );
        }
        let mut knobs = Vec::new();
        for (letter, bank, base) in [
            ('A', Some(&self.a), &saved.a),
            ('B', self.b.as_ref(), &saved.b),
        ] {
            let Some(bank) = bank else { continue };
            let a = base.algorithm.as_ref().context("missing H90 effect")?;
            let model = BOOK
                .code(a.code)
                .filter(|m| m.name == bank.algorithm)
                .context("wrong H90 algorithm")?;
            for (index, f) in model.controls.iter().enumerate() {
                let Some(input) = bank.controls.get(f.name) else {
                    continue;
                };
                let requested = input.number(f)?;
                let base = match a.controls.get(f.key) {
                    Some(Scalar::Float(n)) => *n as f32,
                    Some(Scalar::Integer(n)) => *n as f32,
                    _ => bail!("invalid H90 control"),
                };
                knobs.push(variation::Knob {
                    side: letter,
                    model,
                    index,
                    base,
                    requested,
                });
            }
        }
        ensure!(!knobs.is_empty(), "missing H90 controls");
        Ok(knobs)
    }

    /// Keep the complete accepted program across successive sparse requests.
    /// A complete replacement still has to match the protected native profile
    /// in requests() before any in-place change can be planned.
    pub fn revised_by(&self, patch: &Self) -> Result<Self> {
        if patch.mode == Mode::Program {
            return Ok(patch.clone());
        }
        ensure!(
            self.a.algorithm == patch.a.algorithm
                && self.b.as_ref().map(|b| &b.algorithm) == patch.b.as_ref().map(|b| &b.algorithm),
            "an H90 working revision must keep both effect identities"
        );
        let mut next = self.clone();
        if let Some(name) = &patch.name {
            ensure!(
                self.name.as_ref().is_none_or(|n| n == name),
                "different H90 program name"
            );
            next.name = Some(name.clone());
        }
        next.a.controls.extend(patch.a.controls.clone());
        if let (Some(b), Some(overrides)) = (&mut next.b, &patch.b) {
            b.controls.extend(overrides.controls.clone());
        }
        Self::parse(&serde_json::to_vec(&next)?)
    }

    /// Change one named knob in the same human-readable definition. Resolve
    /// aliases with the normal parser before replacing the canonical name.
    /// Eligibility for a device write is checked separately on the target.
    pub fn revise(&self, side: char, control: &str, value: Value) -> Result<Self> {
        self.revise_many(&[crate::source::Adjustment {
            at: side.to_string(),
            control: control.into(),
            value,
            scene: None,
        }])
    }

    pub(in crate::h90) fn with_manual(&self, changes: &[Value]) -> Result<Self> {
        let edits = changes
            .iter()
            .map(|item| {
                let side: char = serde_json::from_value(item["side"].clone())?;
                let key = item["key"]
                    .as_str()
                    .context("unknown manual H90 parameter")?;
                let bank = match side {
                    'A' => &self.a,
                    'B' => self.b.as_ref().context("H90 side B is Thru")?,
                    _ => bail!("unknown H90 side"),
                };
                Ok(crate::source::Adjustment {
                    at: side.to_string(),
                    control: key.into(),
                    value: bank
                        .manual_value(key, serde_json::from_value(item["working"].clone())?)?,
                    scene: None,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        self.revise_many(&edits)
    }

    pub fn revise_many(&self, edits: &[crate::source::Adjustment]) -> Result<Self> {
        let revised = self.apply_edits(edits)?;
        Self::parse(&serde_json::to_vec(&revised)?)
    }

    fn apply_edits(&self, edits: &[crate::source::Adjustment]) -> Result<Self> {
        ensure!(!edits.is_empty(), "supply at least one H90 adjustment");
        let mut revised = self.clone();
        let mut seen = std::collections::BTreeSet::new();
        for edit in edits {
            ensure!(edit.scene.is_none(), "H90 adjustments have no QC scene");
            let at = edit.at.as_str();
            if at == "layout" && self.format == draft::FORMAT {
                ensure!(
                    seen.insert((at, edit.control.as_str())),
                    "repeated layout change"
                );
                revised.replace_layout(edit, edits)?;
                continue;
            }
            if !matches!(at, "A" | "B") {
                ensure!(
                    self.mode == Mode::Program,
                    "only a complete H90 program can define settings or assignments"
                );
            }
            if matches!(at, "program" | "a.settings" | "b.settings") {
                let settings = match at {
                    "program" => &mut revised.program,
                    "a.settings" => &mut revised.a.settings,
                    _ => &mut revised.b.as_mut().context("H90 side B is Thru")?.settings,
                };
                ensure!(
                    seen.insert((at, edit.control.as_str())),
                    "repeated H90 property {at}.{}",
                    edit.control
                );
                settings.insert(edit.control.clone(), edit.value.clone());
                continue;
            }
            let bank = match at {
                "A" | "a.assignments" => &mut revised.a,
                "B" | "b.assignments" => revised.b.as_mut().context("H90 side B is Thru")?,
                _ => bail!(
                    "use H90 side A or B or a declared program, settings or assignments location"
                ),
            };
            let native_sense = bank.algorithm == "Rotary"
                && at == "A"
                && edit.control == "Mod Sense"
                && bank.reference.is_some();
            let model = BOOK.named(&bank.algorithm).filter(|_| !native_sense);
            let (key, label) = if let Some(model) = model {
                let field = model.control_by_name(&edit.control)?;
                (field.key, field.name)
            } else {
                ensure!(
                    self.format == draft::FORMAT
                        && (matches!(at, "A" | "B") || bank.reference.is_some()),
                    "no reviewed H90 profile for {at}"
                );
                (edit.control.as_str(), edit.control.as_str())
            };
            ensure!(
                seen.insert((at, key)),
                "repeated H90 control {at}.{label} in the same revision"
            );
            if matches!(at, "a.assignments" | "b.assignments") {
                let assignments = bank.assignments.get_or_insert_default();
                if edit.value == json!({"remove":true}) && bank.reference.is_none() {
                    ensure!(
                        assignments.remove(label).is_some(),
                        "no assignment to remove at {at}.{label}"
                    );
                } else {
                    let value = serde_json::from_value(edit.value.clone())
                        .context("expected a supported H90 assignment")?;
                    if bank.reference.is_some()
                        && matches!(value, Assignment::Restore { restore: true })
                        && matches!(
                            assignments.get(label),
                            Some(
                                Assignment::Remove { remove: true }
                                    | Assignment::RemoveAll { remove_all: true }
                            )
                        )
                    {
                        // A knob made editable by removing its controller belongs to
                        // that removal. Restore the reference value with the mapping.
                        // Reserve the knob so neither edit order can hide a conflict.
                        let side = if at == "a.assignments" { "A" } else { "B" };
                        ensure!(
                            seen.insert((side, key)),
                            "cannot restore the assignment and change {side}.{label} together"
                        );
                        bank.controls.remove(label);
                    }
                    assignments.insert(label.into(), value);
                }
            } else if (model.is_none() || bank.reference.is_some())
                && edit.value == json!({"remove":true})
            {
                ensure!(
                    bank.controls.remove(label).is_some(),
                    "no H90 draft override to remove at {at}.{label}"
                );
            } else {
                let change: ControlValue = serde_json::from_value(edit.value.clone())
                    .context("use a numeric value or an exact H90 choice label")?;
                bank.controls.insert(label.into(), change);
            }
        }
        Ok(revised)
    }

    pub fn yaml(&self) -> Result<String> {
        let yaml = serde_saphyr::to_string(self)?;
        ensure!(
            &Self::parse(yaml.as_bytes())? == self,
            "H90 YAML round trip changed the definition"
        );
        Ok(yaml)
    }

    pub fn check(&self) -> Result<Value> {
        let mut report = json!({"format":"rigzen.h90.check","version":1,"mode":self.mode,
            "valid":true,"definition":self,"standalone_program":self.mode==Mode::Program,
            "device_access":false,"hardware_verified":false,"saved":false});
        let mut eligible = Vec::new();
        let mut fixed = Vec::new();
        let mut limits = Vec::new();
        for (side, bank) in [('A', Some(&self.a)), ('B', self.b.as_ref())] {
            let Some(bank) = bank else { continue };
            let model = BOOK.named(&bank.algorithm).context("missing H90 model")?;
            for (index, f) in model.controls.iter().enumerate() {
                let Some(input) = bank.controls.get(f.name) else {
                    continue;
                };
                let requested = input.number(f)?;
                let key = format!("{side}.{}", f.name);
                if let Some(rule) = model.working_input(side, index) {
                    if rule.accepts(requested) {
                        eligible.push(key);
                        continue;
                    }
                    let mut limit = json!({"control":key,"requested":requested,"reason":rule.limit(),
                        "whole_numbers":rule.bounds(),"applies_to":["saved","working","requested"]});
                    if f.unit == "%" {
                        limit["whole_percent"] = json!(rule.bounds());
                    }
                    limits.push(limit);
                }
                fixed.push(key);
            }
        }
        report["working"] = json!({"eligible_for_preview":eligible,"must_already_match":fixed,"entry_limits":limits,
             "requires_current_observation":true,"saved_and_working_values_must_be_reversible":true});
        if self.mode == Mode::Program {
            let d = self.definition()?;
            report["native_roundtrip_verified"] = json!(Definition::read(&d.encode()?)? == d);
            let mut settings = profile();
            settings["program"] = resolved(true, &self.program);
            settings["a"] = resolved(false, &self.a.settings);
            if let Some(b) = &self.b {
                settings["b"] = resolved(false, &b.settings);
            }
            report["program_profile"] = settings;
            report["working"]["program_profile_must_match"] = true.into();
        }
        Ok(report)
    }
}

fn resolved(program: bool, values: &Overrides) -> Value {
    let mut data = json!({});
    for f in &BOOK.settings {
        if f.index(program).is_some() {
            data[f.key] = values.get(f.key).unwrap_or(&f.default).clone();
        }
    }
    data
}

fn profile() -> Value {
    json!({"routing":"series","tempo_sync":false,"bypass_code":0,
        "extra_algorithm_fields":"omitted","required_assignments_per_active_side":1,
        "assignment_endpoints":[0,1]})
}

fn settings_catalog(program: bool) -> Value {
    let mut data = json!({});
    for f in &BOOK.settings {
        if f.index(program).is_some() {
            data[f.key] = json!({"domain":f.domain,"default":f.default,
                "program_creation":true,"working_write":false});
        }
    }
    data
}

/// The same checked profile declarations feed model lookup and inventory.
pub(crate) fn registered_controls(algorithm: Option<&str>) -> BTreeMap<&'static str, Value> {
    let mut models = BTreeMap::new();
    for m in &BOOK.algorithms {
        if algorithm.is_some_and(|n| !n.eq_ignore_ascii_case(m.name)) {
            continue;
        }
        let controls = m
            .controls
            .iter()
            .enumerate().map(|(index,f)| {
                let binding = m.mappings.iter().find(|t| t.key == f.key).map(|t| {
                    let form = match t.kind {
                        Kind::HotSwitch => json!({"hot_switch":2,"end":0.5}),
                        Kind::Expression => json!({"expression":[0,1]}),
                        Kind::Midi => json!({"midi_cc":t.editable_cc[0],"range":[0,1]}),
                    };
                    json!({"kind":t.kind(),"sides":t.sides,"example":form,"allowed_cc":t.editable_cc,
                        "allowed_hot_switch":if t.kind == Kind::HotSwitch {vec![2]}else{vec![]},
                        "normalized_endpoints":[0,1],"reversed_range":t.kind != Kind::HotSwitch,
                        "working_write":false})
                });
                let working=m.input_info(index);
                (
                    f.name,
                    json!({"key":f.key,"unit":f.unit,"min":f.min,"max":f.max,
                "integer":f.integer,"choices":f.choices,"named_values":f.labels.map(|[a,b]|json!({(a):0,(b):1})),"default":m.initial.get(f.key),
                "required_for_program": !m.initial.contains_key(f.key),
                "assignment":binding,"working_entry":working}),
                )
            })
            .collect::<BTreeMap<_, _>>();
        models.insert(m.name, json!({"version":m.version,"controls":controls}));
    }
    models
}

/// A data contract shared by CLI and assistant. An observation can never
/// register an algorithm or extend the set of writable parameters.
pub fn discover(algorithm: Option<&str>) -> Value {
    let models = registered_controls(algorithm);
    let combinations = BOOK
        .layouts
        .iter()
        .filter(|s| {
            algorithm.is_none_or(|n| s.effects.iter().any(|name| name.eq_ignore_ascii_case(n)))
        })
        .map(|s| json!({"a":s.effects[0],"b":s.effects[1],"routing":s.create}))
        .collect::<Vec<_>>();
    json!({"format":"rigzen.h90.models","version":1,"firmware":crate::firmware::H90,
        "algorithms":models,"layouts":combinations,"program_profile":profile(),
        "portable_program":{"format":"rigzen.h90.program","cli":"tone h90-resolve","tool":"h90_resolve",
            "rehearse":"h90_rehearse","independent_algorithms":BOOK.algorithms.iter().map(|m|m.name).collect::<Vec<_>>(),
            "routing":["series","parallel"],"sides":["A","B"],"omit_b_for_thru":true,
            "assignment_optional_in_draft":true,"device_write_allowed":false},
        "draft":draft::discovery(algorithm),
        "program_settings":{"at":"program","fields":settings_catalog(true)},
        "effect_settings":{"at":["a.settings","b.settings"],"fields":settings_catalog(false)},
        "default_scope":"new programs only","working_entry_required_for_changes":true,
        "editable_defaults":{"available_in":"h90_check","cli":"tone check --editable-defaults",
            "changes":"omitted program controls with reviewed working inputs only","automatic":false},
        "adjust":{"changes":"one preview per group","knobs":["A","B"],
            "program_authoring_only":["program","a.settings","b.settings","a.assignments","b.assignments"],
            "remove_assignment":{"remove":true}},
        "working_revision":{"preflight_all":true,"readback_each":true,"atomic":false,"automatic_retry":false},
        "persistence":{"operator_cli_only":true,"automatic_save":false,
            "create":{"flag":"--h90-slot","requires":"inactive_init","slot_min":1,"slot_max":99},
            "save_active":{"flag":"--confirm-active","slot_min":2,"slot_max":99,"requires_verified_edit":"registered_working_controls",
               "layouts":BOOK.layouts.iter().filter(|layout| layout.sides().any(|(side,m)| (0..m.controls.len()).any(|i|m.working_input(side,i).is_some()))).map(|layout|layout.effects).collect::<Vec<_>>(),
               "clean_session_start":true,"same_title_ascii":true,
               "hardware_verified":false,"requires_separate_approval":true,"automatic_recall":false}},
        "program_yaml":EXAMPLE,"working_yaml":WORKING,"device_access":false})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Source;
    #[test]
    fn compact_program_builds_independent_native_files_and_rejects_working_imports() -> Result<()> {
        let t = Tone::parse(EXAMPLE.as_bytes())?;
        let yaml = t.yaml()?;
        let native = Source::parse(yaml.as_bytes())?.build()?.files;
        assert_eq!(native.len(), 1);
        let d = Definition::read(native.values().next().unwrap())?;
        assert_eq!(d.routing, "series");
        let a = d.a.algorithm.unwrap();
        assert_eq!(a.controls.len(), 10);
        assert_eq!(json!(a.controls["mmix"]), 24.);
        assert_eq!(json!(a.controls["dcay"]), 1.5);
        assert_eq!(a.assignments[0].control, "diff");
        assert!(d.b.algorithm.is_none());
        let as_json = serde_json::to_vec(&t)?;
        assert_eq!(native, Source::parse(&as_json)?.build()?.files);
        let sparse = Tone::parse(WORKING.as_bytes())?;
        assert!(sparse.definition().is_err());
        assert_eq!(
            sparse.check()?["working"]["eligible_for_preview"],
            json!(["A.Mix"])
        );
        let fixed = Tone::parse(WORKING.replace("Mix: 24", "Decay: 5, Mix: 24.5").as_bytes())?;
        assert_eq!(
            fixed.check()?["working"]["must_already_match"],
            json!(["A.Mix", "A.Decay"])
        );
        assert!(Source::parse(WORKING.as_bytes()).is_err());
        Ok(())
    }

    #[test]
    fn standalone_h90_program_enters_only_the_reviewed_single_init_path() -> Result<()> {
        use crate::{
            h90::install::{Policy, guarded_target},
            source::Installer,
        };
        let target = guarded_target()?;
        let source = Source::parse(EXAMPLE.as_bytes())?;
        let installer = Installer::source(&source, &Default::default(), Some(1))?;
        assert!(target.init_digest(99).is_err());
        let init = target.init_digest(1)?;
        let policy = Policy {
            allowed: [1].into(),
            init_sha256: Some(init.clone()),
        };
        let plan = installer.h90_plan(&target, &policy)?;
        let stage = plan.stage(&target, plan.report()["plan_id"].as_str().unwrap())?;
        let create = plan.creation(stage)?;
        assert_eq!(create.preview()["previous"]["previous_sha256"], init);
        assert_eq!(create.preview()["slot"], 1);
        assert_eq!(create.preview()["operation"], "one_persistent_import");
        assert_eq!(create.preview()["auto_recall"], false);
        assert!(create.authorize("not-the-reviewed-id", true).is_err());
        Ok(())
    }
    #[test]
    fn two_sides_discrete_domains_mappings_and_inverted_ranges() -> Result<()> {
        let input = r#"format: rigzen.h90
version: 1
name: Pair
a:
  algorithm: Rotary
  controls: {Mix: 18, Type: 0, Balance: 98, Rotor Speed: 8, Horn Speed: 1, Tone: 3, Depth Mod: 0, Speed Mod: 11, Mod Rate: 0.25, Mod Source: 1}
  assignments:
    Horn Speed: {expression: [1, 0]}
    Mix: {midi_cc: 21, range: [0.1, 0.9]}
b:
  algorithm: Spring
  settings: {input_gain_db: -2.5, tails: true}
  controls: {Springs: 2, Spring Type: 1}
  assignments:
    Tremolo Speed: {expression: [1, 0]}
    Tremolo Intensity: {hot_switch: 2, end: 0.75}
"#;
        let t = Tone::parse(input.as_bytes())?;
        let d = t.definition()?;
        assert!(d.b.properties[&0].scalar == PropertyValue::Float(-2.5));
        assert!(d.a.properties[&0].scalar == PropertyValue::Float(0.));
        assert!(d.b.properties[&3].scalar == PropertyValue::Integer(1));
        let b = d.b.algorithm.unwrap();
        assert_eq!(b.assignments[1].source_code, Some(1));
        assert_eq!(b.assignments[1].start.normalized()?, 1.);
        assert_eq!(b.assignments[1].end.normalized()?, 0.);
        assert_eq!(d.a.algorithm.unwrap().assignments[0].cc, Some(21));
        assert!(t.check()?["native_roundtrip_verified"] == true);
        for (a, b) in [
            ("Springs: 2", "Springs: 1.5"),
            ("0.25", "0.2"),
            ("midi_cc: 21", "midi_cc: 32"),
            ("hot_switch: 2", "hot_switch: 1"),
            ("Mod Source: 1", "Bogus: 1"),
            ("1, 0]", "1.01, 0]"),
        ] {
            assert!(Tone::parse(input.replace(a, b).as_bytes()).is_err(), "{a}");
        }
        Ok(())
    }

    #[test]
    fn scoped_names_and_partial_defaults_compile_to_the_same_numeric_program() -> Result<()> {
        let spec = discover(Some("Rotary"));
        let fields = spec["algorithms"]["Rotary"]["controls"]
            .as_object()
            .unwrap();
        let required = fields
            .iter()
            .filter(|(_, v)| v["required_for_program"] == true)
            .map(|(k, _)| k.as_str())
            .collect::<BTreeSet<_>>();
        assert_eq!(required, BTreeSet::from(["Mod Rate", "Mod Source"]));
        assert_eq!(fields["Mod Source"]["named_values"]["Triangle"], 1);
        let text = r#"format: rigzen.h90
version: 1
name: Labels
a:
  algorithm: Rotary
  controls: {Type: Giant, Mod Source: Triangle, Mod Rate: 0.125}
  assignments: {Horn Speed: {expression: [0, 1]}}
b:
  algorithm: Spring
  controls: {Spring Type: Small, Tremolo Position: Post}
  assignments: {Tremolo Intensity: {hot_switch: 2, end: 0.5}}
"#;
        let t = Tone::parse(text.as_bytes())?;
        let yaml = t.yaml()?;
        assert!(yaml.contains("Triangle") && yaml.contains("Small"));
        let mut numeric = serde_json::to_value(&t)?;
        for (side, key, n) in [
            ("a", "Type", 1),
            ("a", "Mod Source", 1),
            ("b", "Spring Type", 0),
            ("b", "Tremolo Position", 1),
        ] {
            numeric[side]["controls"][key] = json!(n);
        }
        let d = Tone::parse(&serde_json::to_vec(&numeric)?)?.definition()?;
        assert_eq!(t.definition()?.encode()?, d.encode()?);
        assert_eq!(d.a.algorithm.as_ref().unwrap().controls.len(), 10);
        assert_eq!(d.b.algorithm.as_ref().unwrap().controls.len(), 12);
        assert_eq!(t.requests(&d)?.len(), 22);
        for (a, b) in [
            ("Triangle", "Giant"),
            ("Small", "Triangle"),
            ("Post", "true"),
            ("Mod Source: Triangle, ", ""),
            (", Mod Rate: 0.125", ""),
            ("0.125", "\"0.125\""),
        ] {
            assert!(Tone::parse(text.replace(a, b).as_bytes()).is_err(), "{a}");
        }
        let defaults = Tone::parse(EXAMPLE.replace("Mix: 24, ", "").as_bytes())?;
        let check = defaults.check()?;
        assert_eq!(check["working"]["entry_limits"][0]["control"], "A.Mix");
        assert_eq!(
            check["working"]["entry_limits"][0]["whole_percent"],
            json!([1, 100])
        );
        Ok(())
    }

    #[test]
    fn editable_starts_are_opt_in_explicit_values_win_and_both_sides_can_iterate() -> Result<()> {
        let text = br#"format: rigzen.h90
version: 1
name: Start
a:
  algorithm: Rotary
  controls: {Type: Giant, Mod Source: Triangle, Mod Rate: 0.125, mmis: 16.75}
  assignments: {Horn Speed: {expression: [0, 1]}}
b:
  algorithm: Spring
  controls: {Tremolo Position: Post, Spring Type: Small, Mod Level: 0}
  assignments: {Tremolo Intensity: {hot_switch: 2, end: 0.5}}
"#;
        let (regular, plain) = Tone::check_document(text, false)?;
        assert!(regular == Tone::parse(text)?);
        assert!(plain.get("editable_defaults").is_none());
        let (start, report) = Tone::check_document(text, true)?;
        let changes = report["editable_defaults"]["changes"].as_array().unwrap();
        assert_eq!(changes.len(), 8);
        let mut projected = plain["definition"].clone();
        for row in changes {
            let bank = match row["side"].as_str() {
                Some("A") => "a",
                Some("B") => "b",
                _ => panic!("unknown side"),
            };
            let key = row["control"].as_str().unwrap();
            let prior = &mut projected[bank]["controls"][key];
            assert_eq!(*prior, row["default"]);
            *prior = row["value"].clone();
        }
        assert_eq!(report["definition"], projected);
        assert_eq!(projected["a"]["controls"]["Mix"], 16.75);
        assert_eq!(projected["b"]["controls"]["Mod Level"], 0.);
        assert_eq!(projected["a"]["controls"]["Type"], "Giant");
        assert_eq!(projected["b"]["controls"]["Tremolo Position"], "Post");
        assert_eq!(
            report["working"]["entry_limits"].as_array().unwrap().len(),
            2
        );
        let (again, second) = Tone::check_document(start.yaml()?.as_bytes(), true)?;
        assert!(again == start);
        assert_eq!(second["editable_defaults"]["changes"], json!([]));
        assert!(Tone::check_document(WORKING.as_bytes(), true).is_err());
        let mut sim = Rehearsal::default();
        sim.apply(&start, None)?;
        let next = start
            .revise('A', "Tone", json!(42))?
            .revise('B', "Resonance", json!(43))?;
        let changed = sim.apply(&next, None)?;
        assert_eq!(changed["working_edits"], 2);
        assert_eq!(sim.apply(&next, None)?["working_edits"], 0);
        assert_eq!(sim.save(&next)?["hardware_verified"], false);
        Ok(())
    }

    #[test]
    fn sparse_requests_retain_earlier_knobs_and_the_authoritative_program() -> Result<()> {
        let first = Tone::parse(EXAMPLE.as_bytes())?;
        let size = Tone::parse(WORKING.replace("Mix: 24", "Size: 48").as_bytes())?;
        let mix = Tone::parse(WORKING.replace("Mix: 24", "Mix: 31").as_bytes())?;
        let latest = first.revised_by(&size)?.revised_by(&mix)?;
        assert!(
            latest
                == first
                    .revise('A', "Size", json!(48))?
                    .revise('A', "Mix", json!(31))?
        );
        latest.definition()?.encode()?;
        let sparse = size.revised_by(&mix)?;
        assert!(sparse.definition().is_err());
        assert_eq!(
            serde_json::to_value(&sparse)?["a"]["controls"],
            json!({"Mix":31.0,"Size":48.0})
        );
        let wrong = Tone::parse(WORKING.replace("Room", "Spring").as_bytes())?;
        assert!(first.revised_by(&wrong).is_err());
        let named = Tone::parse(
            WORKING
                .replace("mode: working", "mode: working\nname: Another")
                .as_bytes(),
        )?;
        assert!(first.revised_by(&named).is_err());
        Ok(())
    }

    #[test]
    fn a_sparse_revision_retains_the_other_effect_and_named_choices() -> Result<()> {
        let doc = Tone::parse(
            br#"format: rigzen.h90
version: 1
mode: working
a: {algorithm: Rotary, controls: {Tone: 29}}
b: {algorithm: Spring, controls: {Spring Type: Small}}
"#,
        )?;
        let next = doc
            .revise('B', "styp", json!("Large"))?
            .revise('B', "Tension", json!(34))?;
        let d = serde_json::to_value(&next)?;
        assert_eq!(d["a"]["controls"], json!({"Tone":29.0}));
        assert_eq!(
            d["b"]["controls"],
            json!({"Spring Type":"Large","Tension":34.0})
        );
        assert_eq!(
            next.check()?["working"]["must_already_match"],
            json!(["B.Spring Type"])
        );
        assert!(next.revise('A', "Spring Type", json!(1)).is_err());
        assert!(next.revise('B', "Spring Type", json!("Huge")).is_err());
        assert!(next.revise('C', "Mix", json!(25)).is_err());
        Ok(())
    }

    #[test]
    fn general_settings_have_separate_program_and_effect_addresses() -> Result<()> {
        let spec = discover(Some("Room"));
        assert_eq!(
            spec["program_settings"]["fields"]["mix_percent"]["domain"]["step"],
            1.
        );
        assert_eq!(
            spec["effect_settings"]["fields"]["output_gain_db"]["working_write"],
            false
        );
        let mut doc = serde_json::to_value(Tone::parse(EXAMPLE.as_bytes())?)?;
        doc["program"] = json!({"mix_percent":62,"input_gain_db":-2.1,"output_gain_db":-0.7,
            "tempo_bpm":124.75,"tails":true,"kill_dry":"off"});
        doc["a"]["settings"] = json!({"input_gain_db":-5.5,"output_gain_db":1.1,
            "tails":false,"kill_dry":"on"});
        let t = Tone::parse(&serde_json::to_vec(&doc)?)?;
        let yaml = t.yaml()?;
        let data = Source::parse(yaml.as_bytes())?.build()?.files;
        let d = Definition::read(data.values().next().unwrap())?;
        let float = |p: &Properties, id, n: f32| assert!(p[&id].scalar == PropertyValue::Float(n));
        let flag = |p: &Properties, id, n| assert!(p[&id].scalar == PropertyValue::Integer(n));
        float(&d.program, 0, 62.);
        float(&d.program, 1, -2.1);
        float(&d.program, 2, -0.7);
        float(&d.program, 23, 124.75);
        flag(&d.program, 27, 1);
        flag(&d.program, 28, 1);
        float(&d.a.properties, 0, -5.5);
        float(&d.a.properties, 1, 1.1);
        flag(&d.a.properties, 6, 2);
        flag(&d.a.properties, 3, 0);
        float(&d.b.properties, 0, 0.);
        assert_eq!(json!(d.a.algorithm.as_ref().unwrap().controls["mmix"]), 24.);
        assert_eq!(t.check()?["program_profile"]["program"]["mix_percent"], 62);
        assert!(t.requests(&d).is_ok());
        // General settings cannot sneak into a working parameter update.
        assert!(Tone::parse(EXAMPLE.as_bytes())?.requests(&d).is_err());
        assert!(
            Tone::parse(
                WORKING
                    .replace("a:", "program: {mix_percent: 62}\na:")
                    .as_bytes()
            )
            .is_err()
        );
        assert!(
            Tone::parse(
                WORKING
                    .replace(
                        "algorithm: Room",
                        "algorithm: Room\n  settings: {tails: true}"
                    )
                    .as_bytes()
            )
            .is_err()
        );
        for bad in [
            json!({"tempo_bpm":19}),
            json!({"tempo_bpm":120.001}),
            json!({"tempo_bpm":501}),
            json!({"mix_percent":25.5}),
            json!({"output_gain_db":12.1}),
            json!({"input_gain_db":-60.1}),
            json!({"output_gain_db":"-1"}),
            json!({"tails":1}),
            json!({"kill_dry":2}),
            json!({"bypass":true}),
            json!({"mix_percent":null}),
        ] {
            doc["program"] = bad;
            assert!(Tone::parse(&serde_json::to_vec(&doc)?).is_err(), "{doc}");
        }
        doc["program"] = json!({});
        doc["a"]["settings"] = json!({"mix_percent":50});
        assert!(Tone::parse(&serde_json::to_vec(&doc)?).is_err());
        Ok(())
    }

    #[test]
    fn reject_conflicting_or_unresolved_intent() {
        for (from, to) in [
            ("Mix: 24", "Mix: 24, mmix: 25"),
            ("Mix: 24", "Mix: 24, Mix: 25"),
            ("Mix: 24", "Mix: null"),
            ("Mix: 24", "Mix: 101"),
            ("series", "parallel"),
            ("mode: program", "mode: working"),
            ("Diffusion:", "Size:"),
            ("Room", "Unknown"),
            ("version: 1", "version: 1\nslot: 4"),
            ("Diffusion: {expression: [0, 1]}", "{}"),
            ("expression: [0, 1]", "expression: [0, 1], midi_cc: 20"),
        ] {
            assert!(
                Tone::parse(EXAMPLE.replace(from, to).as_bytes()).is_err(),
                "{to}"
            );
        }
    }
}
