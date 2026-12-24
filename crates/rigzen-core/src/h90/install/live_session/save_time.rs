//! An unsynced time can be saved only as one measured edit. Keep the
//! working position and display in the observation, never in the draft.
//! The ordinary draft must already support the exact scalar and its
//! stored dormant subdivision. No interpolation or implicit tempo change.
use super::*;
use crate::h90::profile::{LIVE, ProbeKind};
use wire_live::Sample;

impl Target {
    pub(super) fn measured_time(&self) -> bool {
        self.points.as_ref().is_some_and(|p| p[0].row.widget == 42)
    }
}

// The two independent samples must preserve the same typed field, before
// and after. A missing subdivision never counts as the default zero.
fn checked_subdivision(t: &Target) -> Option<u32> {
    let rule = LIVE.position_rule(&t.algorithm, t.address[2], &t.control)?;
    let expected = rule.dormant_subdivision.unwrap_or(0);
    (rule.probe == ProbeKind::Time
        && t.address[1] == 6
        && t.points.as_deref()?.iter().all(|s| {
            s.time_subdivision() == Some(expected)
                && rule.guarded_save.is_none_or(|key| key == s.row.object)
        }))
    .then_some(expected)
}

pub(super) fn position_warning(t: &Target, value: f32) -> Option<Value> {
    let rule = LIVE.position_rule(&t.algorithm, t.address[2], &t.control)?;
    let end = &t.points.as_deref()?[1].row;
    let position = end.position?;
    let difference = rule.recall_position_mismatches.iter().find(|d| {
        d.value.to_bits() == value.to_bits() && d.auditioned.to_bits() == position.to_bits()
    })?;
    if end.value.to_bits() != value.to_bits() || checked_subdivision(t).is_none() {
        return None;
    }
    let restore = definition::observed(t, t.current)
        .ok()
        .map(|setting| LiveRequest::Change {
            changes: vec![setting],
        });
    Some(json!({
        "side":t.side,"algorithm":t.algorithm,"control":t.control,
        "check":"measured_position_mismatch","requested":value,
        "position":position,"recalled_position":difference.recalled,
        "known_nonexact_recall":true,"recall_verified":false,"save_allowed":false,
        "alternative_requests":[],"requires_new_audition":true,
        "automatic_substitution":false,
        "restore_request":restore
    }))
}

/// Only a complete forward movement, matching repeat and reversal adds
/// these points to the session's targets. Interrupted probes stay separate.
pub(super) fn require_single<'a>(changes: &[(&'a Target, f32)]) -> Result<Option<&'a [Sample; 2]>> {
    ensure!(
        changes
            .iter()
            .all(|(t, _)| t.mode != "measured_position" || t.points.is_some()),
        "missing completed H90 position exercise"
    );
    let Some(&(t, next)) = changes.iter().find(|(t, _)| t.measured_time()) else {
        return Ok(None);
    };
    ensure!(
        changes.len() == 1,
        "save a measured H90 time separately from all other edits"
    );
    let points = t.points.as_deref().context("missing H90 timing exercise")?;
    let [start, end] = points;
    ensure!(
        t.mode == "measured_position"
            && t.draft_control.is_some()
            && t.address[1] == 6
            && checked_subdivision(t).is_some()
            && points.iter().all(|s| {
                s.position_shape()
                    && s.row.address == t.address
                    && s.row.name == t.control
                    && s.row.object == start.row.object
            })
            && start.row.value.to_bits() == t.current.to_bits()
            && start.row.position == t.position
            && end.row.value.to_bits() == next.to_bits()
            && t.current != next
            && start.row.position != end.row.position
            && start.row.display != end.row.display,
        "expected the exact H90 timing measurement and a dormant subdivision"
    );
    t.validate_requested(f64::from(next))?;
    Ok(Some(points))
}

pub(super) fn matches_link(t: &Target, row: &Value) -> bool {
    let Some(points) = t.points.as_deref() else {
        return false;
    };
    let Some(expected) = checked_subdivision(t) else {
        return false;
    };
    let linked = &row["linked"];
    let subdivision = &linked["subdivision"];
    row["key"] == points[0].row.object
        && linked.as_object().is_some_and(|fields| fields.len() == 1)
        && subdivision["status"] == "exact"
        && subdivision["saved"].as_f64() == Some(f64::from(expected))
        && subdivision["working"].as_f64() == Some(f64::from(expected))
}

pub(super) fn matches_object(t: &Target, effect: &Effect, key: &str, value: f32) -> bool {
    let Some(expected) = checked_subdivision(t) else {
        return false;
    };
    let mut objects = effect.objects.iter().filter(|o| o.name == key);
    comparison::native_controls::object_float(&t.algorithm, effect, t.address[2], key)
        && effect
            .properties
            .get(&4)
            .is_some_and(|mode| mode.scalar == PropertyValue::Integer(0))
        && !effect.assignments.iter().any(|a| a.target == key)
        && objects
            .next()
            .is_some_and(|object| object.properties == [(0, 1, value.to_bits()), (2, 3, expected)])
        && objects.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::h90::builder::{Assignment, Object};

    fn measured(algorithm: &str, index: u32, name: &'static str, key: &str) -> Result<Target> {
        let address = [0, 6, index];
        Ok(Target {
            address,
            side: 'A',
            algorithm: algorithm.into(),
            control: name.into(),
            draft_control: Some(name),
            current: 4.,
            min: 1.,
            max: 10.,
            step: None,
            mode: "measured_position".into(),
            position: Some(0.5),
            default: None,
            unit: "raw".into(),
            points: Some(Box::new([
                Sample::timing_point(address, name, key, 4., 0.5, 0)?,
                Sample::timing_point(address, name, key, 3., 0.46875, 0)?,
            ])),
        })
    }

    #[test]
    fn a_known_position_mismatch_blocks_new_saves_at_only_the_measured_pair() -> Result<()> {
        let key = "FreezeRelease-obj";
        let label = "Freeze Rel";
        let mut t = measured("PolySynth", 22, label, key)?;
        let at = t.address;
        t.max = 2000.;
        t.current = 1250.;
        let pair = |value, position| -> Result<_> {
            Ok(Some(Box::new([
                Sample::timing_point_with_max(at, label, key, 1250., 0.5, 20, 2000.)?,
                Sample::timing_point_with_max(at, label, key, value, position, 20, 2000.)?,
            ])))
        };
        t.points = pair(1316., 0.375)?;
        assert!(require_single(&[(&t, 1316.)])?.is_some());
        let check = recall_checks::precision(&t, 1316.).unwrap();
        assert_eq!(check["check"], "measured_position_mismatch");
        assert_eq!(check["save_allowed"], false);
        assert_eq!(check["known_nonexact_recall"], true);
        assert_eq!(check["automatic_substitution"], false);
        let LiveRequest::Change { changes } =
            serde_json::from_value(check["restore_request"].clone())?
        else {
            panic!("expected an explicit change")
        };
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].value, 1250.);
        assert_eq!(changes[0].control, t.control);
        assert!(recall_checks::check_new_save(&t, 1316.).is_err());
        t.points = pair(1316., 0.375_f32.next_up())?;
        assert!(position_warning(&t, 1316.).is_none());
        t.points = pair(1315., 0.375)?;
        assert!(position_warning(&t, 1315.).is_none());
        Ok(())
    }

    #[test]
    fn measured_time_requires_one_complete_independently_registered_pair() -> Result<()> {
        for (name, index, control, key) in [
            ("Wormhole", 4, "Pre Delay", "preDelay3-obj"),
            ("Wormhole", 9, "Warp Accel", "attackTime2:2-obj"),
            ("SP2016 Reverb", 2, "Decay", "decy-obj"),
        ] {
            let t = measured(name, index, control, key)?;
            assert!(require_single(&[(&t, 3.)])?.is_some());
            for requested in [3f32.next_up(), 4., 5., f32::NAN] {
                assert!(require_single(&[(&t, requested)]).is_err());
            }
            assert!(require_single(&[(&t, 3.), (&t, 3.)]).is_err());
            let mut bad = t.clone();
            bad.points = None;
            assert!(require_single(&[(&bad, 3.)]).is_err());
            let mut bad = t.clone();
            bad.algorithm = "Unknown".into();
            assert!(require_single(&[(&bad, 3.)]).is_err());
            let mut bad = t.clone();
            bad.draft_control = None;
            assert!(require_single(&[(&bad, 3.)]).is_err());
            let mut bad = t.clone();
            bad.points.as_mut().unwrap()[1] =
                Sample::timing_point(t.address, control, key, 3., 0.46875, 1)?;
            assert!(require_single(&[(&bad, 3.)]).is_err());
            let row = json!({"key":key,"linked":{"subdivision":{"status":"exact","saved":0.,"working":0.}}});
            assert!(matches_link(&t, &row));
            for field in ["saved", "working"] {
                let mut wrong = row.clone();
                wrong["linked"]["subdivision"][field] = json!(1.);
                assert!(!matches_link(&t, &wrong));
            }
            let mut extra = row.clone();
            extra["linked"]["position"] = json!(0.);
            assert!(!matches_link(&t, &extra));
        }
        Ok(())
    }

    #[test]
    fn only_the_declared_dormant_subdivision_survives_both_samples_and_recall() -> Result<()> {
        let mut total = 0;
        for rule in &LIVE.positions {
            let Some(sub) = rule.dormant_subdivision else {
                continue;
            };
            total += 1;
            let key = rule.guarded_save.unwrap();
            let mut t = measured(rule.algorithm, rule.index, rule.label, key)?;
            let at = t.address;
            let pair = |first, second| -> Result<_> {
                Ok(Some(Box::new([
                    Sample::timing_point(at, rule.label, key, 4., 0.5, first)?,
                    Sample::timing_point(at, rule.label, key, 3., 0.46875, second)?,
                ])))
            };
            let link = json!({"key":key,"linked":{"subdivision":{"status":"exact","saved":sub,"working":sub}}});
            for (first, second) in [(0, 0), (sub, 0), (0, sub), (sub + 1, sub + 1)] {
                t.points = pair(first, second)?;
                assert!(require_single(&[(&t, 3.)]).is_err());
                assert!(!matches_link(&t, &link));
            }
            t.points = pair(sub, sub)?;
            assert!(require_single(&[(&t, 3.)])?.is_some());
            assert!(matches_link(&t, &link));
            for field in ["saved", "working"] {
                let mut changed = link.clone();
                changed["linked"]["subdivision"][field] = json!(0.);
                assert!(!matches_link(&t, &changed));
            }
            assert!(require_single(&[(&t, 3f32.next_up())]).is_err());
        }
        assert_eq!(total, 5);
        Ok(())
    }

    #[test]
    fn measured_time_keeps_exact_object_type_order_and_subdivision() -> Result<()> {
        let key = "preDelay3-obj";
        let t = measured("Wormhole", 4, "Pre Delay", key)?;
        let mut effect = Effect {
            label: "Synthetic".into(),
            code: 0,
            properties: serde_json::from_value(
                json!({"4":{"name":"Tempo","type":"integer","value":0}}),
            )?,
            assignments: vec![],
            objects: vec![Object {
                name: key.into(),
                properties: vec![(0, 1, 4f32.to_bits()), (2, 3, 0)],
            }],
            payload: None,
        };
        let matches = |e: &Effect| matches_object(&t, e, key, 4.);
        assert!(matches(&effect));
        assert!(!matches_object(&t, &effect, key, 4f32.next_up()));
        for linked in [
            vec![],
            vec![(2, 3, 1)],
            vec![(2, 1, 0)],
            vec![(1, 1, 0)],
            vec![(2, 3, 0), (2, 3, 0)],
        ] {
            let mut bad = effect.clone();
            bad.objects[0].properties.truncate(1);
            bad.objects[0].properties.extend(linked);
            assert!(!matches(&bad));
        }
        let mut reversed = effect.clone();
        reversed.objects[0].properties.reverse();
        assert!(!matches(&reversed));
        let mut duplicate = effect.clone();
        duplicate.objects.push(effect.objects[0].clone());
        assert!(!matches(&duplicate));
        let mut tempo = effect.clone();
        tempo.properties.get_mut(&4).unwrap().scalar = PropertyValue::Integer(1);
        assert!(!matches(&tempo));
        effect.assignments.push(Assignment {
            target: key.into(),
            kind: 0,
            data: [0; 32],
        });
        assert!(!matches(&effect));
        Ok(())
    }
}
