//! A single, bank-free on-load Program Change in a previously empty
//! table. Only working preset settings are sent, never a MIDI event.
//! The other two tables have no representation in this request type.
use super::*;
use crate::qc::{edit, wire};
use prost::encoding::WireType;

const SLOTS: usize = 12;

#[derive(Message, PartialEq)]
struct Update {
    #[prost(uint32, required, tag = "1")]
    action: u32,
    #[prost(uint64, required, tag = "2")]
    request_id: u64,
    #[prost(message, required, tag = "3")]
    load: Load,
}

#[derive(Message, PartialEq)]
struct Load {
    #[prost(message, required, tag = "1")]
    group: Group,
}

#[derive(Message, PartialEq)]
struct Group {
    // No footswitch or expression source. Index within the group matters.
    #[prost(message, repeated, tag = "2")]
    entries: Vec<MidiMessage>,
}

pub(in crate::qc) fn check(message: MidiMessage) -> Result<()> {
    ensure!(
        message.kind == 3
            && (1..=16).contains(&message.channel)
            && message.param1 == u32::MAX
            && message.param2 == u32::MAX
            && message.param3 <= 127,
        "expected one bank-free QC Program Change"
    );
    Ok(())
}

/// `installed` is produced by the installer after verifying
/// native files and corresponding working observations for all roles.
/// Never take a channel, bank or raw PC from a command line.
pub(super) fn resolve(target: &Definition, installed: &Value, program: u8) -> Result<MidiMessage> {
    let entry = &installed["programs"][program.to_string()];
    let encoding = &entry["native_encoding"];
    let strict = installed["mode"] == "installed_programs" && encoding == "exact";
    let reference = installed["mode"] == "existing_references"
        && entry["fresh_import_verified"] == false
        && (encoding == "exact" || encoding == "algorithm_json_spelling_only")
        && entry["layout_evidence"]["status"] == *encoding
        && entry["layout_evidence"]["can_relax_saved_check"] == false;
    ensure!(
        installed["imports_required"] == 0 && (strict || reference),
        "missing installed H90 program evidence"
    );
    mapping(target, &installed["pairings"], program)
}

// Checking the source mapping alone cannot authorize a settings write.
pub(super) fn mapping(target: &Definition, links: &Value, program: u8) -> Result<MidiMessage> {
    let table = &target.midi;
    ensure!(
        table.on_load.len() == 1 && table.general.is_empty() && table.general_v2.is_empty(),
        "expected exactly one on-load message and no other MIDI"
    );
    let message = *table
        .on_load
        .get(&0)
        .context("only the first preset-load entry is supported")?;
    check(message)?;
    let pairing = &links["on_preset_load"];
    let first = pairing["first_pc"]
        .as_u64()
        .context("missing verified H90 preset-load evidence")?;
    ensure!(
        (1..=99).contains(&program)
            && pairing["recalled_program_matches"] == true
            && pairing["scene"] == "A"
            && target.default_scene == 'A'
            && pairing["slot"] == program
            && pairing["channel"] == message.channel
            && pairing["program_change"] == message.param3
            && first < 128
            && first + u64::from(program) - 1 == u64::from(message.param3),
        "H90 program, channel or offset differs from the verified load role"
    );
    Ok(message)
}

pub(super) fn request(id: u64, message: MidiMessage) -> Result<Vec<u8>> {
    check(message)?;
    ensure!(id != 0, "missing MIDI settings request ID");
    let mut entries = vec![MidiMessage::default(); SLOTS];
    entries[0] = message;
    let update = Update {
        action: 1,
        request_id: id,
        load: Load {
            group: Group { entries },
        },
    };
    let body = wire::check_report(wire::MIDI_SETTINGS, &update.encode_to_vec())?;
    let received = Update::decode(body.as_slice())?;
    ensure!(
        received == update && received.encode_to_vec() == body,
        "QC MIDI settings encoding changed"
    );
    Ok(body)
}

/// Predict *only* a readback. Never send a working preset or the result
/// of this function. Preserve the original order and every opaque field.
pub(super) fn expected(before: &[u8], message: MidiMessage) -> Result<Vec<u8>> {
    check(message)?;
    let fields = edit::fields(before, 0..before.len())?;
    for (tag, count) in [(16, SLOTS), (17, 10), (33, 120)] {
        let mut entries = fields.iter().filter(|f| f.tag == tag);
        ensure!(
            entries.clone().count() == count
                && entries.all(|f| f.wire == WireType::LengthDelimited && f.body.is_empty()),
            "all QC MIDI tables must be complete and blank"
        );
    }
    let offset = fields
        .iter()
        .find(|f| f.tag == 16)
        .context("missing preset-load table")?
        .body
        .start;
    ensure!(
        before[..offset].ends_with(&[0x82, 0x01, 0]),
        "ambiguous first preset-load entry"
    );
    let mut after = before[..offset - 1].to_vec();
    message.encode_length_delimited(&mut after)?;
    after.extend_from_slice(&before[offset..]);
    Ok(after)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::qc::{preset::Preset, source::tests::neutral_grid};

    #[test]
    fn require_all_blank_slots_and_distinguish_an_active_program_zero() -> Result<()> {
        let mut p = Preset::decode(neutral_grid()?.as_slice())?;
        let pc = MidiMessage {
            kind: 3,
            channel: 3,
            param1: u32::MAX,
            param2: u32::MAX,
            param3: 0,
        };
        let blank = p.encode_to_vec();
        let result = expected(&blank, pc)?;
        p.midi_messages[0] = pc;
        assert_eq!(p.encode_to_vec(), result);
        assert!(expected(&result, pc).is_err());
        p.midi_messages[0] = MidiMessage::default();
        p.midi_messages_general_v2[119] = pc;
        assert!(expected(&p.encode_to_vec(), pc).is_err());
        p.midi_messages_general_v2[119] = MidiMessage::default();
        p.midi_messages_general.pop();
        assert!(expected(&p.encode_to_vec(), pc).is_err());
        let mut extra = blank.clone();
        extra.extend([0x82, 1, 0]);
        assert!(expected(&extra, pc).is_err());
        Ok(())
    }

    #[test]
    fn channel_bank_and_program_are_bounded_before_framing() {
        let p = MidiMessage {
            kind: 3,
            channel: 16,
            param1: u32::MAX,
            param2: u32::MAX,
            param3: 127,
        };
        assert!(request(u64::MAX, p).is_ok());
        assert!(request(0, p).is_err());
        for invalid in [
            MidiMessage { channel: 0, ..p },
            MidiMessage { channel: 17, ..p },
            MidiMessage { param1: 0, ..p },
            MidiMessage { param2: 1, ..p },
            MidiMessage { param3: 128, ..p },
            MidiMessage { kind: 1, ..p },
        ] {
            assert!(request(1, invalid).is_err());
        }
    }
}
