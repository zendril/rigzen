//! Rebuild each layout member in isolated storage. A slot must reopen by
//! position and match the independently compiled settings. No saved report
//! or observation can substitute for this check.
use super::*;
use crate::sound::Status;
use memory::Memory;

#[derive(Serialize)]
pub(crate) struct SoundCheck {
    pub key: String,
    pub device: Device,
    pub standalone: Status,
    pub resolved: bool,
    pub standalone_rebuilt: bool,
    pub reconstructed: bool,
    pub reopened: bool,
    pub links: usize,
    pub failure: Option<&'static str>,
}

#[derive(Serialize)]
pub(crate) struct Preflight {
    pub sounds: Vec<SoundCheck>,
    pub placement_ok: bool,
    pub compatible_profiles: bool,
    pub relationships_verified: bool,
    pub review_sha256: String,
    pub physical_blockers: BTreeSet<String>,
}

impl Preflight {
    pub fn ready(&self) -> bool {
        self.placement_ok
            && self.compatible_profiles
            && self.relationships_verified
            && self.sounds.iter().all(|s| s.reopened)
    }
}

impl Member {
    fn probe(&self, store: &mut Memory, units: &Bindings) -> Result<SoundCheck> {
        let mut row = SoundCheck {
            key: self.key().to_owned(),
            device: if self.area() == Area::Qc {
                Device::Qc
            } else {
                Device::H90
            },
            standalone: self.sound.reconstruction.status,
            resolved: self.settings.is_some()
                && self.sound.reconstruction.remaining(true).is_empty(),
            standalone_rebuilt: false,
            reconstructed: false,
            reopened: false,
            links: self.links.len(),
            failure: None,
        };
        if !row.resolved {
            row.failure = Some("unresolved_definition");
            return Ok(row);
        }
        if row.standalone == Status::Portable && self.sound.rebuild().is_err() {
            row.failure = Some("standalone_rebuild_failed");
            return Ok(row);
        }
        row.standalone_rebuilt = row.standalone == Status::Portable;
        let Ok(bytes) = self.staged(units) else {
            row.failure = Some("receiver_reconstruction_failed");
            return Ok(row);
        };
        row.reconstructed = true;
        store.create(self.area(), &self.address(), &bytes)?;
        row.reopened = self.reopen(store, units, &digest(&bytes)).is_ok();
        if !row.reopened {
            row.failure = Some("simulated_reopen_failed");
        }
        Ok(row)
    }

    pub(super) fn staged(&self, units: &Bindings) -> Result<Vec<u8>> {
        let bytes = self.construct(units)?;
        crate::check_size(&bytes)?;
        self.verify(units, &bytes)?;
        Ok(bytes)
    }
}

impl Job {
    pub(crate) fn preflight(
        bytes: &[u8],
        review: &recovery::Review<'_>,
        read: impl FnMut(&str) -> Result<Vec<u8>>,
    ) -> Result<Preflight> {
        let (_, check, _) = Self::assess(bytes, review, read)?;
        Ok(check)
    }

    pub(super) fn assess(
        bytes: &[u8],
        review: &recovery::Review<'_>,
        read: impl FnMut(&str) -> Result<Vec<u8>>,
    ) -> Result<(Self, Preflight, Graph)> {
        let job = Self::load(bytes, Scope::Rig, review, read)?;
        let plan = plan::build(
            &job.layout,
            &job.members,
            Scope::Rig,
            &Inventory::simulated_empty(),
            &job.dependencies,
            job.layout_sha256.clone(),
        )?;
        let mut store = Memory::default();
        let units = job.bindings(&store)?;
        let sounds = job
            .members
            .iter()
            .map(|item| item.probe(&mut store, &units))
            .collect::<Result<Vec<_>>>()?;
        let view = job.observe(&store, &units)?;
        let relationships_verified = sounds.iter().all(|s| s.reopened)
            && view.invalid.is_empty()
            && view.conflicts.is_empty()
            && job.recall(&store, &units, &view.slots, None).is_ok();
        let check = Preflight {
            sounds,
            placement_ok: plan.placement_ok,
            compatible_profiles: job.dependencies.incompatible.is_empty(),
            relationships_verified,
            review_sha256: plan.review_sha256.clone(),
            physical_blockers: plan.blockers.clone(),
        };
        Ok((job, check, plan))
    }
}
