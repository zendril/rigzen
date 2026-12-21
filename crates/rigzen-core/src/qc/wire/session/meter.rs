//! Listen to the QC's level telemetry on one stable working selection.
//! The only subscription is IOMeter. No metering command can address a
//! preset, a mute, the looper or any input or output setting.
use super::{
    DEVICE, DIRTY, Dirty, ERROR, Grid, HEARTBEAT, POSITION, PRESET, Position, PresetName, Request,
    SCENE, Selected, Session, Transport, UPDATE, connected, sweep::State,
};
use crate::qc::{
    SCENES,
    meter::{MAX_REPORTS, Samples, Take},
    wire::GRID,
};
use anyhow::{Context, Result, ensure};
use prost::Message;
use std::time::{Duration, Instant};

#[cfg(test)]
mod tests;

const IO_METER: u16 = 5;
const SUBSCRIBE: u32 = 0;
const UNSUBSCRIBE: u32 = 2;

// Only the level fields. The limiter indicators are not audio peaks.
#[derive(Message)]
struct Frame {
    #[prost(float, optional, tag = "3")]
    input1: Option<f32>,
    #[prost(float, optional, tag = "7")]
    xlr1: Option<f32>,
    #[prost(float, optional, tag = "9")]
    xlr2: Option<f32>,
    #[prost(float, optional, tag = "11")]
    out3: Option<f32>,
    #[prost(float, optional, tag = "13")]
    out4: Option<f32>,
    #[prost(float, optional, tag = "17")]
    left: Option<f32>,
    #[prost(float, optional, tag = "18")]
    right: Option<f32>,
    #[prost(float, optional, tag = "36")]
    grid1: Option<f32>,
    #[prost(float, optional, tag = "37")]
    grid2: Option<f32>,
    #[prost(float, optional, tag = "38")]
    grid3: Option<f32>,
    #[prost(float, optional, tag = "39")]
    grid4: Option<f32>,
}

fn observe(
    cmd: u16,
    body: &[u8],
    before: &State,
    samples: &mut Samples,
) -> Result<Option<[Option<f64>; 6]>> {
    ensure!(cmd != ERROR, "QC returned a device error during metering");
    if !matches!(cmd, IO_METER | POSITION | SCENE | DIRTY | PRESET | GRID) {
        return Ok(None);
    }
    let head = Request::decode(body)?;
    if cmd == IO_METER {
        // A subscription receipt or a tagged response is not a broadcast.
        if head.id != 0 || head.action != UPDATE {
            return Ok(None);
        }
        let f = Frame::decode(body)?;
        return Ok(Some(samples.push([
            [f.input1, None],
            [f.grid1, f.grid2],
            [f.grid3, f.grid4],
            [f.xlr1, f.xlr2],
            [f.out3, f.out4],
            [f.left, f.right],
        ])?));
    }
    // Catch even a brief switch away and back if the QC broadcasts it.
    let same = match cmd {
        POSITION => Position::decode(body)? == before.pointer.0,
        SCENE => Selected::decode(body)?.scene == Some(before.pointer.1),
        DIRTY => Dirty::decode(body)?.dirty == before.pointer.2,
        PRESET => Grid::decode(body)?.preset == before.preset,
        _ => false,
    };
    ensure!(
        same && head.action == UPDATE,
        "QC selection or grid changed while metering"
    );
    Ok(None)
}

impl<T: Transport> Session<'_, T> {
    fn meter_subscription(&mut self, action: u32) -> Result<()> {
        self.id += 1;
        let request = Request {
            action,
            id: self.id,
        };
        self.send(IO_METER, &request.encode_to_vec())
    }

    fn sample_meters(
        &mut self,
        seconds: u32,
        before: &State,
        mut update: impl FnMut(Option<&[Option<f64>; 6]>),
    ) -> Result<Samples> {
        // A correlated read after subscribing drains any telemetry queued
        // during setup. Only subsequent broadcasts enter this window.
        ensure!(
            self.current()? == before.pointer,
            "QC selection changed before metering"
        );
        let mut samples = Samples::default();
        let mut reports = 0;
        let mut budget = crate::MAX_INPUT_BYTES;
        update(None);
        let until = Instant::now() + Duration::from_secs(seconds.into());
        while Instant::now() < until {
            if self.heartbeat.elapsed() >= HEARTBEAT {
                self.beat()?;
            }
            let wait = until
                .saturating_duration_since(Instant::now())
                .min(HEARTBEAT.saturating_sub(self.heartbeat.elapsed()));
            if wait.is_zero() {
                continue;
            }
            self.healthy = false;
            let packet = self.transport.receive(wait)?;
            self.healthy = true;
            let Some(packet) = packet else {
                continue;
            };
            reports += 1;
            ensure!(reports <= MAX_REPORTS, "too many QC meter reports");
            ensure!(packet[0] == DEVICE, "unexpected QC meter report ID");
            let Some(msg) = self.fragments.feed(&packet, &mut budget)? else {
                continue;
            };
            if msg.command == IO_METER && Instant::now() >= until {
                break;
            }
            if let Some(levels) = observe(msg.command, &msg.payload, before, &mut samples)? {
                update(Some(&levels));
            }
        }
        Ok(samples)
    }
}

pub(in crate::qc) fn read_meter<T: Transport>(
    device: &mut T,
    seconds: u32,
    update: impl FnMut(Option<&[Option<f64>; 6]>),
) -> Result<Take> {
    connected(device, |session, serial, _| {
        session.catalog(serial)?;
        let before = session.state()?;
        ensure!(!before.preset.is_empty(), "empty QC working grid reply");
        let name = PresetName::decode(before.preset.as_slice())?.name;
        let position = before.pointer.0.index.context("missing QC position")?;
        let scene = SCENES[before.pointer.1 as usize];
        session.meter_subscription(SUBSCRIBE)?;
        let window = session.sample_meters(seconds, &before, update);
        if session.healthy {
            session
                .meter_subscription(UNSUBSCRIBE)
                .context("closing the QC meter stream")?;
        }
        let samples = window?;
        ensure!(
            session.state()? == before,
            "QC selection or grid changed during metering"
        );
        ensure!(
            session.identity()? == serial,
            "QC identity changed during metering"
        );
        samples.finish(seconds, position, name, scene, before.pointer.2)
    })
}
