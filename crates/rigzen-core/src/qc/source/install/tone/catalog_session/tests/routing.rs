//! Synthetic connected phases with independent placement readbacks. The two
//! rows intentionally use the same model at the same column.
use super::*;
use crate::qc::{preset::Split, source::repository::tests::routing_catalog};

mod advanced;
mod stereo;
mod structure;
mod swaps;

const PARALLEL: &str = r#"format: rigzen.tone
version: 1
name: Test
parallel: {split: 2, merge: 6}
blocks:
  R1C1: {id: 10}
  R3C2: {id: 37}
  R4C2: {id: 37}
  R3C8: {id: 10}
"#;

#[test]
fn parallel_placement_respects_measured_insertion_and_existing_cells() -> Result<()> {
    let mut f = Fixture::new()?;
    let active = f.phases(&f.blank, false)?.pop().unwrap();
    f.cat.record_inserted_bypass(37, true);
    let draft = f.draft()?;
    let bound = Binding::new(&draft, &f.cat, Purpose::Working)?;
    assert!(bound.check_branches(&f.blank, true).is_err());
    assert!(f.placement(&draft).is_err());
    bound.check_branches(&active, true)?;
    bound.check_branches(&active, false)?;
    Ok(())
}

const MIX: &str = "R3.mixer";
const A: &str = "LEVEL A (dB)";
const B: &str = "LEVEL B (dB)";

struct Fixture {
    cat: Catalog,
    target: Vec<u8>,
    blank: Vec<u8>,
}

impl Fixture {
    fn new() -> Result<Self> {
        let neutral = super::super::super::simulation::neutral_grid("Test", true)?;
        let target = routing_catalog(&neutral.encode()?);
        let mut cat = Catalog::from_target(&target)?;
        cat.add_observations(
            &cat.target_sha()?,
            &digest(b"device"),
            [(
                37,
                Measurement {
                    defaults: [(LEVEL.into(), json!({"index":0,"insertion_normalized":0.25}))]
                        .into(),
                    settings: [(LEVEL.into(), json!({"index":0}))].into(),
                    bypass: false,
                },
            )]
            .into(),
        )?;
        let blank = rehearsal::blank(true)?.encode_to_vec();
        Ok(Self { cat, target, blank })
    }

    fn draft(&self) -> Result<Draft> {
        Draft::parse(PARALLEL.as_bytes(), &self.cat)
    }

    fn read(&self, t: u64, pos: u8, dirty: bool, bytes: &[u8]) -> Result<VacantGrid> {
        VacantGrid::example(t, pos, dirty, listing(), &self.target, bytes.to_vec())
    }

    fn placement(&self, d: &Draft) -> Result<Placement> {
        let s = Start::new(
            d,
            &self.cat,
            self.read(1, 4, false, &self.blank)?,
            self.read(2, 4, false, &self.blank)?,
            7,
        )?;
        let review = s.review();
        assert_eq!(review["routing"], "linked_parallel");
        assert_eq!(review["routing_changes"][0]["row"], 2);
        assert_eq!(review["routing_changes"][1]["row"], 0);
        assert_eq!(
            review["routing_changes"][2]["points"],
            json!({"split":1,"mix":5})
        );
        assert_eq!(review["min_placement_requests"], 7);
        assert_eq!(review["max_placement_requests"], 7);
        let id = review["start_id"].as_str().unwrap().to_owned();
        s.placement(
            &id,
            self.read(3, 4, false, &self.blank)?,
            self.read(4, 7, false, &self.blank)?,
        )
    }

    fn add(&self, p: &mut Preset, r: usize, c: usize, id: u32) -> Result<()> {
        p.chains[r].models[c] = synthetic(&self.cat.trial(id)?);
        p.bypass[r].columns[c].scene_mode = Some(false);
        p.bypass[r].columns[c].scenes = vec![Flag { bypass: false }; 8];
        Ok(())
    }

    fn phases(&self, base: &[u8], extend: bool) -> Result<Vec<Vec<u8>>> {
        let mut reads = vec![base.to_vec()];
        let mut p = Preset::decode(base)?;
        p.chains[2].in_portid = 7;
        p.chains[2].out_portid = 19;
        reads.push(p.encode_to_vec());
        p.chains[0].out_portid = 16;
        reads.push(p.encode_to_vec());
        p.chains[2].split_control_points = vec![Split { split: 1, mix: 5 }];
        reads.push(p.encode_to_vec());
        if !extend {
            self.add(&mut p, 0, 0, 10)?;
            reads.push(p.encode_to_vec());
        }
        for (r, c, id) in [(2, 1, 37), (3, 1, 37), (2, 7, 10)] {
            self.add(&mut p, r, c, id)?;
            reads.push(p.encode_to_vec());
        }
        Ok(reads)
    }

    fn active(&self) -> Result<Session> {
        let d = self.draft()?;
        let make = || self.placement(&d);
        let plan = make()?;
        let build = plan.review()["build_id"].as_str().unwrap().to_owned();
        let mut permit = plan.authorize(&build)?;
        let intent = permit.record()?;
        let reads = self.phases(&self.blank, false)?;
        let observe = |i: usize| self.read(5 + i as u64, 7, i != 0, &reads[i]);
        permit.begin(observe(0)?)?;
        for i in 1..reads.len() {
            assert_eq!(permit.request(i as u64)?.0, wire::GRID);
            permit.accept(observe(i)?)?;
        }
        let receipt = serde_json::to_vec_pretty(&permit.completed_report()?)?;
        let final_grid = reads.last().unwrap();
        let placed = make()?.verify(
            &intent,
            &receipt,
            observe,
            self.read(14, 7, true, final_grid)?,
        )?;
        let initial = placed.initial()?;
        assert_eq!(initial.review()["request_count"], 0);
        initial.verify(
            None,
            |_| unreachable!(),
            self.read(15, 7, true, final_grid)?,
        )
    }
}

impl Session {
    pub(in crate::qc) fn plugin_routing_target() -> Result<Vec<u8>> {
        let neutral = super::super::super::simulation::neutral_grid("Test", true)?;
        Ok(
            crate::qc::source::repository::tests::routing_catalog_with_plugin(
                &neutral.encode()?,
                true,
            ),
        )
    }

    // The persistence tests enter through the same checked placement and
    // revision replay as an operator reopening a working session.
    pub(in crate::qc) fn parallel_save_sample() -> Result<(Self, Draft)> {
        let f = Fixture::new()?;
        let c = &f.cat;
        let d = f
            .draft()?
            .revise(c, "R4C2", LEVEL, None, json!(-6))?
            .revise(c, MIX, "PAN B", None, json!(7))?
            .revise(c, MIX, A, Some('B'), json!(-4))?;
        let draft = Draft::parse(d.yaml()?.as_bytes(), c)?;
        let session = f.active()?;
        let initial = session.current().working_grid();
        let bound = session.next(&draft, c)?;
        let delta = session.delta(&bound, session.current(), Some(c))?;
        let mut reads = vec![('A', initial.to_vec())];
        for step in delta.steps {
            let next = step.project(&bound, &reads.last().unwrap().1)?;
            reads.push((step.next_scene(), next));
        }
        let plan = || {
            f.active()?
                .preview(&draft, c, f.read(16, 7, true, initial)?)
        };
        let observe = |i: usize| {
            let (scene, bytes) = &reads[i];
            let grid = f.read(17 + i as u64, 7, true, bytes)?;
            let mut report = grid.report(true)?;
            report["binding"]["active_scene"] = json!(*scene as u8 - b'A');
            report["active_scene"] = json!(scene);
            VacantGrid::decode(
                &serde_json::to_vec_pretty(&report)?,
                bytes,
                &listing(),
                &f.target,
            )
        };
        let update = plan()?;
        assert_eq!(update.review()["scene_selections"], json!(["B", "A"]));
        let id = update.review()["build_id"].as_str().unwrap().to_owned();
        let mut permit = update.authorize(&id)?;
        let intent = permit.record()?;
        permit.begin(observe(0)?)?;
        for i in 1..reads.len() {
            permit.request(i as u64)?;
            permit.accept(observe(i)?)?;
        }
        let receipt = serde_json::to_vec_pretty(&permit.completed_report()?)?;
        let verified = plan()?.verify(
            Some((&intent, &receipt)),
            observe,
            f.read(50, 7, true, &reads.last().unwrap().1)?,
        )?;
        assert_eq!(verified.preview_cached(&draft, c)?["request_count"], 0);
        Ok((verified, draft))
    }
}

#[test]
fn two_identical_positions_keep_independent_sparse_edits_and_mixer_defaults() -> Result<()> {
    let f = Fixture::new()?;
    let d = f.draft()?;
    independent(&f.active()?, &d)?;
    let c = &f.cat;
    let info = c.tone_models(Some(11000))?;
    assert_eq!(
        info["models"][0]["catalog_session"]["scene_numeric_keys"],
        json!([A, B])
    );
    let trace = d.check()?;
    assert_eq!(trace["common_input"], json!(["R1C1"]));
    assert_eq!(trace["branch_a"], json!(["R3C2"]));
    assert_eq!(trace["branch_b"], json!(["R4C2"]));
    assert_eq!(trace["common_output"], json!(["R3C8"]));
    let active = f.active()?;
    let before = active.current().working_grid();
    for (at, key, n) in [
        ("R3C2", LEVEL, -6),
        ("R4C2", LEVEL, -6),
        (MIX, A, -3),
        (MIX, B, -4),
        (MIX, "PAN A", 2),
        (MIX, "PAN B", 8),
    ] {
        let revision = d.revise(c, at, key, None, json!(n))?;
        let report = active.preview_cached(&revision, c)?;
        assert_eq!(report["request_count"], 1);
        assert_eq!(report["changes"][0]["at"], at);
        assert_eq!(report["changes"][0]["control"], key);
        let test = rehearse(c, &d, &revision)?;
        assert_eq!(test["initial_routing_requests"], 3);
        assert_eq!(test["revision_requests"], 1);
        assert_eq!(test["repeat_requests"], 0);
    }
    let changed = d.revise(c, "R4C2", LEVEL, None, json!(-6))?;
    let next = active.next(&changed, c)?;
    let delta = active.delta(&next, active.current(), Some(c))?;
    let projected = Preset::decode(delta.projected.as_slice())?;
    for (slot, v) in [(2, 0.25), (3, 0.0625)] {
        assert_eq!(
            projected.chains[slot].models[1].params[0].param_values[0].normalized()?,
            v
        );
    }
    let body = delta.steps[0].request(&next, 1, 0)?.1;
    wire::match_scalar(&body, 1, 3, 1, 0, 0.0625)?;
    let mut wrong = Preset::decode(before)?;
    wrong.chains[2].models[1].params[0]
        .param_values
        .fill(ParamValue::from_float(0.0625));
    assert!(
        delta.steps[0]
            .compare(&next, before, &wrong.encode_to_vec())
            .is_err()
    );
    assert_eq!(active.preview_cached(&d, c)?["request_count"], 0);
    active.into_save(&d)?;
    Ok(())
}

#[test]
fn linked_settings_group_scene_visits_and_prevent_split_or_control_drift() -> Result<()> {
    let f = Fixture::new()?;
    let c = &f.cat;
    let d = f.draft()?;
    let next = d.revise(c, MIX, B, Some('B'), json!(-4))?.revise(
        c,
        "R3C8",
        "TONE",
        Some('B'),
        json!(8),
    )?;
    let result = rehearse(c, &d, &next)?;
    assert_eq!(result["revision_requests"], 6);
    assert_eq!(result["repeat_requests"], 0);
    let active = f.active()?;
    let moved = Draft::parse(PARALLEL.replace("merge: 6", "merge: 7").as_bytes(), c)?;
    assert_eq!(active.preview_cached(&moved, c)?["request_count"], 1);
    let pan = d.revise(c, MIX, "PAN A", Some('B'), json!(2))?;
    assert!(active.preview_cached(&pan, c).is_err());
    let original = active.current().working_grid();
    for issue in ["moved", "balance", "dry", "manual route", "other changes"] {
        let mut p = Preset::decode(original)?;
        match issue {
            "moved" => p.chains[2].split_control_points[0].mix += 1,
            "balance" => p.chains[2].combined_splitter[0].params[2]
                .param_values
                .fill(ParamValue::from_float(0.1)),
            "dry" => p.bypass[3].columns[1].scenes.fill(Flag { bypass: true }),
            "manual route" => p.chains[3].out_portid = 19,
            _ => p.chains[3].input_control[0].params[0]
                .param_values
                .fill(ParamValue::from_float(0.98)),
        }
        assert!(
            Delta::observed(&active.bound, &active.actual, original, &p.encode_to_vec()).is_err(),
            "{issue}"
        );
    }
    Ok(())
}

#[test]
fn manual_pan_conflicts_before_writing_and_can_be_adopted_with_zero_requests() -> Result<()> {
    let f = Fixture::new()?;
    let c = &f.cat;
    let d = f.draft()?;
    let s = f.active()?;
    let mut p = Preset::decode(s.current().working_grid())?;
    p.chains[2].mixer[0].params[3]
        .param_values
        .fill(ParamValue::from_float(0.75));
    let fresh = f.read(16, 7, true, &p.encode_to_vec())?;
    let drive = d.revise(c, "R4C2", LEVEL, None, json!(-3))?;
    let cached = s.preview_cached(&drive, c)?;
    let allowed = s.delta(&s.next(&drive, c)?, &fresh, Some(c))?;
    assert_eq!(allowed.review["request_count"], 1);
    assert_ne!(allowed.review["preview_id"], cached["preview_id"]);
    assert_eq!(allowed.review["pending_manual_changes"][0]["at"], MIX);
    assert_eq!(
        allowed.review["pending_manual_changes"][0]["control"],
        "PAN B"
    );
    let accepted = s.delta(&s.bound, &fresh, Some(c))?;
    let proposal = Draft::parse(
        accepted.review["manual_revision"]["yaml"]
            .as_str()
            .unwrap()
            .as_bytes(),
        c,
    )?;
    let adopt = s.delta(&s.next(&proposal, c)?, &fresh, Some(c))?;
    assert_eq!(adopt.review["request_count"], 0);
    assert_eq!(adopt.review["pending_manual_changes"], json!([]));
    let both = drive.revise(c, MIX, "PAN B", None, json!(4))?;
    let blocked = s.preview(&both, c, fresh)?;
    assert_eq!(blocked.review()["request_count"], 0);
    assert_eq!(blocked.review()["conflicts"][0]["before"], 7.5);
    let id = blocked.review()["build_id"].as_str().unwrap().to_owned();
    assert!(blocked.authorize(&id).is_err());
    Ok(())
}

impl Fixture {
    fn serial(&self) -> Result<Session> {
        let base = draft(&self.cat, json!({"R1C1":{"id":10}}))?;
        let bound = Binding::new(&base, &self.cat, Purpose::Working)?;
        let mut grid = Preset::decode(self.blank.as_slice())?;
        self.add(&mut grid, 0, 0, 10)?;
        let data = grid.encode_to_vec();
        let defaults = bound.inspect(&data, true)?;
        Ok(Session {
            history: History {
                last_structure: None,
                baseline: self.read(1, 4, false, &self.blank)?,
                defaults: defaults.clone(),
                start_id: "synthetic".into(),
                revision: 1,
            },
            bound,
            current: self.read(2, 7, true, &data)?,
            actual: defaults,
            pending: json!([]),
            manual_revision: None,
        })
    }
}

#[test]
fn approved_extension_connects_the_second_path_once_without_replacing_the_original() -> Result<()> {
    let f = Fixture::new()?;
    let c = &f.cat;
    let base = draft(c, json!({"R1C1":{"id":10}}))?;
    let next = f.draft()?.revise(c, MIX, B, None, json!(-6))?;
    let mut grid = Preset::decode(f.serial()?.current().working_grid())?;
    grid.chains[0].models[0].params[0]
        .param_values
        .fill(ParamValue::from_float(0.7));
    let before = grid.encode_to_vec();
    let reads = f.phases(&before, true)?;
    let plan = |d: &Draft| f.serial()?.extend(d, c, f.read(3, 7, true, &before)?);
    let blocked = next.revise(c, "R1C1", "DISTORTION", None, json!(9))?;
    let conflict = plan(&blocked)?;
    assert_eq!(conflict.review()["request_count"], 0);
    let id = conflict.review()["preview_id"].as_str().unwrap().to_owned();
    assert!(conflict.authorize(&id).is_err());
    let cached = f.serial()?.preview_cached(&next, c)?;
    assert!(
        plan(&next)?
            .authorize(cached["preview_id"].as_str().unwrap())
            .is_err()
    );
    let extended = plan(&next)?;
    let review = extended.review();
    assert_eq!(review["requires_routing_approval"], true);
    assert_eq!(review["routing_changes"].as_array().unwrap().len(), 3);
    assert_eq!(review["insertions"], 3);
    assert_eq!(review["request_count"], 6);
    assert_eq!(review["max_request_count"], 7);
    assert_eq!(review["selection_requests"], 0);
    let id = review["preview_id"].as_str().unwrap().to_owned();
    let mut permit = extended.authorize(&id)?;
    let intent = permit.record()?;
    let observe = |i: usize| f.read(4 + i as u64, 7, true, &reads[i]);
    permit.begin(observe(0)?)?;
    for (i, read) in reads.iter().enumerate().skip(1) {
        permit.request(i as u64)?;
        if i <= 3 {
            let mut wrong = Preset::decode(read.as_slice())?;
            wrong.chains[0].models[0].params[0]
                .param_values
                .fill(ParamValue::from_float(0.71));
            assert!(
                permit
                    .accept(f.read(4 + i as u64, 7, true, &wrong.encode_to_vec())?)
                    .is_err()
            );
        }
        permit.accept(observe(i)?)?;
    }
    let receipt = serde_json::to_vec_pretty(&permit.completed_report()?)?;
    let update = plan(&next)?.verify(
        c,
        &intent,
        &receipt,
        observe,
        f.read(12, 7, true, reads.last().unwrap())?,
    )?;
    assert_eq!(update.review()["request_count"], 1);
    assert_eq!(update.review()["changes"][0]["control"], B);
    assert_eq!(update.review()["pending_manual_changes"][0]["at"], "R1C1");
    let r = rehearse(c, &base, &next)?;
    assert_eq!(r["revision_routing_requests"], 3);
    assert_eq!(r["revision_insertions"], 3);
    assert_eq!(r["revision_requests"], 7);
    assert_eq!(r["repeat_requests"], 0);
    let linked = draft(c, json!({"R1C1":{"id":10},"R3C2":{"id":37}}))?;
    assert_eq!(rehearse(c, &base, &linked)?["revision_routing_requests"], 2);
    assert_eq!(rehearse(c, &linked, &next)?["revision_routing_requests"], 1);
    Ok(())
}

#[test]
fn missing_catalog_helpers_wrong_blank_and_rewiring_never_reach_a_permit() -> Result<()> {
    let f = Fixture::new()?;
    let d = f.draft()?;
    let wrong = measured("device", 0.25)?;
    let missing = draft(&wrong, json!({"R1C1":{"id":37},"R3C1":{"id":37}}))?;
    assert!(Start::validate_request(&missing, &wrong).is_err());
    let bound = Binding::new(&d, &f.cat, Purpose::Working)?;
    for issue in ["port", "balance", "bypass", "split", "extras", "assignment"] {
        let mut p = Preset::decode(f.blank.as_slice())?;
        match issue {
            "port" => p.chains[3].in_portid = 1,
            "balance" => p.chains[2].splitter[0].params[0]
                .param_values
                .fill(ParamValue::from_float(0.3)),
            "bypass" => p.chains[2].mix_bypass[0].bypass = true,
            "split" => p.chains[2].split_control_points = vec![Split { split: 2, mix: 4 }],
            "extras" => p.chains[3].split_control_points = vec![Split { split: 2, mix: 4 }],
            _ => p.chains[2].mixer[0].params[1].scene_mode = true,
        }
        assert!(bound.routes(&p.encode_to_vec(), None).is_err(), "{issue}");
    }
    let mut identity = Preset::decode(f.blank.as_slice())?;
    identity.chains[2].in_portid = 7;
    identity.chains[2].out_portid = 19;
    let mut extra = identity.encode_to_vec();
    // An otherwise unprojected preset field must also be preserved.
    prost::encoding::encode_key(42, prost::encoding::WireType::Varint, &mut extra);
    prost::encoding::encode_varint(1, &mut extra);
    assert!(compare::route(&f.blank, &extra, 2, Some((7, 19)), None).is_err());
    Ok(())
}
