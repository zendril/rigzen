//! Simulated slots contain native receiver output, never requested digest strings.
//! File names are derived solely from a checked position. No source paths cross
//! the storage boundary.
use super::*;
use crate::h90;

impl Member {
    pub(super) fn key(&self) -> &str {
        &self.sound.logical_id.0
    }
    pub(super) fn area(&self) -> Area {
        match self.place {
            Place::Qc { .. } => Area::Qc,
            Place::H90 { .. } => Area::H90,
        }
    }
    pub(super) fn address(&self) -> String {
        match &self.place {
            Place::Qc { setlist, position } => format!("{}-{position:03}.qc", list_key(setlist)),
            Place::H90 { slot } => format!("{slot:02}.h90"),
        }
    }
    fn program(&self) -> Result<&h90::source::Definition> {
        let Configuration::Resolved(config) = &self.sound.configuration else {
            anyhow::bail!("expected complete H90 program")
        };
        config.h90.as_ref().context("missing saved program")
    }

    // Construct in an isolated receiver first. Only the later exclusive
    // publication at this exact address counts as a simulated delivery.
    pub(super) fn construct(&self, units: &Bindings) -> Result<Vec<u8>> {
        match &self.place {
            Place::Qc { position, .. } => {
                let q = self
                    .qc
                    .as_ref()
                    .context("resolve a complete QC source first")?;
                let mut target = qc::source::install::Setlist::default();
                Ok(target.install(*position, q)?.bytes)
            }
            Place::H90 { slot } => {
                let receiver = &units[&Area::H90];
                let binding = fingerprint("simulated-h90-position", &(receiver, slot))?;
                if let Configuration::H90Program(p) = &self.sound.configuration {
                    return p.simulate_save(receiver, &binding);
                }
                let programs = BTreeMap::from([(*slot, self.program()?.clone())]);
                let saved = h90::install::rehearse(&binding, &programs)?
                    .programs
                    .remove(slot)
                    .context("no saved H90 program")?;
                h90::source::Definition::read(&saved)?.simulated_slot(receiver, &binding)
            }
        }
    }

    pub(super) fn verify(&self, units: &Bindings, bytes: &[u8]) -> Result<()> {
        match self.place {
            Place::Qc { .. } => {
                let q = self.qc.as_ref().context("unresolved QC grid")?;
                let mut recalled = qc::source::Definition::read(bytes)?;
                ensure!(q.encode()? == bytes, "saved QC settings differ");
                q.check_readback(&mut recalled)?;
            }
            Place::H90 { slot } => {
                let receiver = &units[&Area::H90];
                let binding = fingerprint("simulated-h90-position", &(receiver, slot))?;
                if let Configuration::H90Program(p) = &self.sound.configuration {
                    p.verify_simulated_save(receiver, &binding, bytes)?;
                } else {
                    let recalled = h90::source::Definition::read(bytes)?;
                    ensure!(
                        &recalled == self.program()?
                            && recalled.simulated_slot(receiver, &binding)? == bytes,
                        "saved H90 settings differ"
                    );
                }
            }
        }
        Ok(())
    }

    pub(super) fn reopen(
        &self,
        store: &impl Storage,
        units: &Bindings,
        expected: &str,
    ) -> Result<Vec<u8>> {
        let bytes = store.read(self.area(), &self.address())?;
        ensure!(
            digest(&bytes) == expected,
            "simulated destination changed at {}",
            self.key()
        );
        self.verify(units, &bytes)?;
        Ok(bytes)
    }
}

fn list_key(name: &str) -> String {
    digest(name.to_lowercase().as_bytes())
}

fn slot_name(area: Area, name: &str) -> bool {
    match area {
        Area::Qc => name
            .strip_suffix(".qc")
            .and_then(|s| s.split_once('-'))
            .is_some_and(|(list, pos)| {
                checksum(list)
                    && pos.len() == 3
                    && pos.bytes().all(|b| b.is_ascii_digit())
                    && pos.parse::<u8>().is_ok()
            }),
        Area::H90 => name
            .strip_suffix(".h90")
            .is_some_and(|n| n.len() == 2 && n.bytes().all(|b| b.is_ascii_digit()) && n != "00"),
        Area::Journal => false,
    }
}

pub(super) struct Observation {
    pub slots: Slots,
    pub dirty: bool,
    pub invalid: BTreeSet<String>,
    pub conflicts: BTreeSet<String>,
}

impl Job {
    pub(super) fn observe(&self, store: &impl Storage, units: &Bindings) -> Result<Observation> {
        let mut view = Observation {
            slots: BTreeMap::new(),
            dirty: false,
            invalid: BTreeSet::new(),
            conflicts: BTreeSet::new(),
        };
        let selected: BTreeMap<_, _> = self.members.iter().map(|m| (m.address(), m)).collect();
        let mut titles = BTreeMap::new();
        for m in &self.members {
            if let (Place::Qc { setlist, .. }, Some(q)) = (&m.place, &m.qc) {
                let title = (list_key(setlist), q.name.trim().to_lowercase());
                if titles.insert(title, m.address()).is_some() {
                    view.conflicts.insert(m.key().into());
                }
            }
        }
        for &area in units.keys().filter(|&&a| a != Area::Journal) {
            for name in store.names(area)? {
                if name == "working-edit" {
                    view.dirty = true;
                    continue;
                }
                ensure!(
                    slot_name(area, &name),
                    "unexpected simulated receiver entry"
                );
                let bytes = store.read(area, &name)?;
                if let Some(m) = selected.get(&name) {
                    if m.verify(units, &bytes).is_err() {
                        view.invalid.insert(m.key().into());
                    }
                } else if area == Area::H90 {
                    let slot = name[..2].parse::<u8>()?;
                    let receiver = &units[&Area::H90];
                    let binding = fingerprint("simulated-h90-position", &(receiver, slot))?;
                    if !matches!(
                        h90::source::Definition::simulated_position(&bytes, receiver, &binding),
                        Ok(true)
                    ) {
                        view.conflicts.insert("unverified H90 identity".into());
                    }
                } else if area == Area::Qc {
                    let other = qc::source::Definition::read(&bytes)
                        .context("cannot inspect an unrelated simulated QC record")?;
                    if titles
                        .contains_key(&(name[..64].to_owned(), other.name.trim().to_lowercase()))
                    {
                        view.conflicts.insert("unrelated QC title collision".into());
                    }
                }
                view.slots.insert(name, digest(&bytes));
            }
        }
        Ok(view)
    }

    // Reopen by position after every save. Compare the actual load
    // message with the mapped slot and verify manual targets separately.
    pub(super) fn recall(
        &self,
        store: &impl Storage,
        units: &Bindings,
        expected: &Slots,
        relationship: Option<&str>,
    ) -> Result<()> {
        let mut checked = false;
        for item in &self.members {
            if relationship.is_some_and(|key| crate::sound::path_key(item.key()) != key) {
                continue;
            }
            checked = true;
            let data = item.reopen(
                store,
                units,
                expected
                    .get(&item.address())
                    .context("missing recall destination")?,
            )?;
            if item.qc.is_none() {
                continue;
            }
            let grid = qc::source::Definition::read(&data)?;
            let declaration = &self.layout.presets[item.key()];
            if let Some(load) = &declaration.on_load {
                let mapping = self.layout.mapping(load)?;
                ensure!(
                    qc::source::install::sole_pc(&grid) == Some(mapping.message()?),
                    "recalled load message differs"
                );
            } else {
                ensure!(grid.midi.is_empty(), "unexpected recalled MIDI");
            }
            for scene in declaration.scenes.keys() {
                ensure!(grid.scenes.contains_key(scene), "missing manual scene");
            }
            for program in &item.references {
                let slot = self.layout.programs[program].slot;
                let hash = expected
                    .get(&format!("{slot:02}.h90"))
                    .context("unverified H90 reference")?;
                if relationship.is_some() {
                    let pedal = self
                        .members
                        .iter()
                        .find(|m| m.key() == program)
                        .context("missing pedal member")?;
                    pedal.reopen(store, units, hash)?;
                }
            }
        }
        ensure!(checked, "missing recall member");
        Ok(())
    }
}
