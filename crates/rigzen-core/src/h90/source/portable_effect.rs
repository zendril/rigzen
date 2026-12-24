//! Identity-free saved effect data. Never accept native payloads, arbitrary
//! assignment headers or an unrecognized control layout from a document.
use super::*;
use crate::h90::{
    Buffer,
    builder::{Assignment as Record, Object},
    comparison,
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Part {
    pub algorithm: String,
    label: String,
    code: u32,
    pub(super) properties: Properties,
    pub(super) controls: Settings,
    objects: Vec<NamedObject>,
    assignments: Vec<Controller>,
}

// The order of both vectors is part of the native representation.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct NamedObject {
    name: String,
    fields: Vec<Field>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Field {
    Float(f32),
    Integer(i32),
    Position(f32),
    Subdivision(u32),
}

impl NamedObject {
    fn read(o: &Object) -> Result<Self> {
        let fields = o
            .properties
            .iter()
            .map(|&(key, kind, bits)| {
                Ok(match (key, kind) {
                    (0, 1) => Field::Float(f32::from_bits(bits)),
                    (0, 3) => Field::Integer(bits as i32),
                    (1, 1) => Field::Position(f32::from_bits(bits)),
                    (2, 3) => Field::Subdivision(bits),
                    _ => bail!("unknown H90 object property"),
                })
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            name: o.name.clone(),
            fields,
        })
    }

    fn build(&self) -> Object {
        let properties = self
            .fields
            .iter()
            .map(|field| match *field {
                Field::Float(v) => (0, 1, v.to_bits()),
                Field::Integer(v) => (0, 3, v as u32),
                Field::Position(v) => (1, 1, v.to_bits()),
                Field::Subdivision(v) => (2, 3, v),
            })
            .collect();
        Object {
            name: self.name.clone(),
            properties,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Input {
    Local(u8),
    MidiCc(u8),
    // A distinct source signature on the two saved PolyFlex objects.
    // This is a preservation rule only, with no assignable input number.
    ManualFlex,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Controller {
    target: String,
    input: Input,
    normalized: bool,
    range: [f32; 2],
}

impl Controller {
    fn read(row: &Record) -> Result<Self> {
        let value = |i| f32::from_le_bytes(row.data[i..i + 4].try_into().unwrap());
        let item = Self {
            target: row.target.clone(),
            input: if row.data[2] == 4 && row.kind == 0 {
                Input::ManualFlex
            } else {
                native_edit::local_controller(row).map_or(Input::MidiCc(row.data[2]), Input::Local)
            },
            normalized: row.kind == 1,
            range: [value(24), value(28)],
        };
        ensure!(
            item.build()? == *row,
            "unrecognized H90 controller on {}",
            row.target
        );
        Ok(item)
    }

    fn build(&self) -> Result<Record> {
        let [start, end] = self.range;
        let mut data = [0; 32];
        let (header, high) = match self.input {
            Input::Local(id @ 0..=5) => {
                let class = if id < 3 { 2 } else { 5 };
                (
                    [0, 0, 3, 0, id, 0, 0, 0, 255, 255, 255, 255, 0, class, 0, 0],
                    1_f32,
                )
            }
            Input::MidiCc(cc @ 0..=127) if self.normalized => (
                [0, 0, cc, 176, cc, 0, 0, 0, 0, 0, 255, 240, 1, 2, 0, 0],
                127.,
            ),
            Input::ManualFlex
                if !self.normalized
                    && matches!(self.target.as_str(), "ManualFlexA-obj" | "ManualFlexB-obj")
                    && start.to_bits() == 0
                    && end == 1. =>
            {
                ([0, 0, 4, 0, 0, 0, 0, 0, 255, 255, 255, 255, 0, 2, 0, 0], 1.)
            }
            _ => bail!("unsupported H90 controller input"),
        };
        data[..16].copy_from_slice(&header);
        for (index, n) in [(20, high), (24, start), (28, end)] {
            data[index..index + 4].copy_from_slice(&n.to_le_bytes());
        }
        let kind = u32::from(self.normalized);
        Record::validate_range(kind, &data)?;
        Ok(Record {
            target: self.target.clone(),
            kind,
            data,
        })
    }
}

impl Part {
    pub(super) fn read(algorithm: &str, effect: &Effect) -> Result<Self> {
        let controls = if let Some(raw) = &effect.payload {
            serde_json::from_value(Value::Object(Buffer::algorithm(raw)?))?
        } else {
            Settings::new()
        };
        Ok(Self {
            algorithm: algorithm.to_owned(),
            label: effect.label.clone(),
            code: effect.code,
            properties: effect.properties.clone(),
            controls,
            objects: effect
                .objects
                .iter()
                .map(NamedObject::read)
                .collect::<Result<_>>()?,
            assignments: effect
                .assignments
                .iter()
                .map(Controller::read)
                .collect::<Result<_>>()?,
        })
    }

    pub(super) fn build(&self, side: char) -> Result<Effect> {
        let effect = Effect {
            label: self.label.clone(),
            code: self.code,
            properties: self.properties.clone(),
            payload: (!self.controls.is_empty())
                .then(|| serde_json::to_vec(&self.controls))
                .transpose()?,
            objects: self.objects.iter().map(NamedObject::build).collect(),
            assignments: self
                .assignments
                .iter()
                .map(Controller::build)
                .collect::<Result<_>>()?,
        };
        let name = self.algorithm.as_str();
        if name == BOOK.thru.name || name == "Mute" {
            // The validated directory supplies the algorithm name. Both
            // empty effects have the same label and code. The protected
            // names distinguish them in the file and the receiver directory.
            ensure!(
                side == 'B'
                    && self.label == BOOK.thru.label
                    && self.code == BOOK.thru.code
                    && effect.objects.is_empty()
                    && effect.payload.is_none()
                    && effect.assignments.is_empty(),
                "invalid empty H90 {name}"
            );
        } else if let Some(raw) = &effect.payload {
            let fields = Buffer::algorithm(raw)?;
            ensure!(effect.objects.is_empty(), "invalid H90 JSON effect");
            if BOOK.named(name).is_some() {
                ensure!(
                    fields.get("preset_name").is_some_and(Value::is_string),
                    "missing H90 preset name"
                );
            }
            if BOOK
                .named(name)
                .is_some_and(|model| model.code == effect.code)
            {
                // This check operates on a disposable clone. It accounts for
                // every assignment and every mirror, including inverted ranges.
                if !native_edit::preserved_assignments(name, side, &effect) {
                    native_assignment::detach_registered(name, side, &mut effect.clone())?;
                }
            } else {
                ensure!(
                    native_edit::portable_layout(name, side, &effect, &fields),
                    "unverified H90 algorithm version, controls or assignment layout"
                );
            }
            for (key, value) in &self.controls {
                if let Scalar::Text(text) = value {
                    ensure!(
                        matches!(
                            key.as_str(),
                            "algorithm_name" | "product_id" | "version" | "preset_name"
                        ) || (BOOK.named(name).is_none()
                            && native_edit::SWITCH_KEYS.contains(&key.as_str()))
                            || BOOK.named(name).is_some_and(|model| model
                                .control_references
                                .contains(&key.as_str())
                                && model.controls.iter().any(|c| c.key == text)),
                        "unknown H90 text field {key}"
                    );
                }
            }
        } else {
            comparison::native_controls::portable_objects(name, &effect)?;
            let mut manual = BTreeSet::new();
            for (input, assignment) in self.assignments.iter().zip(&effect.assignments) {
                let local = native_edit::local_controller(assignment).is_some();
                let flex = matches!(input.input, Input::ManualFlex)
                    && manual.insert(assignment.target.as_str());
                ensure!(
                    (local || flex)
                        && (effect.objects.iter().any(|o| o.name == assignment.target)
                            || matches!(
                                assignment.target.as_str(),
                                "alg-in-gain-obj" | "alg-out-gain-obj" | "alg-hotknob-obj"
                            )),
                    "unknown H90 object controller"
                );
            }
            if !manual.is_empty() {
                ensure!(
                    name == "PolyFlex"
                        && side == 'A'
                        && effect.code == 0
                        && manual.len() == 2
                        && effect.assignments.len() == 3
                        && effect
                            .assignments
                            .iter()
                            .any(|r| r.target == "alg-hotknob-obj"
                                && native_edit::known_controller(r)),
                    "incomplete H90 Manual Flex assignments"
                );
            }
        }
        Ok(effect)
    }
}
