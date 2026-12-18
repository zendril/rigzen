//! Complete isolated trials. The execution and replay paths share fixed
//! actions, exact packet reconstruction and mandatory readback receipts.
use super::*;
use crate::{
    digest,
    qc::{sweep::Outputs, wire::vacant::Observation},
};

pub(super) trait Action: Copy + Serialize {
    const INTENT: &'static str;
    const OBSERVATION: &'static str;
    fn selection(self) -> Option<u8>;
    fn packet(self, id: u64, grid: &[u8]) -> Result<(u16, Vec<u8>)>;

    fn intent(self, position: u8, before: &[u8], dirty: bool) -> Value {
        match self.selection() {
            Some(to) => {
                json!({"intent":"select_verified_blank","position":to,"dirty":dirty,"from_sha256":digest(before)})
            }
            None => {
                json!({"intent":Self::INTENT,"task":self,"position":position,"dirty":dirty,"before":digest(before)})
            }
        }
    }
    fn receipt(self, position: u8, sequence: u64, packet: &(u16, Vec<u8>), after: &[u8]) -> Value {
        json!({"observed":Self::OBSERVATION,"task":self,"position":position,"request_sequence":sequence,
            "command":packet.0,"request_sha256":digest(&packet.1),"sha256":digest(after)})
    }
}

/// A private replay of the grid projection. The live receiver also
/// checks the actual position, scene, dirty state and directory twice.
pub(super) fn blank(plan: &VerificationPlan, position: u8, grid: &[u8]) -> Result<()> {
    let (listing, catalog) = plan.source.target_data();
    let observed = VacantGrid::new(
        Observation {
            device: plan.source.device().into(),
            position,
            observed_us: plan.source.observed_us(),
            active_scene: 0,
            dirty: false,
        },
        grid.to_vec(),
        listing.to_vec(),
        catalog.to_vec(),
    )?;
    plan::require_blank(&observed)
}

pub(super) struct Replay<'a, R> {
    records: std::str::Lines<'a>,
    read: R,
    ordinal: usize,
    request: u64,
}

impl<'a, R: FnMut(usize) -> Result<Vec<u8>>> Replay<'a, R> {
    pub(super) fn new(
        plan: &VerificationPlan,
        preview: &Value,
        journal: &'a [u8],
        read: R,
    ) -> Result<Self> {
        ensure!(
            preview == plan.review(),
            "QC trial review or backup changed"
        );
        let mut replay = Self {
            records: std::str::from_utf8(journal)?.lines(),
            read,
            ordinal: 0,
            request: 0,
        };
        let (first, initial) = replay.next(true)?;
        let outputs: Outputs = serde_json::from_value(first["output_state"].clone())?;
        outputs.guard(plan.isolation)?;
        ensure!(
            initial == plan.source.working_grid()
                && first
                    == json!({"observed":"before","output_state":outputs,
            "sha256":digest(&initial),"plan_id":plan.approval}),
            "QC starting grid or review changed"
        );
        Ok(replay)
    }
    fn next(&mut self, with_grid: bool) -> Result<(Value, Vec<u8>)> {
        let line = self.records.next().context("truncated QC trial journal")?;
        self.ordinal += 1;
        let n = self.ordinal;
        let mut event: Value = serde_json::from_str(line)?;
        let obj = event.as_object_mut().context("invalid QC trial record")?;
        ensure!(
            obj.remove("sequence") == Some(json!(n)),
            "invalid QC trial sequence"
        );
        let bytes = if with_grid {
            ensure!(
                obj.remove("file") == Some(json!(format!("grid-{n:06}.pb"))),
                "unexpected QC trial snapshot"
            );
            let bytes = (self.read)(n)?;
            crate::check_size(&bytes)?;
            bytes
        } else {
            vec![]
        };
        Ok((event, bytes))
    }
    pub(super) fn step(
        &mut self,
        task: impl Action,
        position: u8,
        before: &[u8],
        dirty: bool,
    ) -> Result<Vec<u8>> {
        ensure!(
            self.next(false)?.0 == task.intent(position, before, dirty),
            "QC trial intent differs"
        );
        let (receipt, bytes) = self.next(true)?;
        let expected = if let Some(to) = task.selection() {
            json!({"observed":"clean_blank","position":to,"sha256":digest(&bytes)})
        } else {
            let id = receipt["request_sequence"]
                .as_u64()
                .context("missing QC trial send counter")?;
            ensure!(id > self.request, "out of order QC trial send");
            self.request = id;
            task.receipt(position, id, &task.packet(id, before)?, &bytes)
        };
        ensure!(receipt == expected, "QC trial receipt or packet differs");
        Ok(bytes)
    }
    pub(super) fn finish(mut self, result: Value) -> Result<()> {
        ensure!(
            self.next(false)?.0 == result && self.records.next().is_none(),
            "missing or changed QC trial completion receipt"
        );
        Ok(())
    }
}
