//! Only a named working grid. Do not use
//! these observations as evidence of a save, or convert to a vacant trial.
use super::*;
use crate::{
    qc::{
        SCENES,
        source::repository::Repository,
        wire::{Binding, GRID, SCENE, SCENE_LABEL},
    },
    tone::catalog_session::ReopenedUpdate,
};

impl CreatedGrid {
    pub(in crate::qc) fn position(&self) -> u8 {
        self.state.position
    }
    pub(in crate::qc) fn scene(&self) -> char {
        SCENES
            .get(self.state.active_scene as usize)
            .copied()
            .unwrap_or('?')
    }
    pub(in crate::qc) fn dirty(&self) -> bool {
        self.state.dirty
    }

    pub(in crate::qc) fn adoption_target(
        position: u8,
        sample: &crate::capture::Qc,
        catalog: &[u8],
    ) -> Result<Self> {
        let (binding, listing, grid) = sample.adoption_target(position, catalog)?;
        Ok(Self {
            state: crate::qc::wire::vacant::Observation {
                device: binding.device.clone(),
                observed_us: binding.observed_us,
                position,
                active_scene: 0,
                dirty: false,
            },
            preset: grid.to_vec(),
            listing: listing.to_vec(),
            catalog: catalog.to_vec(),
        })
    }

    pub(in crate::qc) fn adoption_source(&self, position: u8, name: &str) -> Result<()> {
        self.checked_directory(position, name)?;
        self.reopen_binding(name)?;
        self.preserved_load(name)?;
        Ok(())
    }

    pub(in crate::qc) fn preserved_load(
        &self,
        name: &str,
    ) -> Result<Option<crate::qc::preset::MidiMessage>> {
        Ok(super::plan::preserved_settings(self.working_grid(), name)?.1)
    }

    pub(in crate::qc) fn reopen_binding(&self, name: &str) -> Result<Binding> {
        self.report(false)?;
        directory::named_destination(&self.listing, self.position(), name)?;
        ensure!(
            crate::qc::decode_binary(self.working_grid())?.name == name,
            "reopened QC title does not match the original saved name"
        );
        let (_, binding) = crate::qc::wire::Directory::read_listing(
            &self.listing,
            self.position().into(),
            name,
            self.device().into(),
            self.observed_us(),
        )?;
        Ok(binding)
    }

    pub(in crate::qc) fn reopened_successor(
        &self,
        after: &Self,
        name: &str,
        scene: char,
    ) -> Result<()> {
        ensure!(
            after.device() == self.device()
                && after.observed_us() > self.observed_us()
                && after.position() == self.position()
                && after.scene() == scene
                && after.target_data().0 == self.target_data().0
                && (self.catalog == after.catalog
                    || Repository::read(&self.catalog)
                        .compare(&Repository::read(&after.catalog))
                        .compatible),
            "QC device, position, scene, setlist, catalog or observation order changed"
        );
        after.reopen_binding(name)?;
        Ok(())
    }

    pub(in crate::qc) fn confirm_reopened(&self, after: &Self, name: &str) -> Result<()> {
        self.reopened_successor(after, name, 'A')?;
        ensure!(
            self.scene() == 'A'
                && self.working_grid() == after.working_grid()
                && self.dirty() == after.dirty(),
            "the reopened QC working grid or edit marker changed"
        );
        Ok(())
    }
}

pub fn read_reopened(
    transport: &mut impl Transport,
    position: u8,
    isolation: Isolation,
    library: Option<&AssetLibrary>,
) -> Result<CreatedGrid> {
    connected(transport, |s, serial, start| {
        let catalog = s.catalog(serial)?;
        let outputs = output_state(s, isolation)?;
        inventory(s, serial, &catalog, library)?;
        let sample = s.created(serial, start, position, catalog)?;
        unchanged(s, &outputs)?;
        Ok(sample)
    })
}

pub enum ReopenStep<'a> {
    Before(&'a CreatedGrid),
    Intent(usize),
    Readback(usize, &'a CreatedGrid),
    Final(&'a CreatedGrid),
}

pub(super) fn guard_named(
    session: &mut Session<'_, impl Transport>,
    serial: &str,
    observation: &CreatedGrid,
) -> Result<Position> {
    session.guard_buffer(
        serial,
        observation.position(),
        observation.scene(),
        observation.dirty(),
        observation.target_data().0,
        |raw| raw == observation.working_grid(),
    )
}

/// Poll only the named selection after a single approved request. The QC
/// may first report the previous scene or edit marker. Only an exact inverse
/// can clear dirty, and a sticky marker still requires full stable readback.
pub(super) fn wait_named(
    pointer: &Position,
    before: &CreatedGrid,
    next: char,
    projects_original: bool,
    mut read: impl FnMut() -> Result<(Position, u32, bool)>,
) -> Result<()> {
    let selecting = before.scene() != next;
    let deadline = Instant::now() + Duration::from_secs(if selecting { 3 } else { 2 });
    let expected_dirty = !projects_original;
    let mut dirty = before.dirty();
    loop {
        let (position, index, changed) = read()?;
        let active = SCENES.get(index as usize).context("invalid QC scene")?;
        ensure!(
            &position == pointer && (*active == before.scene() || *active == next),
            "QC named working selection changed unexpectedly"
        );
        // Scene selection alone cannot create a dirty preset. A delayed
        // clean marker can arrive while returning to A after an inverse.
        let allowed_transition = changed == expected_dirty && (!selecting || !changed);
        ensure!(
            changed == dirty || allowed_transition,
            "unexpected QC named working edit marker"
        );
        dirty = changed;
        if *active == next && (selecting || changed == expected_dirty) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            ensure!(
                !selecting && projects_original && changed,
                "QC named working transition uncertain. Do not retry"
            );
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(45));
    }
}

pub fn update_reopened(
    transport: &mut impl Transport,
    mut change: ReopenedUpdate,
    id: &str,
    isolation: Isolation,
    mut journal: impl FnMut(ReopenStep<'_>) -> Result<()>,
) -> Result<Value> {
    change.require_preview(id)?;
    connected(transport, |s, serial, start| {
        let raw = s.catalog(serial)?;
        let outputs = output_state(s, isolation)?;
        inventory(s, serial, &raw, change.library())?;
        let pos = change.observed().position();
        change.begin(id, s.created(serial, start, pos, raw.clone())?)?;
        journal(ReopenStep::Before(change.observed()))?;
        for n in 1..=change.count() {
            let old = change.observed();
            journal(ReopenStep::Intent(n))?;
            let pointer = guard_named(s, serial, old)?;
            unchanged(s, &outputs)?;
            s.id += 1;
            let (command, data, next) = change.request(s.id)?;
            let projects_original = change.projects_original()?;
            ensure!(
                matches!(command, GRID | SCENE | SCENE_LABEL),
                "unexpected reopened QC request"
            );
            s.send(command, &data)?;
            std::thread::sleep(Duration::from_millis(90));
            wait_named(&pointer, old, next, projects_original, || s.selection())?;
            let after = s.created(serial, now_us()?, pos, raw.clone())?;
            journal(ReopenStep::Readback(n, &after))?;
            unchanged(s, &outputs)?;
            change.accept(after)?;
        }
        let independent = s.created(serial, now_us()?, pos, raw)?;
        journal(ReopenStep::Final(&independent))?;
        unchanged(s, &outputs)?;
        Ok(change.finish(independent)?.1)
    })
}
