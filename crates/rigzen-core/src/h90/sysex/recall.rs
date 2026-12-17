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

pub(in crate::h90) fn compare(events: &[u8], working: &[u8], slot: u8) -> Result<Value> {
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
    check_property(&delta, value as f32)?;
    Ok(
        json!({"format":"rigzen.h90-recall-events","version":1,"slot":slot,
        "event_sha256":digest(events),"working_sha256":digest(working),
        "notification_types":["17","19"],"working_body_match":true,"property_value_match":true,
        "independent_read_required":true,"physical_cause_verified":false}),
    )
}
