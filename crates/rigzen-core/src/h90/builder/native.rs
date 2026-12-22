//! Compose effects from checked native library records. The regular source
//! reader and installer do not accept these structs. In particular the
//! presence of a native payload gives us no new working parameter addresses.
use super::*;
use crate::h90::{Buffer, Program, factory, parse_native};
use std::collections::BTreeSet;

impl Buffer<'_> {
    /// The pedal can count two alignment bytes in the root when B
    /// introduces a new 14-byte effect vtable. Check its exact location,
    /// contents, padding and A layout. No generic padding tolerance.
    pub(in crate::h90) fn aligned_native_root(&self) -> Result<bool> {
        if self.follow(0)? != 16
            || self.read::<4>(16)? != 12_u32.to_le_bytes()
            || !self.has_shape(16, &[12, 22, 4, 8, 12, 16])?
        {
            return Ok(false);
        }
        let a = self.required(16, 2)?;
        let b = self.required(16, 3)?;
        Ok(self.read::<2>(36)? == [0; 2]
            && b == 52
            && self.read::<4>(b)? == 14_u32.to_le_bytes()
            && self.has_shape(b, &[14, 16, 4, 8, 0, 0, 12])?
            && (self.has_shape(a, &[16, 16, 0, 4, 0, 0, 8, 12])?
                || self.has_shape(a, &[16, 12, 0, 4, 0, 0, 0, 8])?
                || self.has_shape(a, &[8, 12, 4, 8])?))
    }
}

/// Object effects use named control vectors. Zero and false are distinct,
/// as are a missing property and a present default-valued property.
#[derive(Clone, PartialEq)]
pub(in crate::h90) struct Object {
    pub name: String,
    pub properties: Vec<(u32, u8, u32)>,
}

#[derive(Clone, PartialEq)]
pub(in crate::h90) struct Assignment {
    pub target: String,
    pub kind: u32,
    pub data: [u8; 32],
}

impl Assignment {
    /// Working records carry the same kind and numeric range as a saved
    /// assignment. The first 16 payload bytes identify an opaque source.
    pub(in crate::h90) fn validate_range(kind: u32, data: &[u8; 32]) -> Result<()> {
        ensure!(kind <= 1, "unknown H90 assignment kind");
        for (i, bytes) in data[16..].as_chunks::<4>().0.iter().enumerate() {
            let v = f32::from_le_bytes(*bytes);
            ensure!(
                v.is_finite() && (kind == 0 || i < 2 || (0.0..=1.0).contains(&v)),
                "invalid H90 assignment range"
            );
        }
        Ok(())
    }
}

#[derive(Clone, PartialEq)]
pub(in crate::h90) struct Effect {
    pub label: String,
    pub code: u32,
    pub properties: Properties,
    pub payload: Option<Vec<u8>>,
    pub objects: Vec<Object>,
    pub assignments: Vec<Assignment>,
}

#[derive(Clone, PartialEq)]
pub(in crate::h90) struct NativeProgram {
    pub name: String,
    pub routing: String,
    pub program: Properties,
    pub targets: [Targets; 2],
    pub effects: [Effect; 2],
}

impl Effect {
    pub fn read(p: &Program, index: usize) -> Result<Self> {
        let side = ['A', 'B'][index];
        let b = Buffer(&p.native);
        let root = b.follow(0)?;
        let meta = b.required(b.required(root, 0)?, 3 + index)?;
        let code = b.uint(meta, 2)?;
        let block = b.required(root, 2 + index)?;
        let label = p.preset_labels[&side].clone();
        ensure!(
            !label.trim().is_empty() && label.len() <= 128 && !label.chars().any(char::is_control),
            "invalid H90 native effect label"
        );
        let properties: Properties = serde_json::from_value(b.property_rows(block, false)?)?;
        ensure!(properties.contains_key(&4), "missing H90 effect tempo mode");
        ensure!(
            if code == 0 {
                b.has_shape(meta, &[18, 24, 4, 8, 0, 12, 16, 0, 20])?
            } else {
                b.has_shape(meta, &[18, 28, 4, 8, 12, 16, 20, 0, 24])?
            },
            "unexpected H90 native effect metadata"
        );
        let payload = factory::algorithm_bytes(&p.native, side)?;
        let has_mapping = b.field(block, 4)?.is_some();
        let mut objects = Vec::new();
        if b.field(block, 5)?.is_some() {
            let layout = if has_mapping {
                [16, 16, 0, 4, 0, 0, 8, 12]
            } else {
                [16, 12, 0, 4, 0, 0, 0, 8]
            };
            ensure!(
                payload.is_none() && b.has_shape(block, &layout)?,
                "unexpected H90 object effect layout"
            );
            let mut names = BTreeSet::new();
            for row in b.tables(block, 5, 256)? {
                let name = b.text(row, 0)?;
                ensure!(
                    b.has_shape(row, &[8, 12, 4, 8])?
                        && !name.is_empty()
                        && !name.chars().any(char::is_control)
                        && names.insert(name.clone()),
                    "ambiguous H90 control object"
                );
                let mut keys = BTreeSet::new();
                let mut values = Vec::new();
                for item in b.tables(row, 1, 3)? {
                    let (id, kind, bits) = b.property_value(item)?;
                    let valid = match (id, kind) {
                        (0, 1) => f32::from_bits(bits).is_finite(),
                        (0, 3) => true,
                        (1, 1) => (0.0..=1.0).contains(&f32::from_bits(bits)),
                        (2, 3) => bits < 32,
                        _ => false,
                    };
                    ensure!(valid && keys.insert(id), "invalid H90 object property");
                    values.push((id, kind, bits));
                }
                ensure!(
                    keys.contains(&0)
                        && (keys.len() == 1
                            || values.iter().any(|&(id, kind, _)| (id, kind) == (0, 1))),
                    "missing or incompatible H90 native object value"
                );
                objects.push(Object {
                    name,
                    properties: values,
                });
            }
        } else if payload.is_some() {
            ensure!(
                if has_mapping {
                    b.has_shape(block, &[14, 16, 4, 8, 0, 0, 12])?
                } else {
                    b.has_shape(block, &[8, 12, 4, 8])?
                },
                "unexpected H90 JSON effect layout"
            );
        } else {
            // The directory reference distinguishes Mute and Thru.
            ensure!(
                code == 0 && b.has_shape(block, &[8, 8, 0, 4])?,
                "unexpected empty H90 effect"
            );
        }
        let mut assignments = Vec::new();
        if has_mapping {
            // Distinct controller sources can share the same object. Keep
            // every record in vector order without guessing their function.
            let mut seen = BTreeSet::new();
            for row in b.tables(block, 4, 128)? {
                let target = b.text(row, 0)?;
                let kind = b.uint(row, 1)?;
                ensure!(
                    !target.is_empty()
                        && !target.chars().any(char::is_control)
                        && match kind {
                            0 => b.has_shape(row, &[10, 40, 4, 0, 8])?,
                            1 => b.has_shape(row, &[10, 44, 4, 8, 12])?,
                            _ => false,
                        },
                    "unknown H90 effect assignment"
                );
                let data: [u8; 32] = b.read(row + if kind == 0 { 8 } else { 12 })?;
                ensure!(
                    seen.insert((target.clone(), kind, data[..16].to_vec())),
                    "ambiguous H90 effect assignment"
                );
                Assignment::validate_range(kind, &data)?;
                assignments.push(Assignment { target, kind, data });
            }
        }
        Ok(Self {
            label,
            code,
            properties,
            payload,
            objects,
            assignments,
        })
    }

    fn write(&self, w: &mut Writer) -> Result<usize> {
        let payload = self.payload.as_ref().map(|data| w.algorithm_json(data));
        let props = w.property_list(&self.properties)?;
        let mut rows = Vec::new();
        for record in &self.assignments {
            let name = w.text(&record.target);
            let mut body = vec![0; 4];
            let fields = if record.kind == 0 {
                [4, 0, 8]
            } else {
                body.extend(record.kind.to_le_bytes());
                [4, 8, 12]
            };
            body.extend(record.data);
            rows.push(w.table(&fields, body, &[(4, name)]));
        }
        let assignments = (!rows.is_empty()).then(|| w.pointers(&rows));
        if let Some(algorithm) = payload {
            return Ok(if let Some(vector) = assignments {
                w.table(
                    &[4, 8, 0, 0, 12],
                    vec![0; 12],
                    &[(4, algorithm), (8, props), (12, vector)],
                )
            } else {
                w.table(&[4, 8], vec![0; 8], &[(4, algorithm), (8, props)])
            });
        }
        if self.objects.is_empty() {
            ensure!(
                self.code == 0 && assignments.is_none(),
                "invalid empty H90 effect"
            );
            return Ok(w.table(&[0, 4], vec![0; 4], &[(4, props)]));
        }
        let mut objects = Vec::new();
        for object in &self.objects {
            let name = w.text(&object.name);
            let properties = object
                .properties
                .iter()
                .map(|&(id, kind, bits)| w.property(id, kind, bits))
                .collect::<Vec<_>>();
            let values = w.pointers(&properties);
            objects.push(w.table(&[4, 8], vec![0; 8], &[(4, name), (8, values)]));
        }
        let controls = w.pointers(&objects);
        Ok(if let Some(vector) = assignments {
            w.table(
                &[0, 4, 0, 0, 8, 12],
                vec![0; 12],
                &[(4, props), (8, vector), (12, controls)],
            )
        } else {
            w.table(
                &[0, 4, 0, 0, 0, 8],
                vec![0; 8],
                &[(4, props), (8, controls)],
            )
        })
    }
}

impl NativeProgram {
    pub(in crate::h90) fn decode(data: &[u8]) -> Result<Self> {
        let p = parse_native(data)?;
        let b = Buffer(data);
        let root = b.follow(0)?;
        let general = b.required(root, 1)?;
        ensure!(
            (b.has_shape(root, &[12, 20, 4, 8, 12, 16])? || b.aligned_native_root()?)
                && b.has_shape(general, &[10, 16, 4, 8, 12])?,
            "unsupported H90 native program layout"
        );
        let routing = b.routing_metadata(b.required(root, 0)?)?.to_owned();
        let program = serde_json::from_value(b.properties(general, true)?)?;
        let targets = [
            serde_json::from_value(b.target_objects(general, 1, false)?)?,
            serde_json::from_value(b.target_objects(general, 2, false)?)?,
        ];
        let effects = [Effect::read(&p, 0)?, Effect::read(&p, 1)?];
        Ok(Self {
            name: p.name,
            routing,
            program,
            targets,
            effects,
        })
    }

    fn encode(&self, ids: &Ids) -> Result<Vec<u8>> {
        let mut w = Writer::default();
        let effects = self.effects.each_ref().map(|s| (s.label.as_str(), s.code));
        let meta = w.program_metadata(&self.name, &self.routing, effects, ids)?;
        let general = w.general(&self.program, &self.targets)?;
        let a = self.effects[0].write(&mut w)?;
        let b = self.effects[1].write(&mut w)?;
        // A new 14-byte B vtable can leave the buffer two bytes off a
        // word boundary. Keep that padding outside the standard 20-byte
        // root table used by the strict saved-program reader.
        w.pad(0);
        finish(w, meta, general, a, b)
    }

    pub fn build_with(&self, ids: &Ids) -> Result<Vec<u8>> {
        let data = self.encode(ids)?;
        self.verify(&data, ids)?;
        Ok(data)
    }

    pub fn verify(&self, data: &[u8], ids: &Ids) -> Result<()> {
        ensure!(
            &Ids::read(data)?.0 == ids && Self::decode(data)? == *self && self.encode(ids)? == data,
            "H90 native program differs from its requested settings or encoding"
        );
        Ok(())
    }

    pub fn verify_readback(&self, data: &[u8], ids: &Ids) -> Result<()> {
        if !Buffer(data).aligned_native_root()? {
            return self.verify(data, ids);
        }
        // Only this width differs. Reconstruct the entire expected file
        // with the observed identities, keeping the readback untouched.
        let mut expected = self.encode(ids)?;
        expected[6..8].copy_from_slice(&22_u16.to_le_bytes());
        ensure!(
            &Ids::read(data)?.0 == ids && Self::decode(data)? == *self && expected == data,
            "H90 native program differs from its requested settings or encoding"
        );
        Ok(())
    }

    pub fn offline(&self) -> Result<Vec<u8>> {
        let fingerprint = digest(&self.encode(&offline_ids("native"))?);
        self.build_with(&offline_ids(&fingerprint))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::h90::source::tests::{effects, program};

    #[test]
    fn named_working_knobs_keep_subdivision_separate_from_display() -> Result<()> {
        use crate::h90::{
            comparison::{self, Comparison},
            parse_native, sysex,
        };
        let raw = program(false, None);
        let native = NativeProgram::decode(&raw)?;
        let ids = Ids::read(&raw)?.0;
        let read = |group: u8, mode: Option<u32>, position: f32, display: bool| {
            let mut w = Writer::default();
            let labels = native
                .effects
                .each_ref()
                .map(|s| (s.label.as_str(), s.code));
            let meta = w.program_metadata(&native.name, &native.routing, labels, &ids)?;
            let text = |w: &mut Writer, key: i32, text: &str| {
                let s = w.text(text);
                let v = w.table(&[4], vec![0; 4], &[(4, s)]);
                let mut body = vec![0; 12];
                body[3] = 2;
                body[4..8].copy_from_slice(&key.to_le_bytes());
                w.table(&[8, 7, 12], body, &[(12, v)])
            };
            let mut props = vec![
                text(&mut w, -65526, "delay-obj"),
                text(&mut w, -65531, "delay"),
                w.property(0, 1, 0.125_f32.to_bits()),
                w.property(1, 1, position.to_bits()),
            ];
            if let Some(mode) = mode {
                props.push(w.property(2, 3, mode));
                props.push(w.property(4, 3, 0));
            }
            if display {
                props.push(text(&mut w, if mode.is_some() { 3 } else { 2 }, "125 ms"));
            }
            let vector = w.pointers(&props);
            let row = w.table(
                &[0, 7, 0, 8],
                vec![0, 0, 0, group, 0, 0, 0, 0],
                &[(8, vector)],
            );
            let controls = w.pointers(&[row]);
            let program = w.table(&[4, 8], vec![0; 8], &[(4, meta), (8, controls)]);
            let envelope = w.table(&[4], vec![0; 4], &[(4, program)]);
            let root = w.table(&[7, 8], vec![0, 0, 0, 0x15, 0, 0, 0, 0], &[(8, envelope)]);
            w.push(&((w.reversed.len() + 4 - root) as u32).to_le_bytes());
            w.reversed.reverse();
            sysex::inspect(&sysex::wire::frame_body(1, 0x15, w.reversed))
        };
        let work = read(6, Some(10), 0.5, true)?.working.unwrap();
        assert_eq!(
            work.tables.object_modes[&[0, 6, 0]],
            BTreeMap::from([(1, 0.5_f32.to_bits()), (2, 10), (4, 0)])
        );
        assert_eq!(work.controls[0].display.as_deref(), Some("125 ms"));
        assert_eq!(work.controls[0].value, serde_json::json!(0.125));
        let position_only = read(6, None, 0.5, true)?;
        let control = position_only.working.as_ref().unwrap();
        assert_eq!(
            control.tables.object_modes[&[0, 6, 0]],
            BTreeMap::from([(1, 0.5_f32.to_bits())])
        );
        assert_eq!(control.controls[0].display.as_deref(), Some("125 ms"));
        let saved = parse_native(&raw)?;
        assert!(matches!(
            comparison::from_inputs(Some(&saved), Some(&position_only)),
            Some(Comparison::Unavailable {
                reason: "object_control_modes"
            })
        ));
        assert!(read(4, Some(10), 0.5, true).is_err());
        assert!(read(6, Some(32), 0.5, true).is_err());
        assert!(read(6, Some(10), -0.5, true).is_err());
        assert!(read(6, None, 1.01, true).is_err());
        assert!(read(6, Some(0), 0.5, false).is_err());
        Ok(())
    }

    #[test]
    fn object_effects_keep_all_properties_and_multiple_controllers_per_target() -> Result<()> {
        let mut native = NativeProgram::decode(&effects(true))?;
        let ids = offline_ids("object effect");
        let source = |n| {
            let mut data = [0; 32];
            data[4] = n;
            data[28..32].copy_from_slice(&(-7.5_f32).to_le_bytes());
            Assignment {
                target: "amount-obj".into(),
                kind: 0,
                data,
            }
        };
        let first = &mut native.effects[0];
        first.code = 0;
        first.payload = None;
        first.properties.retain(|&id, _| id == 4);
        first.objects.push(Object {
            name: "amount-obj".into(),
            properties: vec![(0, 1, (-1.125f32).to_bits()), (2, 3, 0), (1, 1, 0)],
        });
        first.assignments = vec![source(1), source(2)];
        let mut second = first.clone();
        let mixed = native.build_with(&ids)?;
        let b = Buffer(&mixed);
        assert!(b.has_shape(b.follow(0)?, &[12, 20, 4, 8, 12, 16])?);
        let mut aligned = mixed.clone();
        aligned[6..8].copy_from_slice(&22_u16.to_le_bytes());
        let extract = |data: &[u8]| {
            crate::h90::sysex::extract_saved(&super::super::factory_tests::saved(data))
        };
        assert_eq!(extract(&aligned)?, aligned);
        assert!(native.verify(&aligned, &ids).is_err());
        native.verify_readback(&aligned, &ids)?;
        let mut bad = aligned.clone();
        bad[36] ^= 1;
        assert!(extract(&bad).is_err());
        assert!(native.verify_readback(&bad, &ids).is_err());
        let mut bad = aligned.clone();
        bad[6] = 24;
        assert!(extract(&bad).is_err());
        assert!(native.verify_readback(&bad, &ids).is_err());
        let mut bad = aligned;
        bad.push(0);
        assert!(native.verify_readback(&bad, &ids).is_err());
        let mut bad = effects(true);
        bad[6] = 22;
        assert!(extract(&bad).is_err());
        second.assignments.clear();
        second.code = 72;
        native.effects[1] = second;
        let raw = native.build_with(&ids)?;
        assert!(NativeProgram::decode(&raw)? == native);
        assert!(Definition::read(&raw).is_err());
        let mut changed = native.clone();
        changed.effects[0].assignments.reverse();
        assert!(changed.verify(&raw, &ids).is_err());
        let mut bad = native.clone();
        bad.effects[0].assignments.push(source(1));
        assert!(bad.build_with(&ids).is_err());
        for (index, invalid) in [
            (0, (0, 1, f32::INFINITY.to_bits())),
            (0, (0, 3, 1)),
            (1, (2, 3, 32)),
            (2, (1, 1, 1.1_f32.to_bits())),
            (2, (1, 1, (-0.1_f32).to_bits())),
        ] {
            let mut bad = native.clone();
            bad.effects[1].objects[0].properties[index] = invalid;
            assert!(bad.build_with(&ids).is_err());
        }
        let mut bad = native.clone();
        bad.effects[1].objects[0].properties.push((2, 3, 1));
        assert!(bad.build_with(&ids).is_err());
        let mut bad = native.clone();
        bad.effects[1]
            .objects
            .push(native.effects[1].objects[0].clone());
        assert!(bad.build_with(&ids).is_err());
        Ok(())
    }

    #[test]
    fn reference_codec_checks_the_full_envelope_and_preserves_assignment_bytes() -> Result<()> {
        for bytes in [program(false, Some(0)), program(true, None), effects(true)] {
            let ids = Ids::read(&bytes)?.0;
            let native = NativeProgram::decode(&bytes)?;
            assert_eq!(native.build_with(&ids)?, bytes);
            let mut corrupted = bytes.clone();
            let b = Buffer(&bytes);
            let side = b.required(b.follow(0)?, 2)?;
            let first = b.tables(side, 4, 64)?[0];
            corrupted[first + 40..first + 44].copy_from_slice(&0.45_f32.to_le_bytes());
            assert!(native.verify(&corrupted, &ids).is_err());
            let mut extra = bytes;
            extra.extend([0; 4]);
            assert!(native.verify(&extra, &ids).is_err());
        }
        Ok(())
    }
}
