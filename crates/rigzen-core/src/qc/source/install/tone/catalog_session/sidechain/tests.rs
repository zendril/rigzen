use super::*;
use crate::qc::{
    preset::{Flag, ParamValue, Split},
    source::{
        repository::{Measurement, tests::sidechain_catalog},
        tests::neutral_grid,
    },
    wire::catalog_rehearse::synthetic,
};

mod trials;

const PARAM: usize = 6;

fn fixture() -> Result<(Catalog, Draft, Preset)> {
    fixture_for(MODEL)
}

fn fixture_for(sink: u32) -> Result<(Catalog, Draft, Preset)> {
    fixture_with(sink, &sidechain_catalog())
}

fn fixture_with(sink: u32, raw: &[u8]) -> Result<(Catalog, Draft, Preset)> {
    let mut catalog = Catalog::from_target(raw)?;
    catalog.add_observations(
        &catalog.target_sha()?,
        &digest(b"device"),
        [(
            sink,
            Measurement {
                bypass: true,
                ..Default::default()
            },
        )]
        .into(),
    )?;
    let draft = Draft::parse(
        r#"format: rigzen.tone
version: 1
name: Key
blocks:
  R1C1: {id: 10}
  R1C3: {id: 5018}
"#
        .replace("5018", &sink.to_string())
        .as_bytes(),
        &catalog,
    )?;
    let mut grid = Preset::decode(neutral_grid()?.as_slice())?;
    grid.name.clear();
    grid.side_chain_follow_exists = Some(true);
    for (i, r) in grid.chains.iter_mut().enumerate() {
        r.in_portid = u32::from(i == 0);
        r.out_portid = if i == 0 { 19 } else { 0 };
        r.split_control_points = if i % 2 == 0 {
            vec![Split { split: -1, mix: -1 }]
        } else {
            vec![]
        };
        for b in &mut r.models {
            b.hash = 0;
            b.sidechain_source_flag = Some(false);
            b.sidechain_sink_flag = Some(false);
        }
        r.input_control[0].sidechain_source_flag = Some(false);
    }
    for (col, id) in [(0, 10), (2, sink)] {
        let b = &mut grid.chains[0].models[col];
        *b = synthetic(&catalog.trial(id)?);
        b.sidechain_source_flag = Some(false);
        b.sidechain_sink_flag = Some(false);
        grid.bypass[0].columns[col].scene_mode = Some(false);
        grid.bypass[0].columns[col].scenes = vec![Flag { bypass: false }; 8];
    }
    let b = &mut grid.chains[0].models[2];
    b.params
        .resize_with(catalog.native_parameter_count(sink)?, Default::default);
    b.params[catalog.sidechain_control(sink).unwrap().0] = Param {
        expression: Some(0),
        expression_min: Some(0.0),
        expression_max: Some(1.0),
        dynamic_steps: FIXED
            .into_iter()
            .chain(["Chief DS1"])
            .map(String::from)
            .collect(),
        dynamic_icons: vec!["icon".into(); 15],
        dynamic_metadata: vec![String::new(); 14]
            .into_iter()
            .chain(["R1 C1".into()])
            .collect(),
        param_values: vec![ParamValue::from_float(0.0); 8],
        ..Default::default()
    };
    Ok((catalog, draft, grid))
}

impl Session {
    pub(in crate::qc) fn sidechain_save_sample() -> Result<(Self, Draft, Catalog)> {
        let (catalog, draft, mut grid) = fixture()?;
        let target = draft.revise(&catalog, "R1C3", "sidechain", None, json!("R1C1"))?;
        let observed = grid.encode_to_vec();
        enable(&mut grid);
        let enabled = grid.encode_to_vec();
        let read = |t, pos, dirty, raw: &[u8]| {
            VacantGrid::example(
                t,
                pos,
                dirty,
                super::super::tests::listing(),
                &sidechain_catalog(),
                raw.to_vec(),
            )
        };
        let make = || {
            let bound = Binding::new(&draft, &catalog, Purpose::Working)?;
            let defaults = bound.inspect(&observed, true)?;
            let session = Session {
                history: History {
                    last_structure: None,
                    baseline: read(1, 4, false, &rehearsal::blank(true)?.encode_to_vec())?,
                    defaults: defaults.clone(),
                    start_id: digest(b"synthetic start"),
                    revision: 1,
                },
                current: read(2, 7, true, &observed)?,
                actual: defaults,
                bound,
                pending: json!([]),
                manual_revision: None,
            };
            session.preview(&target, &catalog, read(3, 7, true, &observed)?)
        };
        let edit = make()?;
        let id = edit.review()["build_id"].as_str().unwrap().to_owned();
        let mut permit = edit.authorize(&id)?;
        let reads = |n| {
            read(
                4 + n as u64,
                7,
                true,
                if n == 0 { &observed } else { &enabled },
            )
        };
        let record = permit.record()?;
        permit.begin(reads(0)?)?;
        permit.request(1)?;
        permit.accept(reads(1)?)?;
        let receipt = serde_json::to_vec_pretty(&permit.completed_report()?)?;
        let session = make()?.verify(
            Some((&record, &receipt)),
            reads,
            read(6, 7, true, &enabled)?,
        )?;
        Ok((session, target, catalog))
    }
}

#[test]
fn resolve_keeps_dynamic_sidechain_metadata_in_the_protected_session() -> Result<()> {
    let (session, draft, _) = Session::sidechain_save_sample()?;
    let before = session.status()?;
    let result = session.resolve_sound(&draft.id()?)?;
    assert!(result.yaml.is_none());
    assert_eq!(
        result.reconstruction.status,
        crate::sound::Status::RequiresSession
    );
    for field in ["dynamic_steps", "dynamic_icons", "dynamic_metadata"] {
        assert!(
            result
                .reconstruction
                .requirements
                .iter()
                .any(
                    |r| r.path.starts_with("/qc/blocks/R1C3/controls/") && r.reason.contains(field)
                )
        );
    }
    assert_eq!(session.status()?, before);
    Ok(())
}

fn enable(p: &mut Preset) {
    p.chains[0].models[0].sidechain_source_flag = Some(true);
    let sink = &mut p.chains[0].models[2];
    sink.sidechain_sink_flag = Some(true);
    sink.params
        .iter_mut()
        .find(|p| !p.dynamic_steps.is_empty())
        .unwrap()
        .param_values
        .fill(ParamValue::from_float(1.0));
}

#[test]
fn existing_verified_pair_can_choose_the_one_observed_source_and_turn_it_off() -> Result<()> {
    let (c, prior, mut grid) = fixture()?;
    let d = prior.revise(&c, "R1C3", "sidechain", None, json!("R1C1"))?;
    let info = c.tone_models(Some(MODEL))?;
    assert_eq!(
        info["models"][0]["sidechain"]["connected_scope"]["source_model"],
        10
    );
    assert_eq!(
        d.check()?["sidechains"][0]["connected_revision_candidate"],
        true
    );
    assert!(Start::validate_request(&d, &c).is_err());
    assert!(rehearse(&c, &prior, &d).is_err());
    let old = Binding::new(&prior, &c, Purpose::Working)?;
    let bytes = grid.encode_to_vec();
    let initial = old.inspect(&bytes, false)?;
    let next = old.continuation(&d, &c, Purpose::Working)?;
    let edit = Delta::new(&initial, &initial, &initial, &next, &bytes, Some(&c))?;
    assert_eq!(edit.review["request_count"], 1);
    assert_eq!(edit.review["sidechain"]["source"], "R1C1");
    assert_eq!(edit.review["sidechain"]["dynamic_menu_verified"], true);
    let (cmd, body) = edit.steps[0].request(&next, 4, 0)?;
    assert_eq!(cmd, wire::GRID);
    wire::match_scalar(&body, 4, 0, 2, 6, 1.0)?;
    enable(&mut grid);
    let applied = grid.encode_to_vec();
    edit.steps[0].compare(&next, &bytes, &applied)?;
    assert_eq!(edit.projected, applied);
    assert!(require_no_sidechain(&d).is_err());
    require_no_sidechain(&prior)?;
    assert!(Delta::observed(&old, &initial, &bytes, &applied).is_err());
    assert!(Delta::observed(&next, &initial, &applied, &bytes).is_err());
    let mut different = d.clone();
    let sink = different.doc.blocks.remove("R1C3").unwrap();
    different.doc.blocks.insert("R1C4".into(), sink);
    // A new address needs its own observed selector and flags.
    assert!(
        Link::resolve(&different)?
            .unwrap()
            .inspect(&applied)
            .is_err()
    );
    let repeat = Delta::new(&initial, &initial, &initial, &next, &applied, Some(&c))?;
    assert_eq!(repeat.review["request_count"], 0);
    let off = d.revise(&c, "R1C3", "sidechain", None, json!("Off"))?;
    let cleared = next.continuation(&off, &c, Purpose::Working)?;
    let undo = Delta::new(&initial, &initial, &initial, &cleared, &applied, Some(&c))?;
    assert_eq!(undo.projected, bytes);
    let (_, body) = undo.steps[0].request(&cleared, 5, 0)?;
    wire::match_scalar(&body, 5, 0, 2, 6, 0.0)?;
    assert!(next.continuation(&prior, &c, Purpose::Working).is_err());
    cleared.continuation(&prior, &c, Purpose::Working)?;
    let mut current = json!({"working":{}});
    status(&d, &applied, &mut current)?;
    assert_eq!(current["working"]["R1C3"]["sidechain"], "R1C1");
    let physical = d.revise(&c, "R1C3", "sidechain", None, json!("In 1"))?;
    assert!(old.continuation(&physical, &c, Purpose::Working).is_err());
    Ok(())
}

#[test]
fn matching_sources_check_the_real_sink_and_never_send_a_catalog_ordinal() -> Result<()> {
    for (id, index) in [
        (5018, 6),
        (5019, 6),
        (5020, 6),
        (5021, 6),
        (16007, 1),
        (16008, 6),
        (16013, 6),
        (24004, 10),
        (24007, 10),
    ] {
        let (catalog, draft, mut grid) = fixture_for(id)?;
        let proposed = draft.revise(&catalog, "R1C3", "sidechain", None, json!("R1C1"))?;
        let current = Binding::new(&draft, &catalog, Purpose::Working)?;
        let next = current.continuation(&proposed, &catalog, Purpose::Working)?;
        let before = grid.encode_to_vec();
        let initial = current.inspect(&before, false)?;
        let delta = Delta::new(&initial, &initial, &initial, &next, &before, Some(&catalog))?;
        assert_eq!(delta.review["sidechain"]["model"], id);
        assert_eq!(delta.steps.len(), 1);
        let (_, request) = delta.steps[0].request(&next, 2, 0)?;
        wire::match_scalar(&request, 2, 0, 2, index, 1.0)?;
        enable(&mut grid);
        let after = grid.encode_to_vec();
        delta.steps[0].compare(&next, &before, &after)?;
        assert_eq!(next.saved_route(&after)?.unwrap()["model"], id);
        assert!(scalar(&proposed, &after, Slot::cell(0, 2), id, index, 0.0).is_err());
        let off = proposed.revise(&catalog, "R1C3", "sidechain", None, json!("Off"))?;
        let cleared = next.continuation(&off, &catalog, Purpose::Working)?;
        let undo = Delta::new(
            &initial,
            &initial,
            &initial,
            &cleared,
            &after,
            Some(&catalog),
        )?;
        assert_eq!(undo.projected, before);
        let (_, request) = undo.steps[0].request(&cleared, 3, 0)?;
        wire::match_scalar(&request, 3, 0, 2, index, 0.)?;
        grid.chains[0].models[2].hash = if id == MODEL { 5021 } else { MODEL };
        assert!(next.saved_route(&grid.encode_to_vec()).is_err());
        grid.chains[0].models[2].hash = id;
        grid.chains[0].models[2].params.pop();
        assert!(next.saved_route(&grid.encode_to_vec()).is_err());
    }
    Ok(())
}

#[test]
fn another_shape_or_different_declaration_is_not_an_authorized_selector() -> Result<()> {
    let catalog = Catalog::from_target(&sidechain_catalog())?;
    for id in [16011, 16012] {
        assert!(catalog.sidechain_control(id).is_some());
        assert!(Selector::declared(&catalog, id).is_none());
        assert!(scope(&catalog, id).is_none());
    }
    Ok(())
}

#[test]
fn sidechain_requires_one_explicit_shared_mode() -> Result<()> {
    let (_, _, grid) = fixture()?;
    let selector = grid.chains[0].models[2].params[PARAM].encode_to_vec();
    let mode = flag(&selector, &fields(&selector, 0..selector.len())?, 4, false)?;
    assert_eq!(shared_selector(&selector, 0..selector.len())?.len(), 8);
    for replacement in [&[][..], &[32, 128, 0], &[32, 0, 32, 0]] {
        let mut changed = selector.clone();
        changed.splice(mode - 1..=mode, replacement.iter().copied());
        assert!(!Param::decode(changed.as_slice())?.scene_mode);
        assert!(shared_selector(&changed, 0..changed.len()).is_err());
    }
    Ok(())
}

#[test]
fn rejects_stale_menus_assignments_grid_changes_and_partial_flags() -> Result<()> {
    let (c, prior, grid) = fixture()?;
    let draft = prior.revise(&c, "R1C3", "sidechain", None, json!("R1C1"))?;
    let link = Link::resolve(&draft)?.unwrap();
    let raw = grid.encode_to_vec();
    let mut wrong_address = Preset::decode(raw.as_slice())?;
    wrong_address.chains[0].models[2].params[6].dynamic_metadata[14] = "R1 C2".into();
    assert!(link.project(&wrong_address.encode_to_vec()).is_err());
    for stale in [
        "follow",
        "missing",
        "sink",
        "source",
        "input",
        "cell",
        "port",
        "split",
        "other",
        "label",
        "duplicate",
        "order",
        "count",
        "scene",
        "expression",
        "value",
        "different",
        "metadata",
    ] {
        let mut p = Preset::decode(raw.as_slice())?;
        let selector = &mut p.chains[0].models[2].params[6];
        match stale {
            "follow" => p.side_chain_follow_exists = Some(false),
            "missing" => p.chains[0].models[0].sidechain_source_flag = None,
            "sink" => p.chains[0].models[2].sidechain_sink_flag = Some(true),
            "source" => p.chains[0].models[0].sidechain_source_flag = Some(true),
            "input" => p.chains[0].input_control[0].sidechain_source_flag = Some(true),
            "cell" => p.chains[0].models[1].hash = 10,
            "port" => p.chains[0].out_portid = 0,
            "split" => p.chains[0].split_control_points[0].split = 1,
            "other" => p.chains[3].models[2].sidechain_source_flag = Some(true),
            "label" => selector.dynamic_steps[14] = "R1C2".into(),
            "duplicate" => selector.dynamic_steps.push("R1C1".into()),
            "order" => selector.dynamic_steps.swap(2, 3),
            "count" => selector.dynamic_icons.clear(),
            "scene" => selector.scene_mode = true,
            "expression" => selector.expression = Some(1),
            "value" => selector.param_values.fill(ParamValue::from_float(0.5)),
            "different" => selector.param_values[7] = ParamValue::from_float(1.0),
            _ => selector.dynamic_metadata[5] = "unknown".into(),
        }
        assert!(link.project(&p.encode_to_vec()).is_err(), "{stale}");
    }
    let old = Binding::new(&prior, &c, Purpose::Working)?;
    let checked = old.continuation(&draft, &c, Purpose::Working)?;
    let mut changed = grid;
    enable(&mut changed);
    changed.scene_labels[6] = "Unrelated".into();
    assert!(
        Step::Sidechain(link)
            .compare(&checked, &raw, &changed.encode_to_vec())
            .is_err()
    );
    Ok(())
}

#[test]
fn one_upstream_source_moves_only_with_a_matching_live_menu() -> Result<()> {
    let (catalog, prior, mut p) = fixture()?;
    let moved = prior.chain(
        &catalog,
        &json!({"operation":"move","at":"R1C1","to":"R1C2"}),
    )?;
    let old = Draft::parse(moved["yaml"].as_str().unwrap().as_bytes(), &catalog)?;
    let moved = old.chain(
        &catalog,
        &json!({"operation":"move","at":"R1C3","to":"R1C8"}),
    )?;
    let old = Draft::parse(moved["yaml"].as_str().unwrap().as_bytes(), &catalog)?;
    let draft = old.revise(&catalog, "R1C8", "sidechain", None, json!("R1C2"))?;
    let link = Link::resolve(&draft)?.unwrap();
    let current = Binding::new(&old, &catalog, Purpose::Working)?;
    let next = current.continuation(&draft, &catalog, Purpose::Working)?;
    p.chains[0].models.swap(0, 1);
    p.chains[0].models.swap(2, 7);
    p.bypass[0].columns.swap(0, 1);
    p.bypass[0].columns.swap(2, 7);
    assert!(link.inspect(&p.encode_to_vec()).is_err());
    p.chains[0].models[7].params[PARAM].dynamic_metadata[14] = "R1 C2".into();
    let raw = p.encode_to_vec();
    let initial = current.inspect(&raw, false)?;
    let delta = Delta::new(&initial, &initial, &initial, &next, &raw, Some(&catalog))?;
    assert_eq!(delta.steps.len(), 1);
    let (_, request) = delta.steps[0].request(&next, 3, 0)?;
    wire::match_scalar(&request, 3, 0, 7, 6, 1.)?;
    p.chains[0].models[1].sidechain_source_flag = Some(true);
    p.chains[0].models[7].sidechain_sink_flag = Some(true);
    p.chains[0].models[7].params[PARAM]
        .param_values
        .fill(ParamValue::from_float(1.));
    let applied = p.encode_to_vec();
    delta.steps[0].compare(&next, &raw, &applied)?;
    assert_eq!(
        Delta::new(
            &initial,
            &initial,
            &initial,
            &next,
            &applied,
            Some(&catalog)
        )?
        .steps
        .len(),
        0
    );
    let off = draft.revise(&catalog, "R1C8", "sidechain", None, json!("Off"))?;
    assert_eq!(Link::resolve(&off)?.unwrap().project(&applied)?, raw);
    assert!(source_allowed(&catalog, 10));
    assert!(!source_allowed(&catalog, 5018));
    assert!(!source_model(13008));
    assert!(!source_model(10004));
    assert!(source_model(16005));
    p.chains[0].models[1].hash = 16005;
    let another = Link {
        source_model: 16005,
        ..link
    };
    assert!(another.inspect(&p.encode_to_vec()).is_err());
    p.chains[0].models[7].params[PARAM].dynamic_steps[14] = "Gain".into();
    assert!(another.inspect(&p.encode_to_vec())?.enabled);
    Ok(())
}
