//! Bind a private measured definition to the two samples acquired by a
//! completed exercise. A file describing a point never supplies its proof.
use super::*;
use crate::h90::{
    install::DeviceProfile,
    profile::{LIVE, ProbeKind},
};
use wire_live::Sample;

impl Target {
    pub(super) fn measured_key(&self) -> Option<&'static str> {
        (self.mode == "measured_position" && self.address[1] == 6)
            .then(|| LIVE.position_rule(&self.algorithm, self.address[2], &self.control))??
            .measured_key()
    }
}

pub(super) fn require_single<'a>(changes: &[(&'a Target, f32)]) -> Result<Option<&'a [Sample; 2]>> {
    let timed = timing::require_single(changes)?;
    let Some(&(t, next)) = changes.iter().find(|(t, _)| t.measured_key().is_some()) else {
        return Ok(timed);
    };
    let points = t.points.as_deref().context("missing measured H90 pair")?;
    let [start, end] = points;
    let rule = LIVE
        .position_rule(&t.algorithm, t.address[2], &t.control)
        .context("unregistered measured H90 field")?;
    let key = t.measured_key().context("missing measured H90 key")?;
    ensure!(
        changes.len() == 1
            && t.draft_control == Some(rule.label)
            && (rule.grid_save.is_none() || t.grid_save_label() == t.draft_control)
            && !rule.replay_only
            && !rule.display_input
            && t.address[0] == u32::from(t.side == 'B')
            && matches!(t.side, 'A' | 'B')
            && start.row.value.to_bits() == t.current.to_bits()
            && start.row.position.map(f32::to_bits) == t.position.map(f32::to_bits)
            && end.row.value.to_bits() == next.to_bits()
            && next != t.current
            && start.row.position != end.row.position
            && points.iter().all(|s| {
                s.position_shape()
                    && s.row.address == t.address
                    && s.row.name == t.control
                    && s.row.min == t.min
                    && s.row.max == t.max
                    && s.row.position.is_some_and(|p| (0.0..=1.0).contains(&p))
                    && match rule.probe {
                        ProbeKind::Time => {
                            timed.is_some() && s.row.widget == 42 && s.row.object == key
                        }
                        ProbeKind::Object => s.row.widget == 31 && s.row.object == key,
                        ProbeKind::Legacy => {
                            s.row.widget == 31
                                && s.row.legacy_position
                                && comparison::native_controls::legacy_field(
                                    &t.algorithm,
                                    rule.index,
                                    key,
                                ) == Some((s.row.object.as_str(), false))
                        }
                    }
            }),
        "save only the exact, independently exercised H90 point on its own"
    );
    t.validate_requested(f64::from(next))?;
    Ok(Some(points))
}

pub(super) fn positions(t: &Target) -> Option<[f32; 2]> {
    let p = t.points.as_deref()?;
    (LIVE.position(&t.algorithm, t.address[2], &t.control)? == ProbeKind::Object)
        .then_some([p[0].row.position?, p[1].row.position?])
}

pub(super) fn definition(t: &Target) -> Result<Value> {
    let p = t.points.as_deref().context("missing H90 point")?;
    let mut result = json!({"measured":f64::from(p[1].row.value)});
    if let Some([_, next]) = positions(t) {
        result["position"] = f64::from(next).into();
    }
    Ok(result)
}

pub(super) fn matches_field(
    t: &Target,
    effect: &Effect,
    profile: &DeviceProfile,
    point: &Sample,
) -> bool {
    let Some(field) = effect.measured_field(&t.algorithm, t.side, &t.control, profile) else {
        return false;
    };
    Some(field.key) == t.measured_key()
        && field.value.to_bits() == point.row.value.to_bits()
        && field.position.map(f32::to_bits)
            == positions(t).and(point.row.position).map(f32::to_bits)
}

/// A projected draft checks the saved start against the recorded start.
/// A real working save also checks the live endpoint. A new recall must
/// match the endpoint on both sides of the comparison.
pub(super) fn matches_link(t: &Target, row: &Value, check: Option<&Check>) -> bool {
    if t.measured_time() {
        return timing::matches_link(t, row);
    }
    let linked = &row["linked"];
    let Some(fields) = linked.as_object() else {
        return false;
    };
    let Some([start, end]) = positions(t) else {
        return fields.is_empty()
            && LIVE.position(&t.algorithm, t.address[2], &t.control) == Some(ProbeKind::Legacy);
    };
    let position = &linked["position"];
    let same =
        |k: &str, n: f32| position[k].as_f64().map(f64::to_bits) == Some(f64::from(n).to_bits());
    fields.len() == 1
        && match check {
            Some(Check::Proposed) => same("saved", start),
            Some(Check::Observed) => same("saved", start) && same("working", end),
            None => position["status"] == "exact" && same("saved", end) && same("working", end),
        }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_saves_require_both_points_on_the_tested_grid_and_an_isolated_edit() -> Result<()> {
        let rig = super::super::super::tests::Rig::new()?;
        let session = rig.session()?;
        let sibling = &session.targets[0];
        let mut count = 0;
        for rule in &LIVE.positions {
            let Some(key) = rule.grid_save else { continue };
            let name = rule.algorithm;
            let side = if name == "HarPeggiator" { 'B' } else { 'A' };
            let address = [u32::from(side == 'B'), 6, rule.index];
            let (max, pair) = if let Some(grid) = &rule.grid_trial {
                let max = rule.bounds.unwrap()[1];
                let object = comparison::legacy_field(name, rule.index, key).unwrap().0;
                let step = 1. / f32::from(grid.ticks);
                let sample =
                    |v, p| Sample::legacy_grid_point(address, rule.label, object, max, step, v, p);
                let (v, p) = if (0.75 / step).round() * step == 0.75 {
                    (max * 0.75, 0.75)
                } else {
                    (1., step)
                };
                (max, [sample(0., 0.)?, sample(v, p)?])
            } else {
                let grid = rule.object_grid.as_ref().unwrap();
                let sample = |i: usize| {
                    Sample::grid_sample(
                        address,
                        rule.label,
                        grid,
                        i as f32,
                        i as f32 / f32::from(grid.ticks),
                        grid.labels.split(',').nth(i).unwrap(),
                    )
                };
                (f32::from(grid.maximum), [sample(0)?, sample(1)?])
            };
            let next = pair[1].row.value;
            let mut t = Target {
                address,
                side,
                algorithm: name.into(),
                control: rule.label.into(),
                draft_control: None,
                current: 0.,
                min: 0.,
                max,
                step: None,
                mode: "measured_position".into(),
                position: Some(0.),
                default: Some(0.),
                unit: "raw".into(),
                points: Some(Box::new(pair)),
            };
            assert!(require_single(&[(&t, next)]).is_err());
            t.draft_control = t.grid_save_label();
            assert_eq!(t.draft_control, Some(rule.label), "{name} {key}");
            assert!(require_single(&[(&t, next)])?.is_some());
            assert!(require_single(&[(&t, next), (sibling, sibling.current)]).is_err());
            assert!(require_single(&[(&t, next.next_up())]).is_err());
            for fault in 0..7 {
                let mut bad = t.clone();
                let [a, b] = bad.points.as_deref_mut().unwrap();
                match fault {
                    0 => b.row.resolution = b.row.resolution.map(f32::next_up),
                    1 => b.row.position = b.row.position.map(f32::next_up),
                    2 => b.row.display.clone_from(&a.row.display),
                    3 => b.row.object.push('!'),
                    4 => b.row.address[0] ^= 1,
                    5 => b.row.value = b.row.value.next_up(),
                    _ => a.row.tempo = true,
                }
                let value = b.row.value;
                assert!(
                    require_single(&[(&bad, value)]).is_err(),
                    "{name} {key} {fault}"
                );
            }
            count += 1;
        }
        assert_eq!(count, 11);
        Ok(())
    }

    fn measured(
        name: &str,
        index: u32,
        label: &'static str,
        key: &str,
        timed: bool,
    ) -> Result<Target> {
        let address = [0, 6, index];
        let sample = |value, position| {
            if timed {
                Sample::timing_point(address, label, key, value, position, 0)
            } else {
                Sample::measured_point(address, label, key, value, position)
            }
        };
        Ok(Target {
            address,
            side: 'A',
            algorithm: name.into(),
            control: label.into(),
            draft_control: Some(label),
            current: 4.,
            min: 1.,
            max: 10.,
            step: None,
            mode: "measured_position".into(),
            position: Some(0.5),
            default: None,
            unit: "raw".into(),
            points: Some(Box::new([sample(4., 0.5)?, sample(3., 0.46875)?])),
        })
    }

    #[test]
    fn guarded_points_require_the_whole_exercise_and_a_single_net_setting() -> Result<()> {
        let rig = super::super::super::tests::Rig::new()?;
        let session = rig.session()?;
        let sibling = &session.targets[0];
        for (name, index, label, key, timed) in [
            ("Head Space", 10, "Head 1 Div", "Head1Div-obj", false),
            ("Sculpt", 9, "Compressor", "tjknobs-knob5", false),
            ("Instant Flanger", 3, "LFO Rate", "LFORate-obj", true),
        ] {
            let t = measured(name, index, label, key, timed)?;
            assert!(require_single(&[(&t, 3.)])?.is_some());
            assert_eq!(definition(&t)?["measured"], 3.);
            assert_eq!(
                definition(&t)?.get("position").is_some(),
                name == "Head Space"
            );
            assert!(require_single(&[(&t, 3.), (sibling, sibling.current)]).is_err());
            for n in [4., 3f32.next_up(), 3f32.next_down(), 2.] {
                assert!(require_single(&[(&t, n)]).is_err());
            }
            let mut bad = t.clone();
            bad.points = None;
            assert!(require_single(&[(&bad, 3.)]).is_err());
            let mut bad = t.clone();
            bad.points.as_mut().unwrap()[1].row.object.push('X');
            assert!(require_single(&[(&bad, 3.)]).is_err());
            let mut bad = t.clone();
            bad.position = Some(0.5f32.next_up());
            assert!(require_single(&[(&bad, 3.)]).is_err());
            let mut bad = t.clone();
            bad.points.as_mut().unwrap().swap(0, 1);
            assert!(require_single(&[(&bad, 3.)]).is_err());
            if timed {
                let mut bad = t.clone();
                bad.points.as_mut().unwrap()[1] =
                    Sample::timing_point(t.address, label, key, 3., 0.46875, 1)?;
                assert!(require_single(&[(&bad, 3.)]).is_err());
            }
        }
        Ok(())
    }

    #[test]
    fn saved_and_recalled_positions_require_distinct_exact_comparisons() -> Result<()> {
        let t = measured("Head Space", 10, "Head 1 Div", "Head1Div-obj", false)?;
        let mut row = json!({"linked":{"position":{"saved":0.5,"working":0.5,"status":"exact"}}});
        assert!(matches_link(&t, &row, Some(&Check::Proposed)));
        assert!(!matches_link(&t, &row, Some(&Check::Observed)));
        assert!(!matches_link(&t, &row, None));
        row["linked"]["position"]["working"] = json!(0.46875);
        assert!(matches_link(&t, &row, Some(&Check::Observed)));
        assert!(!matches_link(&t, &row, None));
        row["linked"]["position"]["saved"] = json!(0.46875);
        assert!(matches_link(&t, &row, None));
        assert!(!matches_link(&t, &row, Some(&Check::Observed)));
        row["linked"]["position"]["working"] = json!(f64::from(0.46875f32.next_up()));
        assert!(!matches_link(&t, &row, None));
        assert!(!matches_link(&t, &json!({"linked":{}}), None));
        Ok(())
    }
}
