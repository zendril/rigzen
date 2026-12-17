//! Assemble a portable document from validated, single-device members.
//! This is a source transformation only. A pairing never authorizes MIDI.
use super::*;

impl Load {
    pub(super) fn message(self) -> Result<qc::MidiMessage> {
        ensure!(
            (1..=16).contains(&self.channel)
                && self.first_pc < 128
                && (1..=99).contains(&self.slot),
            "invalid MIDI channel, first PC or playlist slot"
        );
        let pc = u32::from(self.first_pc) + u32::from(self.slot) - 1;
        ensure!(pc < 128, "H90 program exceeds MIDI range");
        Ok(qc::MidiMessage {
            kind: 3,
            channel: self.channel.into(),
            param1: u32::MAX,
            param2: u32::MAX,
            param3: pc,
        })
    }
}

fn single(bytes: &[u8], preset: bool) -> Result<Source> {
    let member = Source::parse(bytes)?;
    ensure!(
        member.qc.is_some() == preset
            && member.h90.is_some() != preset
            && member.manual_h90.is_none()
            && member.pairings.is_none(),
        "expected a standalone {} member",
        if preset { "QC" } else { "H90" }
    );
    // Never legitimize tampered fields by recomputing a new document guard.
    member.build()?;
    Ok(member)
}

impl Source {
    /// By default the QC source must already send the exact on-load PC.
    /// Changing or adding that one message is an explicit offline choice.
    pub fn compose(
        preset: &[u8],
        primary: &[u8],
        load: Load,
        manual: Option<(&[u8], Manual)>,
        set_on_load: bool,
    ) -> Result<Self> {
        let mut q = single(preset, true)?.qc.context("missing QC preset")?;
        let effect = single(primary, false)?
            .h90
            .context("missing primary program")?;
        let second = manual
            .map(|(bytes, _)| single(bytes, false)?.h90.context("missing manual program"))
            .transpose()?;
        if set_on_load {
            ensure!(
                (q.midi.on_load.is_empty()
                    && q.midi.general.is_empty()
                    && q.midi.general_v2.is_empty())
                    || qc::source::install::sole_pc(&q).is_some(),
                "set-on-load requires empty MIDI or one bank-free PC at index zero"
            );
            q.midi.on_load.insert(0, load.message()?);
        }
        let result = Self::assemble(
            Some(q),
            Some(effect),
            second,
            Some(load),
            manual.map(|(_, role)| role),
        )?;
        result.build()?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composition_distinguishes_an_empty_table_from_an_active_zero_and_checks_members()
    -> Result<()> {
        let mut preset = qc::source::example_preset()?;
        preset.midi.on_load.clear();
        let by_preset = |q| Source::assemble(Some(q), None, None, None, None)?.json();
        let program = Source::assemble(
            None,
            Some(h90::source::example_room(false, None)),
            None,
            None,
            None,
        )?
        .json()?;
        let load = Load {
            slot: 1,
            channel: 1,
            first_pc: 0,
        };
        let empty = by_preset(preset.clone())?;
        assert!(Source::compose(&empty, &program, load, None, false).is_err());
        let result = Source::compose(&empty, &program, load, None, true)?;
        let again = Source::from_yaml(result.yaml()?.as_bytes())?;
        assert_eq!(again.pairings.as_ref().unwrap().program_change, 0);
        let mut changed = again.qc.unwrap();
        assert_eq!(changed.midi.on_load.remove(&0), Some(load.message()?));
        assert_eq!(changed.encode()?, preset.encode()?);
        assert!(
            Source::compose(
                &empty,
                &program,
                Load {
                    slot: 2,
                    first_pc: 127,
                    ..load
                },
                None,
                true
            )
            .is_err()
        );
        let mut damaged: Value = serde_json::from_slice(&program)?;
        damaged["protected_sha256"] = Value::String("0".repeat(64));
        assert!(Source::compose(&empty, &serde_json::to_vec(&damaged)?, load, None, true).is_err());
        for (index, bank) in [(0, 0), (2, u32::MAX)] {
            let mut other = preset.clone();
            other.midi.on_load.insert(
                index,
                qc::MidiMessage {
                    param1: bank,
                    ..load.message()?
                },
            );
            assert!(Source::compose(&by_preset(other)?, &program, load, None, true).is_err());
        }
        let mut two = preset.clone();
        two.midi.on_load.insert(0, load.message()?);
        two.midi.on_load.insert(1, load.message()?);
        assert!(Source::compose(&by_preset(two)?, &program, load, None, true).is_err());
        preset.midi.general.insert(0, load.message()?);
        assert!(Source::compose(&by_preset(preset)?, &program, load, None, true).is_err());
        Ok(())
    }
}
