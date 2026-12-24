//! Remove an identified controller group from a pinned object without
//! assuming that its value, position or subdivision can be edited.
use super::*;
use crate::h90::comparison::native_controls::{self, Kind as NativeKind, Layout};

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Link {
    None,
    Position,
    Subdivision,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Bound {
    index: usize,
    pub(super) object: &'static str,
    side: char,
    inputs: Vec<u8>,
    normalized: bool,
    link: Link,
}

impl Bound {
    pub(super) fn validate(&self, layout: &Layout, name: &str, label: &str) -> Result<()> {
        ensure!(
            matches!(self.side, 'A' | 'B')
                && !self.inputs.is_empty()
                && self.inputs.iter().all(|id| *id <= 5)
                && self.inputs.iter().collect::<BTreeSet<_>>().len() == self.inputs.len()
                && layout
                    .controls
                    .get(self.index)
                    .is_some_and(|row| row.object == self.object
                        && row.saved.as_deref() == Some(self.object)
                        && (matches!(self.link, Link::None) || row.kind == NativeKind::Float)),
            "invalid H90 mapped object {name}.{label}"
        );
        Ok(())
    }

    fn matches(&self, effect: &Effect) -> bool {
        let Some(object) = effect.objects.iter().find(|o| o.name == self.object) else {
            return false;
        };
        // The ordinary decoder also validates every property type and
        // range. Require the profiled links in full, even at their defaults.
        let linked = match self.link {
            Link::None => object.properties.len() == 1,
            Link::Position => {
                object.properties.len() == 2
                    && object
                        .properties
                        .iter()
                        .any(|&(id, kind, _)| (id, kind) == (1, 1))
            }
            Link::Subdivision => {
                object.properties.len() == 2
                    && object
                        .properties
                        .iter()
                        .any(|&(id, kind, _)| (id, kind) == (2, 3))
            }
        };
        let mut remaining = self.inputs.iter().copied().collect::<BTreeSet<_>>();
        linked
            && effect
                .assignments
                .iter()
                .filter(|r| r.target == self.object)
                .all(|record| {
                    record.kind == u32::from(self.normalized)
                        && Record::validate_range(record.kind, &record.data).is_ok()
                        && native_edit::local_controller(record)
                            .is_some_and(|id| remaining.remove(&id))
                })
            && remaining.is_empty()
    }
}

pub(super) fn bindings(
    effect: &Effect,
    name: &str,
    side: char,
    profile: &DeviceProfile,
) -> BTreeMap<&'static str, (&'static str, Option<Value>)> {
    let mut known: BTreeMap<_, _> = native_edit::mapped_objects(name, effect, profile)
        .into_iter()
        .map(|(label, (key, domain))| (label, (key, Some(domain))))
        .collect();
    if effect.payload.is_some()
        || effect.assignments.is_empty()
        || native_controls::portable_objects(name, effect).is_err()
    {
        return known;
    }
    for &(algorithm, label, ref rule) in RULES.iter() {
        let Rule::Object(bound) = rule else {
            continue;
        };
        if algorithm == name
            && side == bound.side
            && bound.matches(effect)
            && !known.values().any(|(key, _)| *key == bound.object)
            && profile.control_groups(name).is_none_or(|groups| {
                groups
                    .iter()
                    .any(|g| g.objects.iter().any(|key| key == bound.object))
            })
        {
            known.entry(label).or_insert((bound.object, None));
        }
    }
    known
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::h90::builder::Object;

    fn controller(target: &str, id: u8, normalized: bool) -> Record {
        let mut data = [0; 32];
        data[2] = 3;
        data[4] = id;
        data[8..12].fill(255);
        data[13] = if id < 3 { 2 } else { 5 };
        data[20..24].copy_from_slice(&1_f32.to_le_bytes());
        data[24..28].copy_from_slice(&0.875_f32.to_le_bytes());
        data[28..].copy_from_slice(&0.125_f32.to_le_bytes());
        Record {
            target: target.into(),
            kind: u32::from(normalized),
            data,
        }
    }

    #[test]
    fn remove_only_complete_object_groups_without_touching_positions_or_other_records() -> Result<()>
    {
        let profiles: Value =
            serde_json::from_str(include_str!("../comparison/native_controls/profiles.json"))?;
        let (mut lib, _) = super::super::super::tests::samples()?;
        let mut checks = AssignmentChecks::default();
        let mut count = 0;
        for &(name, label, ref rule) in RULES.iter() {
            let Rule::Object(binding) = rule else {
                continue;
            };
            count += 1;
            let layout = &profiles["effects"][name];
            let mut objects = vec![];
            for row in layout["controls"].as_array().unwrap() {
                let key = row["saved"].as_str().unwrap();
                let mut properties = vec![if row["kind"] == "integer" {
                    (0, 3, 1)
                } else {
                    (0, 1, 1.25_f32.to_bits())
                }];
                if key == binding.object {
                    match binding.link {
                        Link::Position => properties.push((1, 1, 0.375_f32.to_bits())),
                        Link::Subdivision => properties.push((2, 3, 8)),
                        Link::None => (),
                    }
                }
                objects.push(Object {
                    name: key.into(),
                    properties,
                });
            }
            let mut effect = lib.examples["Room"][0].effect.clone();
            effect.code = serde_json::from_value(layout["code"].clone())?;
            effect.payload = None;
            effect.objects = objects;
            effect.assignments = binding
                .inputs
                .iter()
                .map(|&id| controller(binding.object, id, binding.normalized))
                .collect();
            effect
                .assignments
                .push(controller("alg-hotknob-obj", 2, false));
            let side = binding.side;
            let wrong_side = if side == 'A' { 'B' } else { 'A' };
            let found = |effect: &Effect, side| {
                bindings(effect, name, side, &lib.profile).contains_key(label)
            };
            assert!(found(&effect, side), "{name}.{label}");
            assert!(!found(&effect, wrong_side));
            for fault in 0..7 {
                let mut bad = effect.clone();
                match fault {
                    0 => {
                        bad.assignments.remove(0);
                    }
                    1 => bad.assignments[0].data[4] = 6,
                    2 => bad.assignments[0].kind ^= 1,
                    3 => bad.assignments[0].data[8] ^= 1,
                    4 => bad.code += 1,
                    5 => {
                        bad.objects.pop();
                    }
                    _ => {
                        let obj = bad
                            .objects
                            .iter_mut()
                            .find(|o| o.name == binding.object)
                            .unwrap();
                        if obj.properties.len() == 1 {
                            obj.properties.push((1, 1, 0))
                        } else {
                            obj.properties.pop();
                        }
                    }
                }
                assert!(!found(&bad, side), "{name}.{label} {fault}");
            }
            let reference = Pin {
                program: 9,
                side,
                sha256: "0".repeat(64),
            };
            lib.examples.insert(
                name.into(),
                vec![Example {
                    reference,
                    effect: effect.clone(),
                }],
            );
            let base = native_edit::example_draft(&lib, name, &lib.examples[name][0])?;
            let (action, wrong) = if binding.inputs.len() == 1 {
                (json!({"remove":true}), json!({"remove_all":true}))
            } else {
                (json!({"remove_all":true}), json!({"remove":true}))
            };
            let changed = checks.exercise(&lib, &base, side, label, action.clone(), None)?;
            let mut expected = base.program.clone();
            expected.effects[usize::from(side == 'B')]
                .assignments
                .retain(|r| r.target != binding.object);
            assert!(changed.program == expected);
            assert!(
                checks
                    .exercise(&lib, &base, side, label, wrong, None)
                    .is_err()
            );
            assert!(
                checks
                    .exercise(&lib, &base, side, label, action, Some(&json!(1)))
                    .is_err()
            );
            lib.examples.remove(name);
        }
        assert_eq!(count, 18);
        assert_eq!(checks.exact_restorations, count);
        Ok(())
    }
}
