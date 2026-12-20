//! Bounded transaction. There is no File write, global I/O write, MIDI send,
//! unmute, automatic resend or preset serialization in this controller.
#[cfg(test)]
mod tests;
use super::{Grid, Lists, Observation, Position, Session, State, Transport, connected};
use crate::qc::{
    decode_binary, parse_binary,
    sweep::{
        Outputs, Permit, Plan, Route, Selection, USB_INPUT, USB_OUTPUT, check_midi, scene_index,
    },
    wire::{GRID, POSITION, PRESET, SCENE},
};
use anyhow::{Context, Result, bail, ensure};
use prost::Message;
use serde::Serialize;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

const UPDATE: u32 = 1;
const POLL: Duration = Duration::from_millis(55);
const SETTLE: Duration = Duration::from_secs(4);

/// A missed poll must silence the callback even if the HID read is still
/// blocked. The watchdog can only be renewed by the QC control thread.
pub struct Watchdog {
    epoch: Instant,
    expiry_ms: AtomicU64,
    cancel: Arc<AtomicBool>,
}
impl Watchdog {
    fn new(cancel: Arc<AtomicBool>) -> Self {
        Self {
            epoch: Instant::now(),
            expiry_ms: AtomicU64::new(0),
            cancel,
        }
    }
    fn renew(&self) {
        self.expiry_ms.store(
            self.epoch.elapsed().as_millis() as u64 + 750,
            Ordering::Release,
        );
    }
    pub fn valid(&self) -> bool {
        !self.cancel.load(Ordering::Acquire)
            && (self.epoch.elapsed().as_millis() as u64) < self.expiry_ms.load(Ordering::Acquire)
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Checkpoint {
    Start,
    Original(usize),
    Usb(usize),
    Returned(usize),
    End,
    Unexpected,
}

/// The desktop adapter owns disk, H90 query and ASIO resources. A capture
/// must stop and drop its stream before it returns, on success and failure.
pub trait SweepIo: Send {
    fn checkpoint(&mut self, step: Checkpoint, grid: &[u8]) -> Result<()>;
    fn verify_h90(&mut self, expected: u8) -> Result<()>;
    fn capture(&mut self, index: usize, guard: Arc<Watchdog>) -> Result<()>;
}

#[derive(Serialize)]
pub struct SweepReport {
    pub restored: bool,
    pub rehearsal: bool,
    pub recovery_pass: Option<usize>,
    pub start_grid_sha256: String,
    pub final_grid_sha256: String,
    pub passes: Vec<Readback>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub route_checks: Vec<RouteCheck>,
}

#[derive(Serialize)]
pub struct RouteCheck {
    selected: Selection,
    observed_scene: char,
    original_sha256: String,
    #[serde(flatten)]
    outcome: RouteOutcome,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum RouteOutcome {
    Eligible(Route),
    Unsupported(String),
}

#[derive(Serialize)]
pub struct Readback {
    index: usize,
    selected: Selection,
    route: Route,
    normal_sha256: String,
    usb_sha256: String,
    returned_sha256: String,
    dirty_after_inverse: bool,
    firmware_stamp_on_usb: bool,
    firmware_stamp_after_inverse: bool,
}

#[derive(Message)]
struct Recall {
    #[prost(uint32, tag = "1")]
    action: u32,
    #[prost(uint64, tag = "2")]
    id: u64,
    #[prost(string, tag = "3")]
    folder: String,
    #[prost(uint32, required, tag = "4")]
    position: u32,
    #[prost(bool, required, tag = "5")]
    factory: bool,
}
#[derive(Message)]
struct Scene {
    #[prost(uint32, tag = "1")]
    action: u32,
    #[prost(uint64, tag = "2")]
    id: u64,
    #[prost(uint32, required, tag = "3")]
    scene: u32,
}

pub(in crate::qc::wire::session) fn scene_request(id: u64, scene: u32) -> Vec<u8> {
    Scene {
        action: UPDATE,
        id,
        scene,
    }
    .encode_to_vec()
}
#[derive(Message)]
struct Patch {
    #[prost(uint32, tag = "1")]
    action: u32,
    #[prost(uint64, tag = "2")]
    id: u64,
    #[prost(message, required, tag = "3")]
    preset: Lane,
}
#[derive(Message)]
struct Lane {
    #[prost(message, required, tag = "11")]
    chain: Endpoint,
}
#[derive(Message)]
struct Endpoint {
    #[prost(uint32, optional, tag = "1")]
    input: Option<u32>,
    #[prost(uint32, optional, tag = "2")]
    output: Option<u32>,
    #[prost(uint32, required, tag = "14")]
    row: u32,
}

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Output,
    Input,
    ClearInput,
    ClearOutput,
}

impl Step {
    fn patch(self, route: &Route, id: u64) -> Patch {
        let (row, input, output) = match self {
            Self::Output => (route.output_row, None, Some(u32::from(USB_OUTPUT))),
            Self::Input => (route.input_row, Some(u32::from(USB_INPUT)), None),
            Self::ClearInput => (route.input_row, Some(1), None),
            Self::ClearOutput => (route.output_row, None, Some(19)),
        };
        Patch {
            action: UPDATE,
            id,
            preset: Lane {
                chain: Endpoint {
                    input,
                    output,
                    row: row - 1,
                },
            },
        }
    }
}

impl<T: Transport> Session<'_, T> {
    fn confirm(&mut self, state: &State) -> Result<()> {
        let grid: Grid = self.request(PRESET)?;
        ensure!(
            grid.preset == state.preset && self.current()? == state.pointer,
            "QC selection, scene, dirty state or grid changed"
        );
        Ok(())
    }

    fn guard_outputs(&mut self, outputs: &Outputs) -> Result<()> {
        ensure!(
            &self.outputs()? == outputs,
            "QC mute or physical connection changed"
        );
        Ok(())
    }

    fn poll_state(&mut self, mut settled: impl FnMut(&State) -> Result<bool>) -> Result<State> {
        let start = Instant::now();
        loop {
            thread::sleep(POLL);
            let state = self.state()?;
            if settled(&state)? {
                return Ok(state);
            }
            ensure!(
                start.elapsed() < SETTLE,
                "QC did not settle after the requested change"
            );
        }
    }

    fn change_port(
        &mut self,
        step: Step,
        route: &Route,
        previous: &State,
        outputs: &Outputs,
    ) -> Result<State> {
        let (expected, dirty) = match step {
            Step::Output | Step::ClearInput => (&route.output_only, true),
            Step::Input => (&route.usb, true),
            Step::ClearOutput => (&route.original, false),
        };
        self.confirm(previous)?;
        if matches!(step, Step::Output | Step::Input) {
            self.guard_outputs(outputs)?;
        }
        self.id += 1;
        self.send(GRID, &step.patch(route, self.id).encode_to_vec())?;
        // Firmware can briefly report the old dirty bit, including on inverse.
        // Let the lane graph settle while checking the pointer and keeping the
        // session online. Poll only reads. Never replay the Grid command.
        let start = Instant::now();
        let mut last = None;
        let mut consecutive = 0;
        loop {
            thread::sleep(POLL);
            let pointer = self.current()?;
            ensure!(
                pointer.0 == previous.pointer.0 && pointer.1 == previous.pointer.1,
                "unexpected QC selection after lane change"
            );
            consecutive = if last == Some(pointer.2) {
                consecutive + 1
            } else {
                1
            };
            last = Some(pointer.2);
            ensure!(
                start.elapsed() < SETTLE,
                "QC lane update did not settle (dirty flag {}, expected edited grid {})",
                pointer.2,
                dirty
            );
            if consecutive < 2
                || start.elapsed() < Duration::from_millis(360)
                || dirty && !pointer.2
            {
                continue;
            }
            let grid: Grid = self.request(PRESET)?;
            let next = self.current()?;
            ensure!(
                next.0 == pointer.0 && next.1 == pointer.1,
                "position changed during QC lane update"
            );
            if grid.preset == previous.preset || next.2 != pointer.2 {
                continue;
            }
            ensure!(
                Route::matches(expected, &grid.preset)?,
                "QC changed more than the requested lane endpoint"
            );
            let state = State {
                pointer,
                preset: grid.preset,
            };
            self.confirm(&state)?;
            return Ok(state);
        }
    }
}

fn pointer(lists: &Lists, selected: &Selection) -> Result<Position> {
    let (key, list) = lists
        .iter()
        .find(|(_, list)| list.name == selected.setlist)
        .context("no matching live QC folder")?;
    ensure!(
        list.slots
            .get(selected.position as usize)
            .and_then(Option::as_ref)
            == Some(&selected.name),
        "live QC record no longer matches"
    );
    Ok(Position {
        folder: key.clone(),
        index: Some(selected.position),
        factory: list.factory,
        ..Default::default()
    })
}

struct Controller<'a, 't, T, I> {
    session: &'a mut Session<'t, T>,
    plan: &'a Plan,
    before: &'a Observation,
    current: State,
    // A failure part way through an inverse must never fall through into
    // a recall just because the last observed USB grid still matches.
    route_pending: bool,
    io: &'a mut I,
    cancel: Arc<AtomicBool>,
}

impl<T: Transport, I: SweepIo> Controller<'_, '_, T, I> {
    fn guard(&mut self) -> Result<()> {
        ensure!(!self.cancel.load(Ordering::Acquire), "sweep cancelled");
        self.session.guard_outputs(&self.plan.inventory.outputs)?;
        self.session.confirm(&self.current)
    }

    // The QC stays responsive while the separate adapter opens a driver,
    // captures a full DI or checks the H90. Always join before undoing routes.
    fn watch(
        &mut self,
        task: impl FnOnce(&mut I, Arc<Watchdog>) -> Result<()> + Send,
    ) -> Result<()> {
        self.guard()?;
        let watch = Arc::new(Watchdog::new(self.cancel.clone()));
        watch.renew();
        let io = &mut *self.io;
        thread::scope(|scope| {
            let lease = watch.clone();
            let worker = scope.spawn(move || task(io, lease));
            let poll = (|| {
                while !worker.is_finished() {
                    thread::sleep(POLL);
                    ensure!(watch.valid(), "QC watchdog expired or cancelled");
                    self.session.guard_outputs(&self.plan.inventory.outputs)?;
                    self.session.confirm(&self.current)?;
                    ensure!(watch.valid(), "QC watchdog expired or cancelled");
                    watch.renew();
                }
                Ok(())
            })();
            watch.expiry_ms.store(0, Ordering::Release);
            let result = worker
                .join()
                .map_err(|_| anyhow::anyhow!("sweep adapter stopped unexpectedly"))?;
            poll?;
            result
        })?;
        self.guard()
    }

    fn h90(&mut self) -> Result<()> {
        if let Some(slot) = self.plan.isolation.h90_slot {
            self.watch(move |io, _| io.verify_h90(slot))?;
        }
        Ok(())
    }

    fn select(&mut self, selected: &Selection, returning: bool) -> Result<()> {
        ensure!(
            !self.route_pending,
            "temporary route restoration is pending"
        );
        let target = pointer(&self.before.lists, selected)?;
        let scene = scene_index(selected.scene)?;
        let session = &mut self.session;
        session.confirm(&self.current)?;
        session.guard_outputs(&self.plan.inventory.outputs)?;
        if self.current.pointer.0 != target
            || self.current.pointer.2
            || (returning && self.current.preset != self.before.state.preset)
        {
            // The only dirty state admitted here is a verified byte-exact
            // inverse. The initial inventory and new recalls must be clean.
            if !returning {
                ensure!(!self.cancel.load(Ordering::Acquire), "sweep cancelled");
            }
            let old = &self.current;
            session.id += 1;
            let cmd = Recall {
                action: UPDATE,
                id: session.id,
                folder: target.folder.clone(),
                position: selected.position,
                factory: target.factory,
            };
            session.send(POSITION, &cmd.encode_to_vec())?;
            self.current = session
                .poll_state(|s| {
                    if s == old {
                        return Ok(false);
                    }
                    ensure!(s.pointer.0 == target, "unexpected QC recall position");
                    if s.pointer.2
                        || s.preset == old.preset
                            && old.pointer.0 != target
                            && decode_binary(&s.preset)?.name != selected.name
                    {
                        return Ok(false);
                    }
                    ensure!(
                        decode_binary(&s.preset)?.name == selected.name,
                        "recalled QC name disagrees with directory"
                    );
                    Ok(true)
                })
                .context("QC recall readback")?;
        }
        match parse_binary(&self.current.preset) {
            Ok(snapshot) => check_midi(&snapshot, self.plan.isolation)?,
            Err(_) if self.plan.check_routes && !returning => {
                crate::qc::sweep::check_silent_grid(&self.current.preset, &selected.name)?;
            }
            Err(error) => return Err(error),
        }
        // A selection check can inspect all eight scenes from the original
        // grid. Do not switch scenes merely to reject a candidate.
        if self.plan.check_routes && !returning {
            ensure!(
                self.current.pointer.0 == target && !self.current.pointer.2,
                "unverified QC route check selection"
            );
            return session.confirm(&self.current);
        }
        if self.current.pointer.1 != scene {
            session.confirm(&self.current)?;
            session.guard_outputs(&self.plan.inventory.outputs)?;
            if !returning {
                ensure!(!self.cancel.load(Ordering::Acquire), "sweep cancelled");
            }
            session.id += 1;
            session.send(SCENE, &scene_request(session.id, scene))?;
            self.current = session.poll_state(|s| {
                ensure!(
                    s.pointer.0 == target && s.preset == self.current.preset && !s.pointer.2,
                    "unexpected QC grid change during scene selection"
                );
                ensure!(
                    s.pointer.1 == self.current.pointer.1 || s.pointer.1 == scene,
                    "unexpected scene"
                );
                Ok(s.pointer.1 == scene)
            })?;
        }
        ensure!(
            self.current.pointer == (target, scene, false),
            "selected QC state could not be verified"
        );
        session.confirm(&self.current)
    }
}

impl<T: Transport, I: SweepIo> Controller<'_, '_, T, I> {
    fn restore_route(&mut self, route: &Route, attempted: Option<Step>) -> Result<()> {
        // Never overwrite an unrecognized edit or another user's selection.
        // A failed transport is not a license to reconnect and try again.
        ensure!(self.session.healthy, "QC transport lost");
        let outputs = &self.plan.inventory.outputs;
        let mut observed = self.session.state()?;
        ensure!(
            observed.pointer.0 == self.current.pointer.0
                && observed.pointer.1 == self.current.pointer.1,
            "QC selection changed externally"
        );
        if attempted == Some(Step::Input) && Route::matches(&route.usb, &observed.preset)? {
            ensure!(observed.pointer.2, "USB grid is unexpectedly clean");
            observed = self
                .session
                .change_port(Step::ClearInput, route, &observed, outputs)?;
        }
        if attempted.is_some() && Route::matches(&route.output_only, &observed.preset)? {
            ensure!(observed.pointer.2, "partial USB grid is unexpectedly clean");
            observed = self
                .session
                .change_port(Step::ClearOutput, route, &observed, outputs)?;
        }
        ensure!(
            observed.preset == route.original
                || attempted.is_some() && Route::matches(&route.original, &observed.preset)?,
            "QC contains an unrelated edit. Refusing to discard it"
        );
        self.current = observed;
        self.route_pending = false;
        Ok(())
    }

    fn select_and_archive(&mut self, index: usize, selected: &Selection) -> Result<()> {
        self.guard()?;
        self.select(selected, false)?;
        self.io
            .checkpoint(Checkpoint::Original(index), &self.current.preset)
    }

    fn check_route(&mut self, index: usize, selected: &Selection) -> Result<RouteCheck> {
        self.select_and_archive(index, selected)?;
        self.h90()?;
        self.guard()?;
        // Only the offline signal-path analysis may reject one candidate
        // without stopping the whole check. No endpoint commands or ASIO.
        let outcome = match Route::plan(&self.current.preset, selected.scene, self.plan.isolation) {
            Ok(route) => RouteOutcome::Eligible(route),
            Err(error) => RouteOutcome::Unsupported(format!("{error:#}")),
        };
        Ok(RouteCheck {
            selected: selected.clone(),
            observed_scene: crate::qc::SCENES[self.current.pointer.1 as usize],
            original_sha256: crate::digest(&self.current.preset),
            outcome,
        })
    }

    fn pass(&mut self, index: usize, selected: &Selection) -> Result<Readback> {
        self.select_and_archive(index, selected)?;
        let route = Route::plan(&self.current.preset, selected.scene, self.plan.isolation)?;
        self.h90()?;
        let mut attempted = None;
        let mut usb_readback = Vec::new();
        let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<()> {
            self.guard()?;
            let outputs = &self.plan.inventory.outputs;
            attempted = Some(Step::Output);
            self.route_pending = true;
            self.current = self
                .session
                .change_port(Step::Output, &route, &self.current, outputs)
                .context("selecting USB output")?;
            self.guard()?;
            attempted = Some(Step::Input);
            self.current = self
                .session
                .change_port(Step::Input, &route, &self.current, outputs)
                .context("selecting USB input")?;
            usb_readback = self.current.preset.clone();
            self.io
                .checkpoint(Checkpoint::Usb(index), &self.current.preset)?;
            self.guard()?;
            if !self.plan.rehearse {
                self.watch(move |io, guard| io.capture(index, guard))?;
            }
            self.guard()
        }))
        .unwrap_or_else(|_| Err(anyhow::anyhow!("pass interrupted unexpectedly")));
        let restore = self.restore_route(&route, attempted);
        if let Err(error) = restore {
            bail!(
                "{}endpoint restoration unverified: {error:#}",
                run.err().map(|e| format!("{e:#}. ")).unwrap_or_default()
            );
        }
        self.io
            .checkpoint(Checkpoint::Returned(index), &self.current.preset)?;
        run?;
        self.guard()?;
        Ok(Readback {
            index: index + 1,
            selected: selected.clone(),
            normal_sha256: crate::digest(&route.original),
            usb_sha256: crate::digest(&usb_readback),
            firmware_stamp_on_usb: route.usb != usb_readback,
            firmware_stamp_after_inverse: route.original != self.current.preset,
            returned_sha256: crate::digest(&self.current.preset),
            dirty_after_inverse: self.current.pointer.2,
            route,
        })
    }

    fn finish(&mut self, serial: &str) -> Result<String> {
        ensure!(self.session.healthy, "QC connection unavailable");
        self.select(&self.plan.inventory.current, true)?;
        ensure!(
            self.current == self.before.state,
            "QC starting grid or selection differs"
        );
        // Cancellation stops all passes. It must not cancel the final checks.
        self.cancel = Arc::new(AtomicBool::new(false));
        self.h90()?;
        let after = self.session.inventory(serial)?;
        ensure!(
            after.inventory == self.before.inventory && after.state == self.before.state,
            "final QC inventory, mutes or grid differ from the starting observation"
        );
        self.io.checkpoint(Checkpoint::End, &after.state.preset)?;
        Ok(after.inventory.grid)
    }
}

/// Resume only the inverse of a recognized, interrupted sweep. The archived
/// grid constrains what may be undone and is never sent to the QC.
fn recover<T: Transport, I: SweepIo>(
    session: &mut Session<'_, T>,
    serial: &str,
    mut observed: Observation,
    plan: &Plan,
    io: &mut I,
    cancel: Arc<AtomicBool>,
) -> Result<SweepReport> {
    let (index, start, original) = plan.recovery.as_ref().context("missing recovery plan")?;
    let selected = &plan.passes[*index];
    let mut expected = plan.inventory.clone();
    expected.current = selected.clone();
    expected.grid = crate::digest(&observed.state.preset);
    expected.dirty = !plan.check_routes;
    ensure!(
        expected == observed.inventory,
        "recovery requires the same QC, setlists, mutes, selection and expected dirty state"
    );
    expected.outputs.guard(plan.isolation)?;
    let inverse = if plan.check_routes {
        ensure!(
            *original == observed.state.preset,
            "interrupted route check grid changed. Refusing recall"
        );
        None
    } else {
        let route = Route::plan(original, selected.scene, plan.isolation)?;
        let step = if Route::matches(&route.usb, &observed.state.preset)? {
            Step::Input
        } else {
            ensure!(
                Route::matches(&route.output_only, &observed.state.preset)?,
                "working grid has changes beyond the temporary route. Refusing recovery"
            );
            Step::Output
        };
        Some((route, step))
    };
    let destination = &plan.inventory.current;
    let initial = State {
        pointer: (
            pointer(&observed.lists, destination)?,
            scene_index(destination.scene)?,
            false,
        ),
        preset: start.clone(),
    };
    let current = std::mem::replace(&mut observed.state, initial);
    observed.inventory = plan.inventory.clone();
    io.checkpoint(Checkpoint::Start, &current.preset)?;
    let mut c = Controller {
        session,
        plan,
        before: &observed,
        current,
        route_pending: inverse.is_some(),
        io,
        cancel,
    };
    c.guard()?;
    c.h90()?;
    let returned = if let Some((route, step)) = inverse {
        c.restore_route(&route, Some(step))?;
        c.io.checkpoint(Checkpoint::Returned(*index), &c.current.preset)
    } else {
        Ok(())
    };
    let final_grid_sha256 = c.finish(serial)?;
    returned.context("QC restored but could not archive the lane restore")?;
    Ok(SweepReport {
        restored: true,
        rehearsal: !plan.check_routes,
        recovery_pass: Some(index + 1),
        start_grid_sha256: plan.inventory.grid.clone(),
        final_grid_sha256,
        passes: Vec::new(),
        route_checks: Vec::new(),
    })
}

/// Run only after offline review. All observed state is freshly bound before
/// any command. Recovery has no forward route or audio step.
pub fn run_sweep<T: Transport, I: SweepIo>(
    transport: &mut T,
    permit: Permit,
    io: &mut I,
    cancel: Arc<AtomicBool>,
) -> Result<SweepReport> {
    let plan = permit.0;
    connected(transport, |session, serial, _| {
        session.catalog(serial)?;
        let before = session.inventory(serial)?;
        if plan.recovery.is_some() {
            return recover(session, serial, before, &plan, io, cancel)
                .context("recovery incomplete. Keep monitors isolated and inspect the QC");
        }
        ensure!(
            plan.inventory == before.inventory,
            "QC device, preset, folders, grid, mutes or connections differ from the reviewed inventory"
        );
        before.inventory.outputs.guard(plan.isolation)?;
        io.checkpoint(Checkpoint::Start, &before.state.preset)?;
        let mut control = Controller {
            session,
            plan: &plan,
            before: &before,
            current: before.state.clone(),
            route_pending: false,
            io,
            cancel,
        };
        control.guard()?;
        control.h90()?;
        let mut route_checks = Vec::new();
        let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if plan.check_routes {
                for (index, selected) in plan.passes.iter().enumerate() {
                    route_checks.push(
                        control
                            .check_route(index, selected)
                            .with_context(|| format!("QC route check {} incomplete", index + 1))?,
                    );
                }
                return Ok(Vec::new());
            }
            plan.passes
                .iter()
                .enumerate()
                .map(|(index, selected)| {
                    control
                        .pass(index, selected)
                        .with_context(|| format!("QC pass {} incomplete", index + 1))
                })
                .collect::<Result<Vec<_>>>()
        }))
        .unwrap_or_else(|_| Err(anyhow::anyhow!("QC sweep interrupted unexpectedly")));
        let final_grid_sha256 = match control.finish(serial) {
            Ok(hash) => hash,
            Err(error) => {
                if control.session.healthy
                    && let Ok(grid) = control.session.state()
                {
                    let _ = control.io.checkpoint(Checkpoint::Unexpected, &grid.preset);
                }
                bail!(
                    "{}restoration unverified: {error:#}. Keep monitors isolated. Inspect the QC before changing anything. Do not repeat the sweep",
                    run.err().map(|e| format!("{e:#}. ")).unwrap_or_default()
                );
            }
        };
        Ok(SweepReport {
            restored: true,
            rehearsal: plan.rehearse && !plan.check_routes,
            recovery_pass: None,
            start_grid_sha256: before.inventory.grid.clone(),
            final_grid_sha256,
            passes: run.context("sweep stopped. Verified return to the starting QC state")?,
            route_checks,
        })
    })
}
