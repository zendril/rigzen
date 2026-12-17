//! Relocate a complete observed stomp group in a portable definition only.
//! Never infer an assignment, a physical label, or an absent momentary flag.
use super::Definition;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn relocate<T>(items: &mut BTreeMap<u32, T>, from: u32, to: u32) {
    if let Some(value) = items.remove(&from) {
        items.insert(to, value);
    }
}

impl Definition {
    pub(crate) fn stomp_group(&self, from: u8, to: u8) -> Result<Value> {
        ensure!(
            from < 8 && to < 8 && from != to,
            "use two different zero-based stomp indices in 0..7"
        );
        ensure!(
            self.midi.general.is_empty() && self.midi.general_v2.is_empty(),
            "cannot separate general MIDI from stomp assignments"
        );
        let from = u32::from(from);
        let to = u32::from(to);
        let s = &self.stomps;
        ensure!(
            !s.assignments.iter().any(|a| a.stomp_index == to)
                && !s.labels.contains_key(&to)
                && !s.single_labels.contains_key(&to)
                && !s.momentary.contains_key(&to),
            "destination stomp already in use"
        );
        let mut rows = Vec::new();
        for a in s.assignments.iter().filter(|a| a.stomp_index == from) {
            let cell = self
                .rows
                .get(a.row as usize)
                .and_then(|r| r.cells.get(a.column as usize))
                .and_then(Option::as_ref)
                .context("missing QC stomp target")?;
            let role = match a.kind {
                Some(0) => "primary",
                Some(1) => "secondary",
                _ => anyhow::bail!("unrecognized QC stomp role"),
            };
            rows.push(
                json!({"address":format!("R{}C{}",a.row+1,a.column+1),"role":role,
                "model":cell.model.id,"bypass":cell.bypass}),
            );
        }
        ensure!(!rows.is_empty(), "source stomp has no assignments");
        Ok(json!({"assignments":rows,"label":s.labels.get(&from),
            "single_label":s.single_labels.get(&from),"momentary":s.momentary.get(&from)}))
    }

    pub(crate) fn relocate_stomp(&mut self, from: u8, to: u8) -> Result<()> {
        let group = self.stomp_group(from, to)?;
        let s = &mut self.stomps;
        for a in &mut s.assignments {
            if a.stomp_index == u32::from(from) {
                a.stomp_index = u32::from(to);
            }
        }
        relocate(&mut s.labels, from.into(), to.into());
        relocate(&mut s.single_labels, from.into(), to.into());
        relocate(&mut s.momentary, from.into(), to.into());
        ensure!(
            self.stomp_group(to, from)? == group,
            "stomp group changed while moving"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::qc::{
        preset::{MidiMessage, Stomp},
        source::tests::grid,
    };

    #[test]
    fn group_keeps_both_roles_flags_and_labels_without_replacing_another_switch() -> Result<()> {
        let mut source = Definition::read(&grid())?;
        source.stomps.assignments.push(Stomp {
            row: 0,
            column: 3,
            stomp_index: 0,
            kind: Some(1),
        });
        source.stomps.assignments.push(Stomp {
            row: 0,
            column: 3,
            stomp_index: 3,
            kind: Some(0),
        });
        source.stomps.single_labels.insert(0, "Solo".into());
        let original = source.encode()?;
        assert!(source.relocate_stomp(0, 3).is_err());
        assert_eq!(source.encode()?, original);
        source.relocate_stomp(0, 7)?;
        let mut fresh = Definition::read(&source.encode()?)?;
        let moved = fresh.stomp_group(7, 0)?;
        assert_eq!(moved["momentary"], false);
        assert_eq!(moved["label"], "Example");
        assert_eq!(moved["single_label"], "Solo");
        assert_eq!(moved["assignments"][0]["bypass"]["scenes"]["A"], true);
        assert_eq!(moved["assignments"][1]["role"], "secondary");
        assert_eq!(moved["assignments"][1]["bypass"]["shared"], false);
        assert!(fresh.stomp_group(3, 0)?["momentary"].is_null());
        fresh.relocate_stomp(7, 0)?;
        assert_eq!(fresh.encode()?, original);
        fresh.midi.general.insert(
            0,
            MidiMessage {
                kind: 3,
                ..Default::default()
            },
        );
        assert!(fresh.relocate_stomp(0, 7).is_err());
        fresh.midi.general_v2 = std::mem::take(&mut fresh.midi.general);
        assert!(fresh.relocate_stomp(0, 7).is_err());
        Ok(())
    }
}
