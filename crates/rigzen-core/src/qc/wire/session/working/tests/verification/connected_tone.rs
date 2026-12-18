//! Synthetic, connected R1. Exercise the exclusive-session state machine
//! through the same permits, request bytes and replay as a catalog editor.
use super::*;
use crate::{
    qc::wire::{
        CatalogDiscard, build_catalog, discard_catalog, read_catalog_grid, select_catalog_position,
    },
    tone::{
        Draft,
        catalog_session::{Permit, Placement, Session as ToneSession, Start},
    },
};

mod scenes;

fn measured() -> Result<qc::Catalog> {
    attach_trial(
        qc::Catalog::from_target(&verification_catalog())?,
        plan(false)?,
        &mut Receiver::new(Failure::None, false)?,
    )
}

fn draft(catalog: &qc::Catalog, db: f64) -> Result<Draft> {
    Draft::parse(
        &serde_json::to_vec(&json!({
            "format":"rigzen.tone","version":1,"name":"Test",
            "blocks":{"R1C1":{"id":37,"controls":{"Level (dB)":db}}}
        }))?,
        catalog,
    )
}

#[derive(Clone, Copy, PartialEq, Default)]
enum Problem {
    #[default]
    None,
    SelectionUnknown,
    UpdateUnknown,
    ActiveOutputs,
    OutputChange,
    WrongSetting,
    WrongBlank,
}

struct Unit {
    inner: Receiver,
    routed: bool,
    issue: Problem,
    scenes: Option<scenes::State>,
}

impl Unit {
    fn new(routed: bool) -> Result<Self> {
        let mut inner = Receiver::new(Failure::None, false)?;
        inner.grid = buffer(u8::from(routed))?;
        Ok(Self {
            inner,
            routed,
            issue: Problem::None,
            scenes: None,
        })
    }

    fn read(&mut self) -> Result<VacantGrid> {
        read_catalog_grid(self, None, Isolation::default(), None)
    }

    fn apply(&mut self, body: &[u8]) -> Result<()> {
        let r = &mut self.inner;
        assert_eq!(r.position, 8);
        r.edits += 1;
        if self.issue == Problem::UpdateUnknown {
            anyhow::bail!("uncertain delivery")
        }
        r.dirty = true;
        let row = &mut r.grid.chains[0];
        if !self.routed && r.edits == 1 {
            assert_eq!(body, &[26, 8, 90, 6, 8, 1, 16, 19, 112, 0]);
            row.in_portid = 1;
            row.out_portid = 19;
        } else if r.edits == 1 + usize::from(!self.routed) {
            assert_eq!(body, &[26, 10, 90, 8, 42, 4, 8, 37, 40, 0, 112, 0]);
            assert_eq!((row.in_portid, row.out_portid), (1, 19));
            row.models[0] = Block {
                hash: 37,
                params: (0..3)
                    .map(|_| qc::preset::Param {
                        param_values: vec![ParamValue::from_float(0.25); 8],
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            };
        } else {
            let value = match r.edits - usize::from(!self.routed) {
                2 => 0.2401f32,
                3 => 0.5625f32,
                _ => panic!("unexpected QC serial setting"),
            };
            let expected = [
                vec![26, 19, 90, 17, 42, 13, 18, 9, 42, 5, 21],
                value.to_le_bytes().to_vec(),
                vec![48, 0, 40, 0, 112, 0],
            ]
            .concat();
            assert_eq!(body, expected);
            let index = usize::from(self.issue == Problem::WrongSetting);
            row.models[0].params[index]
                .param_values
                .fill(ParamValue::from_float(value));
        }
        Ok(())
    }
}

impl Transport for Unit {
    fn receive(&mut self, wait: Duration) -> Result<Option<[u8; 129]>> {
        self.inner.receive(wait)
    }
    fn send(&mut self, report: &[u8; 129]) -> Result<()> {
        let end = 3 + usize::from(report[1]) - 8;
        let command = u16::from_le_bytes([report[end], report[end + 1]]);
        let raw = &report[3..end];
        if let Some(scenes) = &mut self.scenes
            && scenes.send(&mut self.inner, command, raw)?
        {
            return Ok(());
        }
        if command == GRID {
            let header = Request::decode(raw)?;
            assert_eq!(header.action, UPDATE);
            return self.apply(&raw[header.encoded_len()..]);
        }
        if command == POSITION && Request::decode(raw)?.action == UPDATE {
            self.inner.send(report)?;
            if self.issue == Problem::SelectionUnknown {
                anyhow::bail!("unknown selection delivery")
            }
            self.inner.grid = buffer(u8::from(self.routed))?;
            if self.issue == Problem::WrongBlank {
                self.inner.grid.scene_colors[1] += 1;
            }
            return Ok(());
        }
        if command == 3
            && (self.issue == Problem::ActiveOutputs
                || self.issue == Problem::OutputChange && self.inner.edits > 0)
        {
            self.inner.fault = Failure::LiveOutput;
        }
        self.inner.send(report)
    }
}

fn duplicate(sample: &VacantGrid) -> Result<VacantGrid> {
    let (listing, repo) = sample.target_data();
    VacantGrid::decode(
        &serde_json::to_vec_pretty(&sample.report(true)?)?,
        sample.working_grid(),
        listing,
        repo,
    )
}

#[derive(Default)]
struct Observations {
    snapshots: Vec<VacantGrid>,
    intents: usize,
}

impl Observations {
    fn log(&mut self, event: WorkingStep<'_>) -> Result<()> {
        match event {
            WorkingStep::Before(grid) => {
                assert!(self.snapshots.is_empty());
                self.snapshots.push(duplicate(grid)?);
            }
            WorkingStep::Intent(n) => {
                assert_eq!(n, self.intents + 1);
                assert_eq!(n, self.snapshots.len());
                self.intents += 1;
            }
            WorkingStep::Readback(n, grid) => {
                assert_eq!(n, self.intents);
                assert_eq!(n, self.snapshots.len());
                self.snapshots.push(duplicate(grid)?);
            }
        }
        Ok(())
    }
    fn get(&self, n: usize) -> Result<VacantGrid> {
        duplicate(&self.snapshots[n])
    }
}

fn begin(unit: &mut Unit, c: &qc::Catalog, d: &Draft) -> Result<[Placement; 4]> {
    let initial = unit.read()?;
    let check = unit.read()?;
    let start = || Start::new(d, c, duplicate(&initial)?, duplicate(&check)?, 8);
    let id = start()?.review()["start_id"].as_str().unwrap().to_owned();
    let mut obs = Observations::default();
    let receipt =
        select_catalog_position(unit, start()?.selection(&id)?, Isolation::default(), |e| {
            obs.log(e)
        })?;
    assert_eq!(
        receipt,
        start()?
            .selection(&id)?
            .verify_vacant(&obs.get(0)?, &obs.get(1)?)?
    );
    assert_eq!(obs.intents, 1);
    let place = || start()?.placement(&id, obs.get(0)?, obs.get(1)?);
    Ok([place()?, place()?, place()?, place()?])
}

fn build(unit: &mut Unit, permit: Permit) -> Result<(Vec<u8>, Vec<u8>, Observations)> {
    let mut obs = Observations::default();
    let plan = permit.record()?;
    let receipt = build_catalog(unit, permit, Isolation::default(), |e| obs.log(e))?;
    assert_eq!(receipt["verified_requests"], obs.intents);
    Ok((plan, serde_json::to_vec_pretty(&receipt)?, obs))
}

fn place(
    unit: &mut Unit,
    [plan, replay, second, third]: [Placement; 4],
) -> Result<[ToneSession; 3]> {
    let id = plan.review()["build_id"].as_str().unwrap().to_owned();
    let (record, receipt, obs) = build(unit, plan.authorize(&id)?)?;
    let confirm = unit.read()?;
    let verify = |p: Placement| p.verify(&record, &receipt, |n| obs.get(n), duplicate(&confirm)?);
    Ok([verify(replay)?, verify(second)?, verify(third)?])
}

fn first_revision(unit: &mut Unit, c: &qc::Catalog, d: &Draft) -> Result<[ToneSession; 2]> {
    let plans = begin(unit, c, d)?;
    let [placed, replay, next] = place(unit, plans)?;
    let update = placed.initial()?;
    assert_eq!(update.review()["request_count"], 1);
    let id = update.review()["build_id"].as_str().unwrap().to_owned();
    let (record, receipt, obs) = build(unit, update.authorize(&id)?)?;
    let confirm = unit.read()?;
    let verify = |s: ToneSession| {
        s.initial()?.verify(
            Some((&record, &receipt)),
            |n| obs.get(n),
            duplicate(&confirm)?,
        )
    };
    Ok([verify(replay)?, verify(next)?])
}

fn edited(unit: &mut Unit, c: &qc::Catalog, d: &Draft) -> Result<ToneSession> {
    let [session, _] = first_revision(unit, c, d)?;
    Ok(session)
}

#[test]
fn serial_catalog_selection_placement_edit_noop_and_return_are_independently_verified() -> Result<()>
{
    let c = measured()?;
    let d = draft(&c, -0.24)?;
    for routed in [true, false] {
        let mut unit = Unit::new(routed)?;
        let [s, replay] = first_revision(&mut unit, &c, &d)?;
        assert_eq!(s.position(), 8);
        assert_eq!(
            s.status()?["working"]["R1C1"]["controls"]["Level (dB)"],
            -0.24
        );
        let revised = draft(&c, 6.)?;
        let cached = s.preview_cached(&revised, &c)?;
        let actual = unit.read()?;
        let change = s.preview(&revised, &c, duplicate(&actual)?)?;
        change.require_preview(cached["preview_id"].as_str().unwrap())?;
        assert_eq!(change.review()["request_count"], 1);
        let id = change.review()["build_id"].as_str().unwrap().to_owned();
        let (record, receipt, obs) = build(&mut unit, change.authorize(&id)?)?;
        let s = replay.preview(&revised, &c, actual)?.verify(
            Some((&record, &receipt)),
            |n| obs.get(n),
            unit.read()?,
        )?;
        assert_eq!(
            s.status()?["working"]["R1C1"]["controls"]["Level (dB)"],
            6.0
        );
        let preview = s.preview_cached(&revised, &c)?;
        let no_op = s.preview(&revised, &c, unit.read()?)?;
        assert!(
            no_op
                .require_preview(cached["preview_id"].as_str().unwrap())
                .is_err()
        );
        no_op.require_preview(preview["preview_id"].as_str().unwrap())?;
        assert_eq!(no_op.review()["request_count"], 0);
        let s = no_op.verify(None, |_| panic!("no-op requested a write"), unit.read()?)?;
        let p = CatalogDiscard::new(s, &revised, Isolation::default())?;
        let id = p.review()["discard_id"].as_str().unwrap().to_owned();
        let mut journal = Observations::default();
        let result = discard_catalog(&mut unit, p.authorize(&id)?, |e| journal.log(e))?;
        assert_eq!(result["all_directory_records_unchanged"], 256);
        assert_eq!(journal.intents, 1);
        assert_eq!(unit.inner.edits, 3 + usize::from(!routed));
        assert_eq!(
            (unit.inner.recalls, unit.inner.position, unit.inner.dirty),
            (2, 7, false)
        );
    }
    Ok(())
}

#[test]
fn a_manual_edit_after_preview_cannot_be_erased_by_a_stale_revision() -> Result<()> {
    let c = measured()?;
    let mut unit = Unit::new(true)?;
    let session = edited(&mut unit, &c, &draft(&c, -0.24)?)?;
    let next = draft(&c, 6.)?;
    let approved = session.preview_cached(&next, &c)?;
    unit.inner.grid.chains[0].models[0].params[0]
        .param_values
        .fill(ParamValue::from_float(0.25));
    let conflict = session.preview(&next, &c, unit.read()?)?;
    assert!(
        !conflict.review()["conflicts"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(conflict.review()["can_apply"], false);
    assert!(
        conflict
            .require_preview(approved["preview_id"].as_str().unwrap())
            .is_err()
    );
    let id = conflict.review()["build_id"].as_str().unwrap().to_owned();
    assert!(conflict.authorize(&id).is_err());
    assert_eq!((unit.inner.edits, unit.inner.recalls), (2, 1));
    Ok(())
}

#[test]
fn failures_never_repeat_a_selection_or_write_or_discard_an_unknown_state() -> Result<()> {
    let c = measured()?;
    let d = draft(&c, -0.24)?;
    for (issue, recalls, edits) in [
        (Problem::ActiveOutputs, 0, 0),
        (Problem::SelectionUnknown, 1, 0),
        (Problem::UpdateUnknown, 1, 1),
        (Problem::OutputChange, 1, 1),
        (Problem::WrongSetting, 1, 2),
    ] {
        let mut unit = Unit::new(true)?;
        unit.issue = issue;
        assert!(edited(&mut unit, &c, &d).is_err());
        assert_eq!((unit.inner.recalls, unit.inner.edits), (recalls, edits));
    }
    Ok(())
}

#[test]
fn discard_rejects_stale_approvals_edits_output_drift_and_inexact_returns() -> Result<()> {
    let c = measured()?;
    let d = draft(&c, -0.24)?;
    for issue in [
        Problem::None,
        Problem::ActiveOutputs,
        Problem::WrongBlank,
        Problem::SelectionUnknown,
    ] {
        let mut unit = Unit::new(true)?;
        let s = edited(&mut unit, &c, &d)?;
        let plan = CatalogDiscard::new(s, &d, Isolation::default())?;
        let id = plan.review()["discard_id"].as_str().unwrap().to_owned();
        unit.issue = issue;
        if issue == Problem::None {
            unit.inner.grid.scene_colors[1] += 1;
        }
        let mut log = Observations::default();
        assert!(discard_catalog(&mut unit, plan.authorize(&id)?, |e| log.log(e)).is_err());
        let expected = usize::from(matches!(
            issue,
            Problem::WrongBlank | Problem::SelectionUnknown
        ));
        assert_eq!(log.intents, expected);
        assert_eq!(unit.inner.recalls, 1 + expected);
    }
    let mut unit = Unit::new(true)?;
    let s = edited(&mut unit, &c, &d)?;
    let previous_id = s.status()?["start_id"].as_str().unwrap().to_owned();
    assert!(
        CatalogDiscard::new(s, &d, Isolation::default())?
            .authorize(&previous_id)
            .is_err()
    );
    assert_eq!(unit.inner.recalls, 1);
    Ok(())
}

#[test]
fn verified_catalog_session_can_only_propose_its_own_separate_persistence() -> Result<()> {
    let c = measured()?;
    let d = draft(&c, -0.24)?;
    let mut unit = Unit::new(true)?;
    let s = edited(&mut unit, &c, &d)?;
    let start_id = s.status()?["start_id"].as_str().unwrap().to_owned();
    let save = qc::wire::CatalogSavePlan::new(s, &d, Isolation::default())?;
    let review = save.review();
    assert_eq!(review["destination"], 8);
    assert_eq!(review["round_trip_via"]["position"], 7);
    assert_ne!(review["save_id"], start_id);
    assert!(save.authorize(&start_id).is_err());
    save.authorize(review["save_id"].as_str().unwrap())?;
    assert_eq!(
        (unit.inner.recalls, unit.inner.position, unit.inner.dirty),
        (1, 8, true)
    );
    Ok(())
}
