//! Positional, add-only primary assignments. Latch metadata is a separate
//! update. Never turn an omitted flag into an explicit false or replace an
//! existing group. Only the independent grid read can confirm the outcome.
use super::{Definition, Operation, Stomp, preset::Preset};
use anyhow::{Result, ensure};
use std::collections::BTreeSet;

pub(super) fn primary(a: &Stomp) -> bool {
    a.row < 4 && a.column < 8 && a.stomp_index < 8 && a.kind == Some(0)
}

pub(super) fn supported(d: &Definition) -> bool {
    let s = &d.stomps;
    let mut switches = BTreeSet::new();
    let mut cells = BTreeSet::new();
    s.labels.is_empty()
        && s.single_labels.is_empty()
        && s.assignments.iter().all(|a| {
            primary(a)
                && switches.insert(a.stomp_index)
                && cells.insert((a.row, a.column))
                && d.rows
                    .get(a.row as usize)
                    .and_then(|r| r.cells.get(a.column as usize))
                    .is_some_and(Option::is_some)
        })
        && s.momentary.iter().all(|(k, v)| switches.contains(k) && !v)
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
            Ok(true)
        }
        Operation::Momentary {
            index,
            enabled: false,
        } if *index < 8 => {
            if let Some(existing) = p.stomp_is_momentary.get(index) {
                ensure!(!existing, "cannot replace QC momentary mode");
                return Ok(false);
            }
            let mut current = p
                .stomp_mode_assignments
                .iter()
                .filter(|a| a.stomp_index == *index);
            ensure!(
                current.next().is_some_and(primary) && current.next().is_none(),
                "missing or shared QC latch target"
            );
            p.stomp_is_momentary.insert(*index, false);
            Ok(true)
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
    fn attach_then_latch_preserves_every_other_field_and_requires_explicit_zeroes() -> Result<()> {
        let (d, empty) = example()?;
        let changes = compute::settings(&d, &empty, true)?;
        let [attach, latch] = changes.as_slice() else {
            anyhow::bail!("expected only two changes")
        };
        assert_eq!(
            attach.request(1, 'A')?,
            (wire::GRID, vec![8, 1, 16, 1, 26, 5, 218, 1, 2, 32, 0])
        );
        assert_eq!(
            latch.request(2, 'A')?,
            (wire::GRID, vec![8, 1, 16, 2, 26, 7, 154, 2, 4, 8, 0, 16, 0])
        );
        assert!(attach.request(1, 'D').is_err());
        let before = empty.encode()?;
        let mut linked = d.clone();
        linked.stomps.momentary.clear();
        let mid = linked.encode()?;
        let after = d.encode()?;
        attach.compare(&before, &mid, &d)?;
        latch.compare(&mid, &after, &d)?;
        assert!(latch.compare(&before, &after, &d).is_err());
        assert!(attach.compare(&before, &after, &d).is_err());
        assert!(latch.compare(&mid, &mid, &d).is_err());
        assert!(compute::settings(&d, &d, true)?.is_empty());
        assert_eq!(compute::settings(&linked, &empty, true)?.len(), 1);
        assert!(compute::settings(&linked, &d, true).is_err());
        let mut other = linked.clone();
        other.stomps.assignments[0].stomp_index = 5;
        assert!(attach.compare(&before, &other.encode()?, &d).is_err());
        assert!(compute::settings(&d, &other, true).is_err());
        for field in 0..5 {
            let mut changed = Preset::decode(after.as_slice())?;
            match field {
                0 => changed.stomp_mode_assignments[0].kind = Some(1),
                1 => changed.scene_labels[3].push('x'),
                2 => changed.bypass[0].columns[0].scenes[4].bypass ^= true,
                3 => changed.midi_messages[0].channel += 1,
                _ => {
                    changed.stomp_labels.insert(0, "Unexpected".into());
                }
            }
            assert!(latch.compare(&mid, &changed.encode_to_vec(), &d).is_err());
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
        assert!(!supported(&d));
        assert!(compute::settings(&d, &blank, true).is_err());
        Ok(())
    }
}
