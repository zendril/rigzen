//! The H90 can publish notifications immediately after a USB Program Change.
//! A notification can corroborate a separate read. It can never replace one.
use super::{Buffer, WORKING, wire};
use crate::{check_size, digest};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

const RECALL: u8 = 0x17;
const PROPERTY: u8 = 0x19;

fn check_property(bytes: &[u8], expected: f32) -> Result<()> {
    let b = Buffer(bytes);
    let top = b.follow(0)?;
    let payload = b.payload(PROPERTY)?;
    let table = b.required(payload, 0)?;
    let row = b.tables(table, 0, 1)?[0];
    let prop = b.tables(row, 3, 1)?[0];
    let cell = b.required(prop, 2)?;
    // Only the observed one-control, one-float event. The two address
    // spaces are distinct. This comparison does not grant edit support.
    ensure!(
        bytes.len() == 124
            && b.has_shape(top, &[8, 12, 7, 8])?
            && b.has_shape(payload, &[6, 8, 4])?
            && b.has_shape(table, &[6, 8, 4])?
            && b.has_shape(row, &[12, 16, 0, 7, 8, 12])?
            && b.has_shape(prop, &[10, 14, 0, 7, 8])?
            && b.has_shape(cell, &[6, 8, 4])?
            && b.byte(row, 0)? == 0
            && b.byte(row, 1)? == 7
            && b.uint(row, 2)? == 9
            && b.uint(prop, 0)? == 0
            && b.byte(prop, 1)? == 1
            && expected.is_finite()
            && b.uint(cell, 0)? == expected.to_bits(),
        "unexpected H90 post-selection property or value"
    );
    Ok(())
}

pub(in crate::h90) fn check_working_event(snapshot: &mut [u8], observed: &[u8]) -> Result<()> {
    let event = Buffer(snapshot);
    event.payload(RECALL)?;
    let tag = event
        .field_pos(event.follow(0)?, 0, 1)?
        .context("missing H90 notification tag")?;
    snapshot[tag] = WORKING;
    ensure!(
        snapshot == observed,
        "H90 notification and independent working response differ"
    );
    Ok(())
}

// A Looper in A reports a transport monitor and the one-button label
// alongside tempo. These are notifications only, never transport commands.
pub(in crate::h90) fn check_loop_status(
    bytes: &[u8],
    tempo: f32,
    monitor: &str,
    label: &str,
) -> Result<()> {
    let b = Buffer(bytes);
    let top = b.follow(0)?;
    let payload = b.payload(PROPERTY)?;
    let table = b.required(payload, 0)?;
    let rows = b.tables(table, 0, 3)?;
    ensure!(
        bytes.len() == 272
            && rows.len() == 3
            && top == 12
            && tempo.is_finite()
            && b.has_shape(top, &[8, 12, 7, 8])?
            && b.has_shape(payload, &[6, 8, 4])?
            && b.has_shape(table, &[6, 8, 4])?
            && monitor == "EMPTY"
            && label == "Empty",
        "expected empty H90 Looper notification"
    );
    for (i, (group, index, key, kind)) in [(6, 7, 0, 2), (7, 9, 0, 1), (9, 5, 2, 2)]
        .into_iter()
        .enumerate()
    {
        let row = rows[i];
        let property = b.tables(row, 3, 1)?[0];
        let value = b.required(property, 2)?;
        let layout = match i {
            0 => [10, 14, 0, 7, 8],
            1 => [10, 12, 0, 7, 8],
            _ => [10, 16, 8, 7, 12],
        };
        ensure!(
            b.has_shape(row, &[12, 16, 0, 7, 8, 12])?
                && b.byte(row, 0)? == 0
                && b.byte(row, 1)? == group
                && b.uint(row, 2)? == index
                && b.has_shape(property, &layout)?
                && b.uint(property, 0)? == key
                && b.byte(property, 1)? == kind
                && b.has_shape(value, &[6, 8, 4])?
                && match i {
                    0 => b.text(value, 0)? == monitor,
                    1 => b.uint(value, 0)? == tempo.to_bits(),
                    _ => b.text(value, 0)? == label,
                },
            "unexpected Looper transport, tempo or label notification"
        );
    }
    Ok(())
}

pub(in crate::h90) fn compare_empty_looper(
    events: &[u8],
    working: &[u8],
    slot: u8,
) -> Result<Value> {
    compare_selected(events, working, slot, true)
}

pub(in crate::h90) fn compare(events: &[u8], working: &[u8], slot: u8) -> Result<Value> {
    compare_selected(events, working, slot, false)
}

/// A failed notification is never decoded as a successful recall. Recognize
/// only a shortened working frame whose surviving bytes come directly from
/// an earlier verified pair. The second frame must still match byte for byte.
pub(in crate::h90) fn incomplete_repeat(confirmed: &[u8], failed: &[u8]) -> Result<()> {
    fn pair(bytes: &[u8]) -> Result<(&[u8], &[u8])> {
        check_size(bytes)?;
        let mut frames = bytes.split_inclusive(|v| *v == 0xf7);
        let first = frames.next().context("missing H90 working notification")?;
        let second = frames.next().context("missing H90 property notification")?;
        ensure!(
            frames.next().is_none(),
            "unexpected H90 notification sequence"
        );
        Ok((first, second))
    }
    let (original, property) = pair(confirmed)?;
    let (partial, other) = pair(failed)?;
    let checksum = partial.iter().fold(0u8, |sum, b| sum.wrapping_add(*b)) & 127;
    ensure!(
        other == property
            && checksum != 0
            && partial.len() < original.len()
            && partial.len() >= original.len() - original.len() / 4,
        "expected a shortened H90 working notification with a failed checksum and unchanged property"
    );
    // One or two internal omissions only. Require substantial identical
    // witnesses on both ends and at any retained interior run. Never fill in
    // a gap, change a checksum or submit an estimated notification to compare.
    const RUN: usize = 32;
    let left = original
        .iter()
        .zip(partial)
        .take_while(|(a, b)| a == b)
        .count();
    let right = original[left..]
        .iter()
        .rev()
        .zip(partial[left..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    ensure!(
        left >= RUN && right >= RUN,
        "unexpected H90 notification header or tail"
    );
    let middle = &partial[left..partial.len() - right];
    if !middle.is_empty() {
        let removed = &original[left..original.len() - right];
        let start = middle
            .get(..RUN)
            .context("short H90 notification fragment")?;
        let index = removed
            .windows(RUN)
            .position(|s| s == start)
            .context("unrelated H90 notification fragment")?;
        ensure!(
            index > 0
                && index + middle.len() < removed.len()
                && removed[index..].starts_with(middle),
            "changed H90 notification fragment"
        );
    }
    Ok(())
}

fn compare_selected(events: &[u8], working: &[u8], slot: u8, looper: bool) -> Result<Value> {
    check_size(events)?;
    check_size(working)?;
    let mut frames = events.split_inclusive(|b| *b == 0xf7);
    let mut budget = crate::MAX_INPUT_BYTES;
    let (kind, mut snapshot) = wire::decode(
        frames.next().context("missing H90 notification")?,
        &mut budget,
    )?;
    ensure!(kind == RECALL, "expected H90 working-program notification");
    let (kind, delta) = wire::decode(
        frames.next().context("missing H90 property notification")?,
        &mut budget,
    )?;
    ensure!(
        kind == PROPERTY && frames.next().is_none(),
        "unexpected H90 notification sequence"
    );
    let (kind, observed) = wire::decode(working, &mut budget)?;
    ensure!(kind == WORKING, "expected a separate H90 working response");

    check_working_event(&mut snapshot, &observed)?;
    let buffer = Buffer(&observed);
    let readback = buffer.working(buffer.payload(WORKING)?)?;
    ensure!(
        (1..=99).contains(&slot)
            && readback.slot == u32::from(slot)
            && readback.edit_marker.is_none(),
        "unexpected working slot or edit marker after H90 selection"
    );
    let value = readback
        .controls
        .iter()
        .find(|c| c.address == [0, 0, 23] && c.object == "program-tempo-obj")
        .and_then(|c| c.value.as_f64())
        .context("missing H90 working tempo")?;
    if looper {
        let row = |index, object: &str, key: &str| {
            readback.controls.iter().find(|c| {
                c.address == [0, 13, index] && c.object == object && c.key.as_deref() == Some(key)
            })
        };
        let monitor = row(7, "transportmonitor-obj", "transportmonitor")
            .and_then(|c| c.value.as_str())
            .context("missing Looper monitor")?;
        let label = row(5, "one_button_looper-obj", "1-button looper")
            .filter(|c| c.value.as_i64() == Some(0))
            .and_then(|c| c.display.as_deref())
            .context("missing Looper status")?;
        ensure!(
            row(6, "transportstate-obj", "transportstate").and_then(|c| c.value.as_f64())
                == Some(0.0),
            "unexpected Looper transport state"
        );
        check_loop_status(&delta, value as f32, monitor, label)?;
    } else {
        check_property(&delta, value as f32)?;
    }
    let mut result = json!({"format":"rigzen.h90-recall-events","version":1,"slot":slot,
        "event_sha256":digest(events),"working_sha256":digest(working),
        "notification_types":["17","19"],"working_body_match":true,"property_value_match":true,
        "independent_read_required":true,"physical_cause_verified":false});
    if looper {
        result["empty_looper_status_verified"] = true.into();
    }
    Ok(result)
}
