//! On a full-size 4.1.0 QC an add-only primary assignment creates the
//! explicit false momentary entry in the same update. Require both on the
//! next read. Never send a second mode write, infer an omitted flag or
//! replace a pre-existing group.
use super::{Definition, Operation, Stomp, preset::Preset};
use anyhow::{Result, ensure};
use std::collections::BTreeSet;

pub(super) fn primary(a: &Stomp) -> bool {
    a.row < 4 && a.column < 8 && a.stomp_index < 8 && a.kind == Some(0)
}

/// Report each independent restriction with zero-based switch indexes.
/// Missing modes must be distinguishable from explicit latches.
pub(super) fn blockers(d: &Definition) -> BTreeSet<String> {
    let s = &d.stomps;
    let mut issues = BTreeSet::new();
    let mut switches = BTreeSet::new();
    let mut cells = BTreeSet::new();
    for k in s.labels.keys().chain(s.single_labels.keys()) {
        issues.insert(format!("switch[{k}].custom_label"));
    }
    for a in &s.assignments {
        let k = a.stomp_index;
        if !primary(a) {
            issues.insert(format!("switch[{k}].unsupported_assignment"));
        }
        if !switches.insert(k) {
            issues.insert(format!("switch[{k}].shared_group"));
        }
        if !cells.insert((a.row, a.column)) {
            issues.insert(format!("switch[{k}].repeated_cell"));
        }
        if d.rows
            .get(a.row as usize)
            .and_then(|r| r.cells.get(a.column as usize))
            .is_none_or(Option::is_none)
        {
            issues.insert(format!("switch[{k}].missing_cell"));
        }
        if !s.momentary.contains_key(&k) {
            issues.insert(format!("switch[{k}].missing_mode"));
        }
    }
    for (&k, &mode) in &s.momentary {
        if !switches.contains(&k) {
            issues.insert(format!("switch[{k}].orphan_mode"));
        }
        if mode {
            issues.insert(format!("switch[{k}].momentary"));
        }
    }
    issues
}

pub(super) fn supported(d: &Definition) -> bool {
    blockers(d).is_empty()
}

pub(super) fn project(p: &mut Preset, op: &Operation) -> Result<bool> {
    match op {
        Operation::Stomp { mapping } if primary(mapping) => {
            if p.stomp_mode_assignments.contains(mapping) {
                return Ok(false);
            }
            ensure!(
                p.chains
                    .get(mapping.row as usize)
                    .and_then(|r| r.models.get(mapping.column as usize))
                    .is_some_and(|b| b.hash != 0),
                "missing QC stomp target"
            );
            ensure!(
                !p.stomp_mode_assignments
                    .iter()
                    .any(|a| a.stomp_index == mapping.stomp_index
                        || (a.row, a.column) == (mapping.row, mapping.column))
                    && !p.stomp_labels.contains_key(&mapping.stomp_index)
                    && !p.single_stomp_labels.contains_key(&mapping.stomp_index)
                    && !p.stomp_is_momentary.contains_key(&mapping.stomp_index),
                "QC stomp destination already in use"
            );
            p.stomp_mode_assignments.push(mapping.clone());
            p.stomp_is_momentary.insert(mapping.stomp_index, false);
            Ok(true)
        }
        Operation::Momentary {
            index,
            enabled: false,
        } if *index < 8 => {
            ensure!(
                p.stomp_is_momentary.get(index) == Some(&false)
                    && p.stomp_mode_assignments
                        .iter()
                        .any(|a| a.stomp_index == *index && primary(a)),
                "missing explicit QC latch from primary assignment"
            );
            Ok(false)
        }
        _ => Ok(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::qc::{
        preset::Preset,
        source::{
            install::{action::Action, compute},
            tests::install_grid,
        },
        wire,
    };
    use prost::Message;

    fn example() -> Result<(Definition, Definition)> {
        let mut d = Definition::read(&install_grid("Latching"))?;
        d.stomps.labels.clear();
        let mut empty = d.clone();
        empty.stomps.assignments.clear();
        empty.stomps.momentary.clear();
        Ok((d, empty))
    }
    #[test]
    fn assignment_requires_both_primary_and_latch_in_a_single_readback() -> Result<()> {
        let (d, empty) = example()?;
        let changes = compute::settings(&d, &empty, true)?;
        let [attach] = changes.as_slice() else {
            anyhow::bail!("expected one primary assignment")
        };
        assert_eq!(
            attach.request(1, 'A')?,
            (wire::GRID, vec![8, 1, 16, 1, 26, 5, 218, 1, 2, 32, 0])
        );
        let latch = Action::Setting {
            change: Operation::Momentary {
                index: 0,
                enabled: false,
            },
        };
        assert!(latch.request(2, 'A').is_err());
        assert!(attach.request(1, 'D').is_err());
        let before = empty.encode()?;
        let mut linked = d.clone();
        linked.stomps.momentary.clear();
        let mid = linked.encode()?;
        let after = d.encode()?;
        attach.compare(&before, &after, &d)?;
        assert!(attach.compare(&before, &mid, &d).is_err());
        assert!(attach.compare(&before, &before, &d).is_err());
        assert!(compute::settings(&d, &d, true)?.is_empty());
        assert!(compute::settings(&linked, &empty, true).is_err());
        assert!(compute::settings(&d, &linked, true).is_err());
        assert!(compute::settings(&linked, &d, true).is_err());
        let mut other = linked.clone();
        other.stomps.assignments[0].stomp_index = 5;
        assert!(attach.compare(&before, &other.encode()?, &d).is_err());
        assert!(compute::settings(&d, &other, true).is_err());
        for field in 0..7 {
            let mut changed = Preset::decode(after.as_slice())?;
            match field {
                0 => changed.stomp_mode_assignments[0].kind = Some(1),
                1 => changed.scene_labels[3].push('x'),
                2 => changed.bypass[0].columns[0].scenes[4].bypass ^= true,
                3 => changed.midi_messages[0].channel += 1,
                4 => {
                    changed.stomp_is_momentary.insert(0, true);
                }
                5 => {
                    changed.stomp_is_momentary.insert(7, false);
                }
                _ => {
                    changed.stomp_labels.insert(0, "Unexpected".into());
                }
            }
            assert!(
                attach
                    .compare(&before, &changed.encode_to_vec(), &d)
                    .is_err()
            );
        }
        Ok(())
    }

    #[test]
    fn deny_group_replacement_empty_targets_and_unreviewed_modes() -> Result<()> {
        let (mut d, blank) = example()?;
        let mut map = d.stomps.assignments[0].clone();
        let mut grid = Preset::decode(blank.encode()?.as_slice())?;
        let place = |mapping| Operation::Stomp { mapping };
        assert!(
            project(
                &mut grid,
                &Operation::Momentary {
                    index: 0,
                    enabled: false
                }
            )
            .is_err()
        );
        assert!(project(&mut grid, &place(map.clone()))?);
        map.stomp_index = 1;
        assert!(project(&mut grid, &place(map.clone())).is_err());
        d.stomps.assignments.push(map.clone());
        assert!(blockers(&d).contains("switch[1].repeated_cell"));
        assert!(blockers(&d).contains("switch[1].missing_mode"));
        d.stomps.assignments[1].column = 3;
        d.stomps.assignments[1].stomp_index = 0;
        assert!(blockers(&d).contains("switch[0].shared_group"));
        assert!(!supported(&d));
        d.stomps.assignments.pop();
        map.row = 3;
        assert!(project(&mut grid, &place(map.clone())).is_err());
        map.kind = Some(1);
        for change in [
            place(map),
            Operation::Momentary {
                index: 0,
                enabled: true,
            },
            Operation::Momentary {
                index: 8,
                enabled: false,
            },
        ] {
            assert!(Action::Setting { change }.request(3, 'A').is_err());
        }
        d.stomps.momentary.insert(0, true);
        assert_eq!(
            blockers(&d),
            BTreeSet::from(["switch[0].momentary".to_string()])
        );
        d.stomps.momentary.insert(7, false);
        assert!(blockers(&d).contains("switch[7].orphan_mode"));
        assert!(!supported(&d));
        assert!(compute::settings(&d, &blank, true).is_err());
        Ok(())
    }
}
