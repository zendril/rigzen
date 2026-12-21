//! Native, exclusive QC control for a bounded level comparison. IOSettings
//! and File are read-only here. Folder keys never come from command-line text.
use super::{Grid, Position, READ, Request, Session, Transport, connected, directory};
use crate::qc::{
    sweep::{Inventory, Outputs, Port, Selection, Setlist},
    wire::{FILE, PRESET},
};
use anyhow::{Context, Result, ensure};
use prost::Message;
use std::collections::BTreeMap;

const IO_SETTINGS: u16 = 3;
type Lists = BTreeMap<String, Setlist>;
type Pointer = (Position, u32, bool);

#[derive(Message)]
struct Settings {
    #[prost(message, optional, tag = "3")]
    ports: Option<Ports>,
    #[prost(bool, optional, tag = "4")]
    xlr_linked: Option<bool>,
    #[prost(bool, optional, tag = "5")]
    trs_linked: Option<bool>,
}
#[derive(Message)]
struct Ports {
    #[prost(message, repeated, tag = "2")]
    outputs: Vec<Port>,
    #[prost(message, optional, tag = "3")]
    phones: Option<Phones>,
}
#[derive(Message)]
struct Phones {
    #[prost(bool, optional, tag = "3")]
    plugged: Option<bool>,
}

#[derive(Clone, PartialEq)]
pub(super) struct State {
    pub(super) pointer: Pointer,
    pub(super) preset: Vec<u8>,
}
struct Observation {
    inventory: Inventory,
    state: State,
    lists: Lists,
}

impl<T: Transport> Session<'_, T> {
    pub(super) fn outputs(&mut self) -> Result<Outputs> {
        let reply: Settings = self
            .request(IO_SETTINGS)
            .context("reading QC output mutes")?;
        let ports = reply.ports.context("missing QC port settings")?;
        Ok(Outputs {
            xlr_linked: reply.xlr_linked,
            trs_linked: reply.trs_linked,
            headphones_plugged: ports.phones.and_then(|p| p.plugged),
            ports: ports.outputs,
        })
    }

    fn setlists(&mut self) -> Result<Lists> {
        use directory::SweepEntry;
        self.id += 1;
        let query = Request {
            action: READ,
            id: self.id,
        };
        self.send(FILE, &query.encode_to_vec())?;
        let mut lists = Lists::new();
        self.receive(FILE, self.id, |payload| {
            match directory::sweep_folder(payload)? {
                SweepEntry::Setlist(key, list) => {
                    ensure!(lists.len() < 64, "too many QC setlists");
                    ensure!(
                        lists.insert(key, list).is_none(),
                        "duplicate QC setlist key"
                    );
                }
                // The preset catalog precedes IRs and captures.
                SweepEntry::OtherCatalog if !lists.is_empty() => return Ok(Some(())),
                _ => {}
            }
            Ok(None)
        })
        .context("reading QC setlists")?;
        Ok(lists)
    }

    pub(super) fn state(&mut self) -> Result<State> {
        let pointer = self.current()?;
        let a: Grid = self.request(PRESET)?;
        let next = self.current()?;
        ensure!(
            pointer.0 == next.0 && pointer.1 == next.1,
            "QC position or scene changed during grid read"
        );
        ensure!(
            pointer.2 == next.2,
            "QC dirty flag changed during grid read"
        );
        let b: Grid = self.request(PRESET)?;
        ensure!(
            a.preset == b.preset && pointer == self.current()?,
            "QC grid or selection changed"
        );
        Ok(State {
            pointer,
            preset: a.preset,
        })
    }

    fn inventory(&mut self, serial: &str) -> Result<Observation> {
        let outputs = self.outputs()?;
        let before = self.current()?;
        let lists = self.setlists()?;
        let state = self.state()?;
        ensure!(
            before == state.pointer,
            "selection changed while reading inventory"
        );
        let (p, scene, dirty) = &state.pointer;
        let list = lists
            .get(&p.folder)
            .context("current QC setlist is unsupported")?;
        let position = p.index.context("missing QC slot")?;
        let snapshot = crate::qc::decode_binary(&state.preset)?;
        ensure!(
            p.factory == list.factory
                && !snapshot.name.is_empty()
                && list.slots.get(position as usize).and_then(Option::as_ref)
                    == Some(&snapshot.name),
            "current QC position and grid disagree"
        );
        ensure!(
            outputs == self.outputs()?,
            "QC port settings changed during inspection"
        );
        ensure!(
            self.identity()? == serial,
            "QC device changed during inspection"
        );
        let inventory = Inventory {
            version: 1,
            device: crate::digest(&serde_json::to_vec(&("qc-device-v1", serial))?),
            grid: crate::digest(&state.preset),
            current: Selection {
                setlist: list.name.clone(),
                position,
                scene: crate::qc::SCENES[*scene as usize],
                name: snapshot.name,
            },
            dirty: *dirty,
            outputs,
            setlists: lists.values().cloned().collect(),
        };
        Ok(Observation {
            inventory,
            state,
            lists,
        })
    }
}

/// Read a private catalog and a stable working grid without recalling any slot.
pub fn inspect_sweep(transport: &mut impl Transport) -> Result<(Inventory, Vec<u8>)> {
    connected(transport, |session, serial, _| {
        session.catalog(serial)?;
        let observation = session.inventory(serial)?;
        Ok((observation.inventory, observation.state.preset))
    })
}

mod control;
pub(super) use control::scene_request;
pub use control::{Checkpoint, SweepIo, SweepReport, Watchdog, run_sweep};
