//! Saved integer selectors that require a reversible working exercise.
//! Unlisted in the ordinary library editor. A pinned definition can be
//! reopened for exact comparison, but cannot authorize a library import.
use super::*;
use crate::h90::{comparison, profile::LIVE};

fn single(mut rows: impl Iterator<Item = (u32, &'static str)>) -> Option<(u32, &'static str)> {
    let row = rows.next()?;
    rows.next().is_none().then_some(row)
}

fn selector(name: &str) -> Option<(u32, &'static str)> {
    single(
        LIVE.menus
            .iter()
            .filter(|m| m.algorithm == name && m.exercise_only)
            .map(|m| (m.index, m.label)),
    )
}

pub(in crate::h90::source::tone::native) fn requested(bank: &Bank) -> Option<&'static str> {
    let (_, label) = selector(&bank.algorithm)?;
    bank.controls.contains_key(label).then_some(label)
}

pub(super) fn binding(
    name: &str,
    label: &str,
    effect: &Effect,
    groups: &[ControlGroup],
) -> Option<Control> {
    let (index, expected) = selector(name)?;
    let key = comparison::native_controls::guarded_object(name, effect, index)?;
    let choices = comparison::menu(name, index, key, label)?;
    let Profile::Objects {
        codes,
        tempo_independent,
        ..
    } = PROFILES.get(name)?
    else {
        return None;
    };
    let tempo_sync = tempo_mode(effect)?;
    let directory = groups.iter().flat_map(|g| &g.objects);
    if label != expected
        || choices.split(',').count() != 2
        || !codes.contains(&effect.code)
        || tempo_sync && !tempo_independent.contains(label)
        || directory.filter(|k| *k == key).count() != 1
        || effect
            .assignments
            .iter()
            .any(|a| a.target == key || a.target == "alg-tempo-mode-obj")
    {
        return None;
    }
    let mut objects = effect.objects.iter().filter(|o| o.name == key);
    let &[(0, 3, ordinal @ (0 | 1))] = objects.next()?.properties.as_slice() else {
        return None;
    };
    objects.next().is_none().then_some(Control {
        key,
        range: Range::Menu(choices),
        original: ordinal as f32,
        encoding: Encoding::ObjectInteger,
        tempo_sync,
        requires: None,
    })
}

impl Effect {
    pub(in crate::h90) fn guarded_draft_label(
        &self,
        name: &str,
        key: &str,
        label: &str,
        profile: &DeviceProfile,
    ) -> Option<&'static str> {
        let control = binding(name, label, self, profile.control_groups(name)?)?;
        (control.key == key).then_some(selector(name)?.1)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{effect, readback};
    use super::*;

    #[test]
    fn refuse_missing_or_ambiguous_selectors() {
        assert!(single([].into_iter()).is_none());
        assert!(single([(0, "first"), (1, "second")].into_iter()).is_none());
        assert!(selector("Stutter").is_none());
    }

    #[test]
    fn only_the_registered_direct_integer_and_its_inverse_round_trip() -> Result<()> {
        for (name, key) in [
            ("Aggravate", "PUMPSOURCE-obj"),
            ("PolyFlex", "AutoEngage:1-obj"),
            ("GrainMod", "RETRIG_SRC-obj"),
        ] {
            let (_, label) = selector(name).unwrap();
            let group = ControlGroup {
                name: "Synthetic".into(),
                objects: vec![key.into()],
            };
            let groups = std::slice::from_ref(&group);
            let mut original = effect(0)?;
            original.objects.push(Object {
                name: key.into(),
                properties: vec![(0, 3, 0)],
            });
            let find = |e: &Effect| binding(name, label, e, groups);
            let control = find(&original).unwrap();
            assert!(!objects(name, &original, groups).contains_key(label));
            assert_eq!(control.original, 0.);
            assert_eq!(control.key, key);
            assert!(binding(name, label, &original, &[]).is_none());
            assert!(binding(name, "unknown", &original, groups).is_none());
            for n in [-1., 0.5, 1.00000001, 2.] {
                assert!(control.value(&ControlValue::Number(n)).is_err());
            }
            let mut changed = original.clone();
            control.apply(&mut changed, control.value(&ControlValue::Number(1.))?)?;
            let mut reopened = readback(changed)?;
            let altered = find(&reopened).unwrap();
            assert_eq!(altered.original, 1.);
            altered.apply(&mut reopened, 0.)?;
            assert!(readback(reopened)? == original);
            for issue in [
                "code",
                "kind",
                "linked",
                "ordinal",
                "mapped",
                "duplicate",
                "sync",
                "payload",
            ] {
                let mut bad = original.clone();
                match issue {
                    "code" => bad.code = 10,
                    "kind" => bad.objects[0].properties[0].1 = 1,
                    "linked" => bad.objects[0].properties.push((1, 1, 0)),
                    "ordinal" => bad.objects[0].properties[0].2 = 2,
                    "mapped" => bad.assignments.push(Record {
                        target: key.into(),
                        kind: 1,
                        data: [0; 32],
                    }),
                    "duplicate" => bad.objects.push(original.objects[0].clone()),
                    "sync" => {
                        bad.properties.get_mut(&4).unwrap().scalar = PropertyValue::Integer(1);
                        if name == "GrainMod" {
                            assert!(find(&bad).unwrap().tempo_sync);
                            bad.objects[0].properties.push((2, 3, 0));
                        }
                    }
                    _ => bad.payload = Some(vec![]),
                }
                assert!(find(&bad).is_none(), "{name} {issue}");
            }
        }
        Ok(())
    }
}
