//! Private QC inventory and offline planning for guarded level comparisons.
//! No raw device or folder keys leave the exclusive session.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub mod audit;
mod route;
pub(crate) use route::{Route, USB_INPUT, USB_OUTPUT, check_midi};

/// A clean selection can still be identified when a parameter in the
/// recalled grid cannot be projected. Never route it or permit unknown MIDI.
pub(crate) fn check_silent_grid(data: &[u8], name: &str) -> Result<()> {
    let preset = super::decode_binary(data)?;
    ensure!(preset.name == name, "unexpected QC grid name");
    ensure!(
        preset
            .midi_messages
            .iter()
            .chain(&preset.midi_messages_general)
            .chain(&preset.midi_messages_general_v2)
            .all(|m| m.kind == 0),
        "unsupported MIDI on a selection-only grid"
    );
    Ok(())
}

fn position(bank: u8, slot: char) -> Result<u8> {
    ensure!((1..=32).contains(&bank), "expected bank 1 through 32");
    ensure!(super::SCENES.contains(&slot), "expected slot A through H");
    Ok((bank - 1) * 8 + (slot as u8 - b'A'))
}

pub(crate) fn scene_index(scene: char) -> Result<u32> {
    ensure!(super::SCENES.contains(&scene), "expected scene A through H");
    Ok(u32::from(scene) - u32::from('A'))
}

/// Pure preview of the documented MIDI mapping. The live sweep uses native
/// setlist keys instead. A MIDI folder number never identifies a device.
pub fn recall_plan(
    setlist: u8,
    bank: u8,
    slot: char,
    scene: Option<char>,
    channel: u8,
) -> Result<Value> {
    ensure!(setlist <= 12, "expected setlist 0 through 12");
    ensure!(
        (1..=16).contains(&channel),
        "expected MIDI channel 1 through 16"
    );
    let index = position(bank, slot)?;
    let cc = 0xb0 | (channel - 1);
    let pc = 0xc0 | (channel - 1);
    let mut messages = vec![
        vec![cc, 0, index / 128],
        vec![cc, 32, setlist],
        vec![pc, index % 128],
    ];
    if let Some(scene) = scene {
        messages.push(vec![cc, 43, scene_index(scene)? as u8]);
    }
    Ok(json!({
        "device_opened":false, "setlist":setlist, "bank":bank, "slot":slot,
        "position":index, "scene":scene, "channel":channel, "midi_bytes":messages,
        "verified":false
    }))
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub struct Inventory {
    pub(crate) version: u8,
    pub(crate) device: String,
    pub(crate) grid: String,
    pub(crate) current: Selection,
    pub(crate) dirty: bool,
    pub(crate) outputs: Outputs,
    pub(crate) setlists: Vec<Setlist>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct Selection {
    pub setlist: String,
    pub position: u32,
    pub scene: char,
    pub name: String,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct Setlist {
    pub name: String,
    pub factory: bool,
    pub key_hash: String,
    pub directory_hash: String,
    pub slots: Vec<Option<String>>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct Outputs {
    pub xlr_linked: Option<bool>,
    pub trs_linked: Option<bool>,
    pub headphones_plugged: Option<bool>,
    pub ports: Vec<Port>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, prost::Message)]
#[serde(deny_unknown_fields)]
pub(crate) struct Port {
    #[prost(uint32, optional, tag = "1")]
    pub id: Option<u32>,
    #[prost(bool, optional, tag = "4")]
    pub muted: Option<bool>,
    #[prost(bool, optional, tag = "5")]
    pub plugged: Option<bool>,
}

impl Inventory {
    /// Show the operator the starting state without printing private identities.
    pub fn summary(&self) -> Value {
        let lists = self
            .setlists
            .iter()
            .map(|list| {
                json!({
                    "name":list.name, "factory":list.factory,
                    "occupied":list.slots.iter().flatten().count(),
                })
            })
            .collect::<Vec<_>>();
        json!({
            "source":"observed_working_grid", "current":self.current, "dirty":self.dirty,
            "outputs":self.outputs, "setlists":lists
        })
    }
}

/// Physical isolation declarations. They never authorize a mute or gain write.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Isolation {
    pub xlr_disconnected: bool,
    pub headphones_off: bool,
    pub h90_slot: Option<u8>,
}

impl Outputs {
    pub(crate) fn guard(&self, isolation: Isolation) -> Result<()> {
        // Full-size 4.1.0 reports the linked pairs separately from the
        // individual sockets. The individual mute flags can be false even
        // while the linked pair is muted. Never treat null as muted.
        let ids = self
            .ports
            .iter()
            .filter_map(|p| p.id)
            .collect::<BTreeSet<_>>();
        ensure!(
            self.ports.len() == 8 && ids == BTreeSet::from([1, 2, 4, 5, 6, 7, 8, 9]),
            "unrecognized QC output configuration"
        );
        let muted = |id| {
            self.ports
                .iter()
                .any(|p| p.id == Some(id) && p.muted == Some(true))
        };
        ensure!(
            self.trs_linked == Some(true) && muted(2),
            "keep linked QC outputs 3/4 muted"
        );
        let pair_muted = match self.xlr_linked {
            Some(true) => muted(1),
            Some(false) => muted(4) && muted(5),
            None => false,
        };
        ensure!(
            pair_muted
                || (isolation.xlr_disconnected
                    && !self
                        .ports
                        .iter()
                        .any(|p| matches!(p.id, Some(1 | 4 | 5)) && p.plugged == Some(true))),
            "mute outputs 1/2 or confirm they are physically disconnected"
        );
        ensure!(
            self.headphones_plugged == Some(false) || isolation.headphones_off,
            "QC headphone isolation is unconfirmed. Disconnect headphones or confirm they cannot play"
        );
        Ok(())
    }
}

/// Execution is only available for a freshly rebound, locally reviewed plan.
/// No deserializer or raw-message escape hatch.
pub struct Plan {
    pub(crate) inventory: Inventory,
    pub(crate) passes: Vec<Selection>,
    pub(crate) isolation: Isolation,
    pub(crate) rehearse: bool,
    pub(crate) check_routes: bool,
    pub(crate) recovery: Option<(usize, Vec<u8>, Vec<u8>)>,
    preview: Value,
    id: String,
}

pub struct Permit(pub(crate) Plan);

impl Selection {
    fn label(&self) -> String {
        format!(
            "{}{} {} · {}",
            self.position / 8 + 1,
            super::SCENES[(self.position % 8) as usize],
            self.scene,
            self.name
        )
    }
}

impl Inventory {
    fn resolve(&self, list: &str, position: u32, scene: char) -> Result<Selection> {
        scene_index(scene)?;
        let folder = self
            .setlists
            .iter()
            .find(|s| s.name == list)
            .context("setlist is absent from the inventory")?;
        let name = folder
            .slots
            .get(position as usize)
            .and_then(Option::as_ref)
            .context("empty or invalid QC slot")?;
        ensure!(
            !name.trim().is_empty() && !name.chars().any(char::is_control),
            "invalid preset name"
        );
        Ok(Selection {
            setlist: list.into(),
            position,
            scene,
            name: name.clone(),
        })
    }

    fn target(&self, input: &str) -> Result<Selection> {
        let format = "use SETLIST:BANKSLOT:SCENE, for example Studio:1A:A";
        let (head, scene) = input.rsplit_once(':').context(format)?;
        let (list, slot) = head.rsplit_once(':').context(format)?;
        let letter = slot.chars().last().context(format)?;
        let bank = slot.strip_suffix(letter).context(format)?;
        ensure!(
            bank.len() <= 2 && !bank.starts_with('0') && bank.bytes().all(|b| b.is_ascii_digit()),
            "{format}"
        );
        let index = position(bank.parse().context(format)?, letter)?;
        self.resolve(list, u32::from(index), scene.parse().context(format)?)
    }

    fn validate(&self, grid: &[u8]) -> Result<()> {
        ensure!(
            self.version == 1 && (1..=64).contains(&self.setlists.len()) && !self.dirty,
            "expected a clean, supported QC inventory. Save or discard any edits yourself"
        );
        let hash = |s: &str| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit());
        ensure!(
            hash(&self.device) && self.grid == crate::digest(grid),
            "inventory/grid mismatch"
        );
        let mut names = BTreeSet::new();
        let mut keys = BTreeSet::new();
        for s in &self.setlists {
            ensure!(
                s.slots.len() == 256
                    && !s.name.trim().is_empty()
                    && !s.name.chars().any(char::is_control)
                    && names.insert(&s.name)
                    && hash(&s.key_hash)
                    && hash(&s.directory_hash)
                    && keys.insert(&s.key_hash),
                "invalid or ambiguous QC setlist"
            );
        }
        let c = &self.current;
        ensure!(
            self.resolve(&c.setlist, c.position, c.scene)? == *c
                && super::parse_binary(grid)?.name == c.name,
            "QC selection and grid disagree"
        );
        Ok(())
    }
}

impl Plan {
    pub fn prepare(
        inventory: &[u8],
        grid: &[u8],
        passes: &[String],
        signal: &crate::audio::Plan,
        isolation: Isolation,
        rehearse: bool,
    ) -> Result<Self> {
        crate::check_size(inventory)?;
        let inventory: Inventory = serde_json::from_slice(inventory)?;
        inventory.validate(grid)?;
        inventory.outputs.guard(isolation)?;
        let start = super::parse_binary(grid)?;
        check_midi(&start, isolation)?;
        ensure!(
            isolation.h90_slot.is_none_or(|n| (1..=99).contains(&n)),
            "invalid H90 slot"
        );
        ensure!(
            (2..=crate::audio::MAX_PASSES).contains(&passes.len()),
            "provide 2 to 8 passes"
        );
        let passes = passes
            .iter()
            .map(|p| inventory.target(p))
            .collect::<Result<Vec<_>>>()?;
        let labels = passes.iter().map(Selection::label).collect::<Vec<_>>();
        crate::audio::validate_labels(&labels)?;
        let current_route = passes
            .iter()
            .find(|p| **p == inventory.current)
            .map(|p| Route::plan(grid, p.scene, isolation))
            .transpose()?;
        let preview = json!({
            "format":"rigzen.qc-sweep.v1", "device_opened":false,
            "inventory_sha256":crate::digest(&serde_json::to_vec(&inventory)?),
            "return_to":inventory.current, "outputs":inventory.outputs,
            "passes":passes, "signal":signal, "isolation":isolation,
            "routing":"USB 5 to stereo USB 7/8 only", "rehearse":rehearse,
            "transport":"QC HID 4.1.0", "save":false,
            "current_pass_route":current_route,
            "checks_at_recall":"Read and validate each grid before any endpoint change. A preset can send its own MIDI on recall.",
        });
        let id = crate::digest(&serde_json::to_vec(&preview)?);
        Ok(Self {
            inventory,
            passes,
            isolation,
            rehearse,
            check_routes: false,
            recovery: None,
            preview,
            id,
        })
    }

    /// Limit a silent plan to recall and inspection. Give it a separate ID
    /// so a route check can never authorize a rehearsal or a measurement.
    pub fn check_routes_only(mut self) -> Result<Self> {
        ensure!(
            self.rehearse && !self.check_routes && self.recovery.is_none(),
            "a route check requires a fresh silent plan"
        );
        self.check_routes = true;
        self.preview["format"] = json!("rigzen.qc-route-check.v1");
        self.preview["rehearse"] = json!(false);
        self.preview["playback"] = json!(false);
        self.preview["routing"] = json!("Recall and inspect only. No lane changes.");
        self.id = crate::digest(&serde_json::to_vec(&self.preview)?);
        Ok(self)
    }

    /// Rebind a stopped run. This permit only accepts one specific pass.
    /// A route check may restore a clean selection but never any endpoints.
    pub fn recovery(
        mut self,
        journal: &[u8],
        start: &[u8],
        index: usize,
        original: &[u8],
    ) -> Result<Self> {
        crate::check_size(journal)?;
        ensure!(
            self.recovery.is_none()
                && serde_json::from_slice::<Value>(journal)? == self.preview()
                && crate::digest(start) == self.inventory.grid,
            "stopped sweep and reviewed inputs differ"
        );
        let selected = self
            .passes
            .get(index)
            .context("recovery pass outside the sweep")?;
        let route = if self.check_routes {
            ensure!(
                selected != &self.inventory.current,
                "cannot return from the starting selection"
            );
            check_silent_grid(original, &selected.name)?;
            None
        } else {
            ensure!(
                super::parse_binary(original)?.name == selected.name
                    && (*selected != self.inventory.current || start == original),
                "recovery pass grid mismatch"
            );
            Some(Route::plan(original, selected.scene, self.isolation)?)
        };
        self.preview = json!({
            "format":"rigzen.restore-sweep.v1","device_opened":false,"playback":false,"save":false,
            "sweep_id":self.id, "pass":index+1,"selected":selected,"route":route,
            "original_sha256":crate::digest(original), "return_to":self.inventory.current,
            "isolation":self.isolation
        });
        if self.check_routes {
            self.preview["format"] = json!("rigzen.restore-selection.v1");
            self.preview["routing"] = json!("Exact clean grid only. No endpoint changes.");
        }
        self.id = crate::digest(&serde_json::to_vec(&self.preview)?);
        self.recovery = Some((index, start.to_vec(), original.to_vec()));
        self.rehearse = true;
        Ok(self)
    }

    pub fn preview(&self) -> Value {
        let mut data = self.preview.clone();
        data["plan_id"] = json!(self.id);
        data
    }

    pub fn labels(&self) -> Vec<String> {
        self.passes.iter().map(Selection::label).collect()
    }

    pub fn authorize(self, id: &str) -> Result<Permit> {
        ensure!(
            self.id == id,
            "sweep plan changed. Review a fresh preview first"
        );
        Ok(Permit(self))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_boundaries_and_wire_order() {
        for (bank, slot, group, pc) in [
            (1, 'A', 0, 0),
            (16, 'H', 0, 127),
            (17, 'A', 1, 0),
            (32, 'H', 1, 127),
        ] {
            let result = recall_plan(12, bank, slot, Some('H'), 16).unwrap();
            assert_eq!(
                result["midi_bytes"],
                json!([[191, 0, group], [191, 32, 12], [207, pc], [191, 43, 7]])
            );
            assert_eq!(result["device_opened"], false);
        }
        assert_eq!(
            recall_plan(0, 1, 'A', None, 1).unwrap()["midi_bytes"],
            json!([[176, 0, 0], [176, 32, 0], [192, 0]])
        );
        for (set, bank, slot, scene, ch) in [
            (13, 1, 'A', 'A', 1),
            (0, 0, 'A', 'A', 1),
            (0, 33, 'A', 'A', 1),
            (0, 1, 'Z', 'A', 1),
            (1, 1, 'A', 'Z', 1),
            (1, 1, 'A', 'A', 0),
            (1, 1, 'A', 'A', 17),
        ] {
            assert!(recall_plan(set, bank, slot, Some(scene), ch).is_err());
        }
    }
}
