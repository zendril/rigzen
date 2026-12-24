//! Exact values retained in a pinned, private saved definition. Reopening
//! one lets us compare a saved file. Only the live save path can import
//! it, after checking the measured pair and the whole working transition.
use super::*;
use crate::h90::{
    comparison::native_controls,
    profile::{LIVE, ProbeKind},
};

/// The original stored scalar and, only when independently present in
/// the file, its typed normalized position. No inferred scale.
pub(in crate::h90) struct Field {
    pub key: &'static str,
    pub value: f32,
    pub position: Option<f32>,
}

fn exact(n: f64) -> Option<f32> {
    let value = n as f32;
    (n.is_finite() && f64::from(value).to_bits() == n.to_bits()).then_some(value)
}

impl Effect {
    pub(in crate::h90) fn measured_field(
        &self,
        name: &str,
        side: char,
        label: &str,
        profile: &DeviceProfile,
    ) -> Option<Field> {
        field(
            self,
            name,
            side,
            label,
            profile.control_groups(name).unwrap_or_default(),
        )
    }
}

fn field(
    effect: &Effect,
    name: &str,
    side: char,
    label: &str,
    groups: &[ControlGroup],
) -> Option<Field> {
    let mut rules = LIVE
        .positions
        .iter()
        .filter(|p| p.algorithm == name && p.label == label);
    let rule = rules.next()?;
    let key = rule.measured_key()?;
    if rules.next().is_some() || rule.replay_only || rule.display_input || tempo_mode(effect)? {
        return None;
    }
    let (value, position) = match rule.probe {
        ProbeKind::Legacy => {
            let fields = Buffer::algorithm(effect.payload.as_deref()?).ok()?;
            let objects = effect.position_fields(name, side, &fields)?;
            let (object, false) = native_controls::legacy_field(name, rule.index, key)? else {
                return None;
            };
            if objects.get(key)? != &object || effect.assignments.iter().any(|a| a.target == object)
            {
                return None;
            }
            let scalar = fields[key].as_f64()?;
            // Grid trials require exact decimals on both ends. Existing
            // non-grid trials can retain a more precise original token.
            let value = if rule.grid_trial.is_some() {
                exact(scalar)?
            } else {
                scalar as f32
            };
            (value, None)
        }
        ProbeKind::Object | ProbeKind::Time => {
            let Profile::Objects { codes, .. } = PROFILES.get(name)? else {
                return None;
            };
            let directory = groups.iter().flat_map(|g| &g.objects);
            if !codes.contains(&effect.code)
                || !native_controls::object_float(name, effect, rule.index, key)
                || rule.object_grid.as_ref().is_some_and(|grid| {
                    grid.side != side || native_controls::portable_objects(name, effect).is_err()
                })
                || directory.clone().filter(|k| k.as_str() == key).count() != 1
                || effect.assignments.iter().any(|a| {
                    a.target == key
                        || a.target == "alg-tempo-mode-obj"
                        || !directory.clone().any(|k| *k == a.target)
                            && !matches!(
                                a.target.as_str(),
                                "alg-in-gain-obj" | "alg-out-gain-obj" | "alg-hotknob-obj"
                            )
                })
            {
                return None;
            }
            let mut objects = effect.objects.iter().filter(|o| o.name == key);
            let properties = objects.next()?.properties.as_slice();
            if objects.next().is_some() {
                return None;
            }
            match (rule.probe, properties) {
                (ProbeKind::Object, &[(0, 1, v), (1, 1, p)])
                    if (0.0..=1.0).contains(&f32::from_bits(p)) =>
                {
                    (f32::from_bits(v), Some(f32::from_bits(p)))
                }
                (ProbeKind::Time, &[(0, 1, v), (2, 3, dormant)])
                    if dormant == rule.dormant_subdivision.unwrap_or(0) =>
                {
                    (f32::from_bits(v), None)
                }
                _ => return None,
            }
        }
    };
    if let Some(grid) = &rule.object_grid {
        let first = value.to_bits() == 0 && position?.to_bits() == 0;
        let second = value == 1. && position? == 1. / f32::from(grid.ticks);
        if !first && !second {
            return None;
        }
    }
    (value.is_finite() && rule.bounds.is_none_or(|[a, b]| (a..=b).contains(&value))).then_some(
        Field {
            key,
            value,
            position,
        },
    )
}

impl Field {
    fn encode(&self, effect: &mut Effect, value: f64, position: Option<f64>) -> Result<()> {
        let value = exact(value).context("inexact measured H90 scalar")?;
        ensure!(value != self.value, "missing measured H90 scalar change");
        let encoding = match (self.position, position) {
            (Some(prior), Some(next)) => {
                let next = exact(next).context("inexact measured H90 position")?;
                ensure!(
                    (0.0..=1.0).contains(&next) && next != prior,
                    "invalid measured H90 position"
                );
                Encoding::Positioned([(self.value, prior), (value, next)])
            }
            (None, None) if effect.payload.is_some() => Encoding::Decimal,
            (None, None) => Encoding::Object,
            _ => bail!("unexpected measured H90 position layout"),
        };
        let control = Control {
            key: self.key,
            original: self.value,
            encoding,
            range: Range::Points([self.value, value], "raw"),
            tempo_sync: false,
            requires: None,
        };
        control.apply(effect, value)
    }
}

pub(super) fn apply(
    effect: &mut Effect,
    side: char,
    name: &str,
    label: &str,
    profile: &DeviceProfile,
    value: f64,
    position: Option<f64>,
) -> Result<()> {
    let prior = effect
        .measured_field(name, side, label, profile)
        .context("unverified measured H90 field")?;
    prior.encode(effect, value, position)?;
    let saved = effect
        .measured_field(name, side, label, profile)
        .context("changed measured H90 layout")?;
    ensure!(
        saved.key == prior.key
            && f64::from(saved.value).to_bits() == value.to_bits()
            && saved.position.map(|p| f64::from(p).to_bits()) == position.map(f64::to_bits),
        "measured H90 field changed on readback"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::tests::{effect, readback};
    use super::*;

    #[test]
    fn isolated_grid_fields_require_the_exact_pinned_layout_and_no_companions() -> Result<()> {
        use super::super::super::tests::samples;
        let mut checked = 0;
        for rule in &LIVE.positions {
            let Some(grid) = &rule.grid_trial else {
                continue;
            };
            let name = rule.algorithm;
            let side = if name == "HarPeggiator" { 'B' } else { 'A' };
            let mut original = Effect::synthetic_legacy(name)?;
            let key = grid.key;
            replace_number(original.payload.as_mut().unwrap(), key, json!(0.))?;
            let bind = |e: &Effect| field(e, name, side, rule.label, &[]);
            if rule.grid_save.is_none() {
                assert!(bind(&original).is_none());
                continue;
            }
            let (mut library, _) = samples()?;
            let pin = Pin {
                program: 1,
                side,
                sha256: "c".repeat(64),
            };
            let mut source = json!({"format":"rigzen.h90.draft","version":1,
                "name":"Synthetic","routing":"parallel","a":{"algorithm":"Room","reference":3}});
            let bank = if side == 'A' { "a" } else { "b" };
            source[bank] = json!({"algorithm":name,"reference":pin,
                "controls":{(rule.label):{"measured":1.}}});
            library.examples.insert(
                name.into(),
                vec![Example {
                    reference: pin,
                    effect: original.clone(),
                }],
            );
            let bytes = serde_json::to_vec(&source)?;
            let draft = library.compile(&bytes, None)?;
            assert!(draft.guarded_position);
            assert_eq!(draft.report["device_write_allowed"], false);
            let mut after = readback(draft.program.effects[usize::from(side == 'B')].clone())?;
            let mut expected = original.clone();
            replace_number(expected.payload.as_mut().unwrap(), key, json!(1.))?;
            assert!(after == expected);
            bind(&after).unwrap().encode(&mut after, 0., None)?;
            assert!(readback(after)? == original);
            assert!(library.compile(&bytes, Some(&[])).is_err());
            for invalid in [
                json!(1.),
                json!({"measured":1.00000001}),
                json!({"measured":1.,"position":0.25}),
            ] {
                let mut bad = source.clone();
                bad[bank]["controls"][rule.label] = invalid;
                assert!(library.compile(&serde_json::to_vec(&bad)?, None).is_err());
            }
            for (field, value) in [
                (
                    format!("{}_hot_switch", key.trim_end_matches('_')),
                    json!(0.25),
                ),
                ("tsyn".into(), json!(!grid.payload_sync)),
                (key.into(), json!(1.000000001)),
                (key.into(), json!(1)),
            ] {
                let mut malformed = original.clone();
                let raw = malformed.payload.as_mut().unwrap();
                let mut fields = Buffer::algorithm(raw)?;
                fields.insert(field, value);
                *raw = serde_json::to_vec(&fields)?;
                assert!(bind(&malformed).is_none());
            }
            let mut bad = original.clone();
            bad.assignments.pop();
            assert!(bind(&bad).is_none());
            original.properties.get_mut(&4).unwrap().scalar = PropertyValue::Integer(1);
            assert!(bind(&original).is_none());
            checked += 1;
        }
        assert_eq!(checked, 10);
        Ok(())
    }

    #[test]
    fn named_grid_retains_both_typed_fields_and_the_complete_object_directory() -> Result<()> {
        use crate::h90::comparison::native_controls::{Kind, Profiles};
        let layout: Profiles = crate::h90::profile::active("native_profiles");
        let name = "Quadravox+";
        let rule = LIVE.position_rule(name, 14, "Division").unwrap();
        let key = rule.grid_save.unwrap();
        let mut start = effect(0)?;
        for row in &layout.effects[name].controls {
            let kind = if row.kind == Kind::Float { 1 } else { 3 };
            let mut properties = vec![(0, kind, 0)];
            if row.object == key {
                properties.push((1, 1, 0));
            }
            start.objects.push(Object {
                name: row.object.clone(),
                properties,
            });
        }
        let groups = [ControlGroup {
            name: "Synthetic".into(),
            objects: start.objects.iter().map(|o| o.name.clone()).collect(),
        }];
        let bind = |e: &Effect| field(e, name, 'A', rule.label, &groups);
        let prior = bind(&start).unwrap();
        let next = 1. / 35f32;
        let mut updated = start.clone();
        prior.encode(&mut updated, 1., Some(f64::from(next)))?;
        let mut decoded = readback(updated)?;
        let after = bind(&decoded).unwrap();
        assert_eq!((after.value, after.position), (1., Some(next)));
        for fault in 0..6 {
            let mut bad = decoded.clone();
            match fault {
                0 => bad.objects[14].properties[1].2 = next.next_up().to_bits(),
                1 => bad.objects[14].properties[0].2 = 2f32.to_bits(),
                2 => bad.objects[14].properties[1].1 = 3,
                3 => bad.objects[14].properties.push((2, 3, 0)),
                4 => {
                    bad.objects.pop();
                }
                _ => bad.assignments.push(Record {
                    target: key.into(),
                    kind: 0,
                    data: [0; 32],
                }),
            }
            assert!(bind(&bad).is_none());
        }
        assert!(field(&start, name, 'B', rule.label, &groups).is_none());
        after.encode(&mut decoded, 0., Some(0.))?;
        assert!(readback(decoded)? == start);
        Ok(())
    }

    #[test]
    fn scalar_and_saved_position_have_to_move_together() -> Result<()> {
        for i in 1..=4 {
            let name = "Head Space";
            let label = format!("Head {i} Div");
            let key = format!("Head{i}Div-obj");
            let mut start = effect(6513409)?;
            start.objects.push(Object {
                name: key.clone(),
                properties: vec![(0, 1, 5f32.to_bits()), (1, 1, 0.375f32.to_bits())],
            });
            let groups = [ControlGroup {
                name: "Synthetic".into(),
                objects: vec![key.clone()],
            }];
            let binding = |e: &Effect| field(e, name, 'B', &label, &groups);
            let prior = binding(&start).unwrap();
            let mut edited = start.clone();
            prior.encode(&mut edited, 3., Some(0.25))?;
            let decoded = readback(edited)?;
            let after = binding(&decoded).unwrap();
            assert_eq!((after.value, after.position), (3., Some(0.25)));
            let mut restored = decoded;
            after.encode(&mut restored, 5., Some(0.375))?;
            assert!(readback(restored)? == start);
            for (value, pos) in [
                (3., None),
                (3., Some(0.375)),
                (3., Some(-0.01)),
                (3., Some(0.250000001)),
                (3.000000001, Some(0.25)),
                (5., Some(0.25)),
            ] {
                assert!(prior.encode(&mut start.clone(), value, pos).is_err());
            }
            assert!(field(&start, name, 'B', &label, &[]).is_none());
            let mut bad = start.clone();
            bad.objects[0].properties.reverse();
            assert!(binding(&bad).is_none());
            let mut bad = start.clone();
            bad.objects[0].properties[1].1 = 3;
            assert!(binding(&bad).is_none());
            let mut bad = start.clone();
            bad.objects.push(start.objects[0].clone());
            assert!(binding(&bad).is_none());
            for target in [key.as_str(), "unknown", "alg-tempo-mode-obj"] {
                let mut bad = start.clone();
                bad.assignments.push(Record {
                    target: target.into(),
                    kind: 0,
                    data: [0; 32],
                });
                assert!(binding(&bad).is_none());
            }
        }
        Ok(())
    }

    #[test]
    fn measured_pitch_mix_pins_both_properties_and_reverses_exactly() -> Result<()> {
        let key = "PitchMix-obj";
        let groups = [ControlGroup {
            name: "Synthetic".into(),
            objects: vec![key.into()],
        }];
        let bind = |e: &Effect| field(e, "Quadravox+", 'A', "Pitch Mix", &groups);
        let mut original = effect(0)?;
        original.objects.push(Object {
            name: key.into(),
            properties: vec![(0, 1, 40f32.to_bits()), (1, 1, 0.25f32.to_bits())],
        });
        let start = bind(&original).unwrap();
        let mut changed = original.clone();
        assert!(start.encode(&mut changed.clone(), 45., None).is_err());
        start.encode(&mut changed, 45., Some(0.5))?;
        let mut decoded = readback(changed)?;
        assert_eq!(
            decoded.objects[0].properties,
            [(0, 1, 45f32.to_bits()), (1, 1, 0.5f32.to_bits())]
        );
        bind(&decoded)
            .unwrap()
            .encode(&mut decoded, 40., Some(0.25))?;
        assert!(readback(decoded)? == original);
        for bad in [(2, 3, 19), (1, 1, 2f32.to_bits()), (1, 3, 0)] {
            let mut wrong = original.clone();
            wrong.objects[0].properties[1] = bad;
            assert!(bind(&wrong).is_none());
        }
        assert!(field(&original, "Quadravox+", 'A', "Delay", &groups).is_none());
        Ok(())
    }

    #[test]
    fn scoped_timing_fields_encode_only_the_scalar_with_the_unchanged_typed_subdivision()
    -> Result<()> {
        for rule in &LIVE.positions {
            let Some(sub) = rule.dormant_subdivision else {
                continue;
            };
            let key = rule.guarded_save.unwrap();
            let groups = [ControlGroup {
                name: "Synthetic".into(),
                objects: vec![key.into()],
            }];
            let mut start = effect(if rule.algorithm == "Sticky Tape" {
                6513409
            } else {
                0
            })?;
            start.objects.push(Object {
                name: key.into(),
                properties: vec![(0, 1, 3f32.to_bits()), (2, 3, sub)],
            });
            let bind = |e: &Effect| field(e, rule.algorithm, 'A', rule.label, &groups);
            let prior = bind(&start).unwrap();
            let mut edited = start.clone();
            prior.encode(&mut edited, 2.75, None)?;
            let decoded = readback(edited)?;
            assert_eq!(
                decoded.objects[0].properties,
                [(0, 1, 2.75f32.to_bits()), (2, 3, sub)]
            );
            assert_eq!(bind(&decoded).unwrap().value, 2.75);
            for wrong in [(2, 3, 0), (2, 3, sub + 1), (2, 1, sub), (1, 3, sub)] {
                let mut malformed = start.clone();
                malformed.objects[0].properties[1] = wrong;
                assert!(bind(&malformed).is_none());
            }
            let mut synced = start.clone();
            synced.properties.get_mut(&4).unwrap().scalar = PropertyValue::Integer(1);
            assert!(bind(&synced).is_none());
        }
        Ok(())
    }

    #[test]
    fn measured_time_requires_the_zero_subdivision_and_preserves_it() -> Result<()> {
        let key = "LFORate-obj";
        let groups = [ControlGroup {
            name: "Synthetic".into(),
            objects: vec![key.into()],
        }];
        let binding = |e: &Effect| field(e, "Instant Flanger", 'B', "LFO Rate", &groups);
        let mut start = effect(0)?;
        start.objects.push(Object {
            name: key.into(),
            properties: vec![(0, 1, 3f32.to_bits()), (2, 3, 0)],
        });
        let prior = binding(&start).unwrap();
        let mut changed = start.clone();
        prior.encode(&mut changed, 2.75, None)?;
        assert_eq!(
            readback(changed)?.objects[0].properties,
            [(0, 1, 2.75f32.to_bits()), (2, 3, 0)]
        );
        assert!(prior.encode(&mut start.clone(), 2.75, Some(0.25)).is_err());
        for link in [
            vec![],
            vec![(1, 1, 0)],
            vec![(2, 3, 1)],
            vec![(2, 3, 0), (2, 3, 0)],
        ] {
            let mut bad = start.clone();
            bad.objects[0].properties.truncate(1);
            bad.objects[0].properties.extend(link);
            assert!(binding(&bad).is_none());
        }
        let mut sync = start.clone();
        sync.properties.get_mut(&4).unwrap().scalar = PropertyValue::Integer(1);
        assert!(binding(&sync).is_none());
        assert!(field(&start, "PolySynth", 'A', "LFO Rate", &groups).is_none());
        Ok(())
    }
}
