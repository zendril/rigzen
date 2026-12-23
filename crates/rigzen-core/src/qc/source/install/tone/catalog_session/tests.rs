//! All observations are synthetic, including the local model measurements.
//! No item created here can be supplied to a production command.
use super::*;
use crate::qc::{
    assets::{Asset, Kind},
    preset::{Flag, ParamValue, Preset},
    source::{
        repository::{
            Measurement,
            tests::{loader_catalog, verification_catalog},
        },
        tests::neutral_grid,
    },
    wire::catalog_rehearse::synthetic,
};
use prost::Message;

mod coupled;
mod extension;
mod microphones;
mod modes;
mod routing;
mod scenes;

const LEVEL: &str = "Level (dB)";

fn independent(session: &Session, draft: &Draft) -> Result<String> {
    let result = session.resolve_sound(&draft.id()?)?;
    let yaml = result
        .yaml
        .unwrap_or_else(|| panic!("{:?}", result.reconstruction));
    let source = crate::source::Source::parse(yaml.as_bytes())?;
    let mut grid = crate::qc::source::install::decode_working(session.current.working_grid())?;
    grid.name = draft.doc.name.clone();
    assert_eq!(
        source.build()?.report["qc"]["sha256"],
        digest(&grid.encode()?)
    );
    Ok(yaml)
}

#[test]
fn resolve_catalog_accepts_observed_defaults_only_after_verification() -> Result<()> {
    let cat = measured("device", 0.25)?;
    let d = sound(&cat)?;
    assert!(placed(&cat, &d, 0.25)?.resolve_sound(&d.id()?).is_err());
    let session = active(&cat, &d)?;
    assert!(session.resolve_sound("stale").is_err());
    let yaml = independent(&session, &d)?;
    assert!(!yaml.contains(&digest(b"device")));
    assert!(!yaml.contains("catalog_sha256"));
    let rebuilt = crate::sound::rehearse_qc(yaml.as_bytes(), "other", None, None)?;
    assert_eq!(rebuilt["repeat"]["configuration_operations"], 0);
    assert_eq!(rebuilt["device_write_allowed"], false);
    assert!(
        rebuilt["deployment_blockers"]
            .as_array()
            .unwrap()
            .contains(&json!("unverified_qc_model_layouts"))
    );
    let mut offline = crate::tone::DraftGrid::default();
    offline.apply(&d, None)?;
    let result = offline.resolve_sound(&d.id()?)?;
    assert!(result.yaml.is_none());
    assert_eq!(
        result.reconstruction.status,
        crate::sound::Status::RequiresReference
    );
    Ok(())
}

fn measured(device: &str, observed: f32) -> Result<Catalog> {
    let mut cat = Catalog::from_target(&verification_catalog())?;
    let defaults = json!({"index":0,"insertion_normalized":observed});
    let scalar = Measurement {
        defaults: [(LEVEL.into(), defaults)].into(),
        settings: [(LEVEL.into(), json!({"index":0}))].into(),
        bypass: false,
    };
    let bypass = Measurement {
        bypass: true,
        ..Default::default()
    };
    cat.add_observations(
        &cat.target_sha()?,
        &digest(device.as_bytes()),
        [(37, scalar), (38, bypass)].into(),
    )?;
    Ok(cat)
}

fn draft(cat: &Catalog, blocks: Value) -> Result<Draft> {
    Draft::parse(
        &serde_json::to_vec(&json!({
            "format":"rigzen.tone","version":1,"name":"Test","blocks":blocks
        }))?,
        cat,
    )
}

fn sound(cat: &Catalog) -> Result<Draft> {
    draft(cat, json!({"R1C1":{"id":37},"R1C3":{"id":38}}))
}

#[test]
fn discover_measured_examples_only_and_never_downgrade_a_partial_trial() -> Result<()> {
    let mut cat = Catalog::from_target(&verification_catalog())?;
    let base = sound(&cat)?;
    assert!(Start::validate_request(&base, &cat).is_err());
    assert!(
        cat.tone_models(Some(37))?["models"][0]["catalog_session"]["session_candidate"].is_null()
    );
    let bypass = Measurement {
        bypass: true,
        ..Default::default()
    };
    cat.add_observations(
        &cat.target_sha()?,
        &digest(b"device"),
        [(38, bypass)].into(),
    )?;
    assert!(rehearse(&cat, &base, &base).is_err());
    let cat = measured("device", 0.25)?;
    Start::validate_request(&base, &cat)?;
    let compact = cat.tone_models(None)?;
    for (index, id) in [37, 38].into_iter().enumerate() {
        let detail = cat.tone_models(Some(id))?;
        let example = &detail["models"][0]["catalog_session"]["session_candidate"];
        assert_eq!(
            example,
            &compact["models"][index]["catalog_session"]["session_candidate"]
        );
        assert_eq!(example, &cat.session_candidate(id)?);
        assert_eq!(example["verified_edit"], true);
        assert!(!example.to_string().contains(&digest(b"device")));
    }
    assert_eq!(rehearse(&cat, &base, &base)?["working_scope_checked"], true);
    Ok(())
}

fn blank() -> Result<Vec<u8>> {
    let mut g = Preset::decode(neutral_grid()?.as_slice())?;
    g.name.clear();
    g.chains[0].in_portid = 1;
    g.chains[0].out_portid = 19;
    Ok(g.encode_to_vec())
}

pub(super) fn listing() -> Vec<u8> {
    let mut directory = vec![10, 5];
    directory.extend_from_slice(b"local");
    for _ in 0..256 {
        directory.extend_from_slice(&[58, 0]);
    }
    directory
}

fn read(t: u64, slot: u8, dirty: bool, raw: &[u8]) -> Result<VacantGrid> {
    VacantGrid::example(
        t,
        slot,
        dirty,
        listing(),
        &verification_catalog(),
        raw.to_vec(),
    )
}

fn start(cat: &Catalog, draft: &Draft) -> Result<Start> {
    Start::new(
        draft,
        cat,
        read(1, 4, false, &blank()?)?,
        read(2, 4, false, &blank()?)?,
        7,
    )
}

fn place(cat: &Catalog, draft: &Draft) -> Result<Placement> {
    let plan = start(cat, draft)?;
    let id = plan.review()["start_id"].as_str().unwrap().to_owned();
    plan.placement(
        &id,
        read(3, 4, false, &blank()?)?,
        read(4, 7, false, &blank()?)?,
    )
}

fn mounted(cat: &Catalog, observed: f32, n: usize) -> Result<Vec<u8>> {
    let mut p = Preset::decode(blank()?.as_slice())?;
    for (i, id) in [37, 38].into_iter().take(n).enumerate() {
        let col = 2 * i;
        p.chains[0].models[col] = synthetic(&cat.trial(id)?);
        p.bypass[0].columns[col].scene_mode = Some(false);
        p.bypass[0].columns[col].scenes = vec![Flag { bypass: false }; 8];
    }
    if n > 0 {
        p.chains[0].models[0].params[0]
            .param_values
            .fill(ParamValue::from_float(observed));
    }
    Ok(p.encode_to_vec())
}

fn placed(cat: &Catalog, draft: &Draft, observed: f32) -> Result<Session> {
    let placement = place(cat, draft)?;
    let build = placement.review()["build_id"].as_str().unwrap().to_owned();
    let mut permit = placement.authorize(&build)?;
    let record = permit.record()?;
    let capture = |n: usize| read(5 + n as u64, 7, n > 0, &mounted(cat, observed, n)?);
    assert!(permit.request(1).is_err());
    permit.begin(capture(0)?)?;
    assert!(permit.begin(capture(0)?).is_err());
    for n in 1..=2 {
        assert!(permit.completed_report().is_err());
        assert_eq!(permit.request(n as u64)?.0, wire::GRID);
        permit.accept(capture(n)?)?;
    }
    assert!(permit.request(3).is_err());
    let receipt = serde_json::to_vec_pretty(&permit.completed_report()?)?;
    let independent = || read(8, 7, true, &mounted(cat, observed, 2)?);
    assert!(
        place(cat, draft)?
            .verify(&record, b"{}", capture, independent()?)
            .is_err()
    );
    place(cat, draft)?.verify(&record, &receipt, capture, independent()?)
}

fn active(cat: &Catalog, draft: &Draft) -> Result<Session> {
    let initial = placed(cat, draft, 0.25)?.initial()?;
    assert_eq!(initial.review()["request_count"], 0);
    initial.verify(
        None,
        |_| panic!("unexpected journal"),
        read(9, 7, true, &mounted(cat, 0.25, 2)?)?,
    )
}

#[test]
fn placement_can_connect_one_neutral_row_and_never_rewire_others() -> Result<()> {
    let cat = measured("device", 0.25)?;
    let draft = sound(&cat)?.revise(&cat, "R1C1", LEVEL, None, json!(3))?;
    let start = start(&cat, &draft)?;
    assert_eq!(start.review()["selection_requests"], 1);
    assert_eq!(start.review()["min_placement_requests"], 2);
    assert_eq!(start.review()["max_placement_requests"], 3);
    assert_eq!(start.review()["min_request_count"], 3);
    assert_eq!(start.review()["max_request_count"], 5);
    let id = start.review()["start_id"].as_str().unwrap().to_owned();
    let mut neutral = Preset::decode(blank()?.as_slice())?;
    neutral.chains[0].in_portid = 0;
    neutral.chains[0].out_portid = 0;
    let disconnected = |n| read(n, 7, false, &neutral.encode_to_vec());
    let place = start.placement(&id, read(3, 4, false, &blank()?)?, disconnected(4)?)?;
    assert_eq!(place.review()["route_row_1"], true);
    let build = place.review()["build_id"].as_str().unwrap().to_owned();
    let mut permit = place.authorize(&build)?;
    permit.begin(disconnected(5)?)?;
    permit.request(1)?;
    let mut wrong = Preset::decode(blank()?.as_slice())?;
    wrong.chains[1].out_portid = 19;
    assert!(
        permit
            .accept(read(6, 7, true, &wrong.encode_to_vec())?)
            .is_err()
    );
    permit.accept(read(6, 7, true, &blank()?)?)?;
    assert_eq!(permit.count(), 3);
    Ok(())
}

#[test]
fn start_needs_matching_evidence_and_two_distinct_clean_positions() -> Result<()> {
    let untested = Catalog::from_target(&verification_catalog())?;
    let base = sound(&untested)?;
    assert!(start(&untested, &base).is_err());
    assert!(start(&measured("other", 0.25)?, &base).is_err());
    let cat = measured("device", 0.25)?;
    let empty = blank()?;
    let make = |n, dirty| read(n, 4, dirty, &empty);
    assert!(Start::new(&base, &cat, make(1, false)?, make(2, false)?, 4).is_err());
    assert!(Start::new(&base, &cat, make(1, true)?, make(2, false)?, 7).is_err());
    assert!(Start::new(&base, &cat, make(1, false)?, make(1, false)?, 7).is_err());
    assert!(start(&cat, &base)?.selection("stale").is_err());
    let plan = start(&cat, &base)?;
    let id = plan.review()["start_id"].as_str().unwrap().to_owned();
    let mut select = plan.selection(&id)?;
    assert!(select.verify(&make(3, false)?).is_err());
    select.begin(make(3, false)?)?;
    assert!(select.verify(&make(4, false)?).is_err());
    assert!(select.verify(&read(4, 7, true, &empty)?).is_err());
    assert!(
        select
            .verify(&read(4, 7, false, &mounted(&cat, 0.25, 1)?)?)
            .is_err()
    );
    assert_eq!(
        select.verify(&read(4, 7, false, &empty)?)?["position_verified"],
        true
    );
    assert!(place(&cat, &base)?.authorize("stale").is_err());
    Ok(())
}

#[test]
fn measured_default_and_exact_fresh_readbacks_are_mandatory() -> Result<()> {
    let cat = measured("device", 0.125)?;
    let base = sound(&cat)?;
    assert!(placed(&cat, &base, 0.25).is_err());
    let requested = base.revise(&cat, "R1C1", LEVEL, None, json!(0))?;
    let plan = placed(&cat, &requested, 0.125)?.initial()?;
    assert_eq!(plan.review()["request_count"], 1);
    let build = plan.review()["build_id"].as_str().unwrap().to_owned();
    let mut p = plan.authorize(&build)?;
    let record = p.record()?;
    let before = || read(9, 7, true, &mounted(&cat, 0.125, 2)?);
    let after = || read(10, 7, true, &mounted(&cat, 0.25, 2)?);
    p.begin(before()?)?;
    p.request(u64::MAX)?;
    let mut wrong = Preset::decode(mounted(&cat, 0.25, 2)?.as_slice())?;
    wrong.chains[0].models[0].params[1].param_values[1] = ParamValue::from_float(0.1);
    assert!(
        p.accept(read(10, 7, true, &wrong.encode_to_vec())?)
            .is_err()
    );
    assert!(
        p.accept(read(9, 7, true, &mounted(&cat, 0.25, 2)?)?)
            .is_err()
    );
    p.accept(after()?)?;
    let receipt = serde_json::to_vec_pretty(&p.completed_report()?)?;
    let verify = |independent| {
        placed(&cat, &requested, 0.125)?.initial()?.verify(
            Some((&record, &receipt)),
            |n| if n == 0 { before() } else { after() },
            independent,
        )
    };
    assert!(verify(after()?).is_err());
    assert!(verify(read(11, 7, true, &wrong.encode_to_vec())?).is_err());
    let verified = verify(read(11, 7, true, &mounted(&cat, 0.25, 2)?)?)?;
    assert_eq!(
        verified.preview_cached(&requested, &cat)?["request_count"],
        0
    );
    assert_eq!(verified.preview_cached(&base, &cat)?["request_count"], 1);
    assert!(verified.into_save(&base).is_err());
    Ok(())
}

#[test]
fn confirming_insertion_defaults_needs_a_fresh_exact_grid_and_no_settings_receipt() -> Result<()> {
    let cat = measured("device", 0.25)?;
    let base = sound(&cat)?;
    let plan = || placed(&cat, &base, 0.25)?.initial();
    let read_grid = |time, value| read(time, 7, true, &mounted(&cat, value, 2)?);
    let no_settings = |_| panic!("defaults have no settings journal");
    assert_eq!(plan()?.review()["request_count"], 0);
    assert!(
        plan()?
            .verify(Some((b"{}", b"{}")), no_settings, read_grid(99, 0.25)?)
            .is_err()
    );
    assert!(
        plan()?
            .verify(None, no_settings, read_grid(8, 0.25)?)
            .is_err()
    );
    assert!(
        plan()?
            .verify(None, no_settings, read_grid(99, 0.125)?)
            .is_err()
    );
    let session = plan()?.verify(None, no_settings, read_grid(99, 0.25)?)?;
    assert_eq!(session.status()?["revision"], 1);
    assert_eq!(session.preview_cached(&base, &cat)?["request_count"], 0);
    Ok(())
}

#[test]
fn delayed_confirmation_requires_every_readback_and_an_exact_new_observation() -> Result<()> {
    let cat = measured("device", 0.25)?;
    let base = sound(&cat)?;
    let next = base.revise(&cat, "R1C3", "bypass", None, json!(true))?;
    let before = mounted(&cat, 0.25, 2)?;
    let mut changed = Preset::decode(before.as_slice())?;
    changed.bypass[0].columns[2]
        .scenes
        .fill(Flag { bypass: true });
    let after = changed.encode_to_vec();
    let plan = || active(&cat, &base)?.preview(&next, &cat, read(10, 7, true, &before)?);
    let edit = plan()?;
    let build = edit.review()["build_id"].as_str().unwrap().to_owned();
    let mut permit = edit.authorize(&build)?;
    let record = permit.record()?;
    let capture = |n: usize| {
        read(
            11 + n as u64,
            7,
            true,
            if n == 0 { &before } else { &after },
        )
    };
    permit.begin(capture(0)?)?;
    permit.accept(capture(1)?)?;
    let receipt = serde_json::to_vec_pretty(&permit.completed_report()?)?;
    let phase = Some((record.as_slice(), receipt.as_slice()));
    let fresh = || read(500, 7, true, &after);
    assert!(plan()?.verify(None, capture, fresh()?).is_err());
    assert!(
        plan()?
            .verify(phase, |_| anyhow::bail!("missing"), fresh()?)
            .is_err()
    );
    assert!(plan()?.verify(phase, capture, capture(1)?).is_err());
    assert!(
        plan()?
            .verify(phase, capture, read(500, 7, true, &before)?)
            .is_err()
    );
    let session = plan()?.verify(phase, capture, fresh()?)?;
    assert_eq!(session.status()?["revision"], 2);
    assert_eq!(session.preview_cached(&next, &cat)?["request_count"], 0);
    Ok(())
}

#[test]
fn three_way_changes_preserve_untouched_values_and_stop_on_conflict() -> Result<()> {
    let cat = measured("device", 0.25)?;
    let base = sound(&cat)?;
    let changed = base.revise(&cat, "R1C1", LEVEL, None, json!(6))?;
    let manual = mounted(&cat, 0.0625, 2)?;
    let cached = active(&cat, &base)?.preview_cached(&changed, &cat)?;
    let conflict = active(&cat, &base)?.preview(&changed, &cat, read(10, 7, true, &manual)?)?;
    assert_eq!(conflict.review()["can_apply"], false);
    assert_eq!(conflict.review()["request_count"], 0);
    assert_eq!(conflict.review()["conflicts"][0]["before"], -6.0);
    assert!(
        conflict
            .require_preview(cached["preview_id"].as_str().unwrap())
            .is_err()
    );
    let id = conflict.review()["build_id"].as_str().unwrap().to_owned();
    assert!(conflict.authorize(&id).is_err());

    let next = base.revise(&cat, "R1C3", "bypass", None, json!(true))?;
    let plan = || active(&cat, &base)?.preview(&next, &cat, read(10, 7, true, &manual)?);
    let edit = plan()?;
    assert_eq!(edit.review()["request_count"], 1);
    assert_eq!(edit.review()["pending_manual_changes"][0]["control"], LEVEL);
    let build = edit.review()["build_id"].as_str().unwrap().to_owned();
    let mut permit = edit.authorize(&build)?;
    let intent = permit.record()?;
    let mut after = Preset::decode(manual.as_slice())?;
    after.bypass[0].columns[2]
        .scenes
        .fill(Flag { bypass: true });
    let bytes = after.encode_to_vec();
    let capture = |n: usize| {
        read(
            11 + n as u64,
            7,
            true,
            if n == 0 { &manual } else { &bytes },
        )
    };
    permit.begin(capture(0)?)?;
    assert_eq!(permit.request(42)?.0, wire::GRID);
    permit.accept(capture(1)?)?;
    let receipt = serde_json::to_vec_pretty(&permit.completed_report()?)?;
    let verify = || {
        plan()?.verify(
            Some((&intent, &receipt)),
            capture,
            read(13, 7, true, &bytes)?,
        )
    };
    assert!(verify()?.into_save(&next).is_err());
    let session = verify()?;
    assert!(session.resolve_sound(&next.id()?).is_err());
    let state = session.status()?;
    assert_eq!(state["manual_revision"]["status"], "proposed");
    let adopted = Draft::parse(
        state["manual_revision"]["yaml"]
            .as_str()
            .unwrap()
            .as_bytes(),
        &cat,
    )?;
    let proposal = session.preview_cached(&adopted, &cat)?;
    assert_eq!(proposal["request_count"], 0);
    let accept = session.preview(&adopted, &cat, read(14, 7, true, &bytes)?)?;
    accept.require_safe_adoption(&proposal)?;
    accept.require_preview(proposal["preview_id"].as_str().unwrap())?;
    let done = accept.verify(None, |_| panic!("no journal"), read(15, 7, true, &bytes)?)?;
    let (original, edited, report, library) = done.into_save(&adopted)?;
    assert_eq!(original.position(), 4);
    assert_eq!(edited.position(), 7);
    assert_eq!(report["saved"], false);
    assert!(library.is_none());
    Ok(())
}

#[test]
fn unsupported_and_wrong_address_changes_cannot_enter_the_revision() -> Result<()> {
    let cat = measured("device", 0.25)?;
    let base = sound(&cat)?;
    let mut wrong = Preset::decode(mounted(&cat, 0.25, 2)?.as_slice())?;
    wrong.chains[0].models[0].params[1]
        .param_values
        .fill(ParamValue::from_float(0.6));
    assert!(
        active(&cat, &base)?
            .preview(&base, &cat, read(10, 7, true, &wrong.encode_to_vec())?)
            .is_err()
    );
    let moved = draft(&cat, json!({"R1C2":{"id":37},"R1C3":{"id":38}}))?;
    assert!(active(&cat, &base)?.preview_cached(&moved, &cat).is_err());
    let untested = base.revise(&cat, "R1C1", "bypass", None, json!(true))?;
    assert!(start(&cat, &untested).is_err());
    assert!(
        active(&cat, &base)?
            .preview_cached(&untested, &cat)
            .is_err()
    );
    let session = active(&cat, &base)?;
    let preview = session.preview_cached(&base, &cat)?;
    let edit = session.preview(&base, &cat, read(10, 7, true, &mounted(&cat, 0.25, 2)?)?)?;
    edit.require_preview(preview["preview_id"].as_str().unwrap())?;
    assert!(
        edit.verify(
            Some((b"bad", b"bad")),
            |_| panic!("no journal"),
            read(11, 7, true, &mounted(&cat, 0.25, 2)?)?
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn rehearsal_uses_the_native_encoders_but_cannot_create_evidence() -> Result<()> {
    let cat = Catalog::from_target(&verification_catalog())?;
    let base = sound(&cat)?;
    let revised = base
        .revise(&cat, "R1C3", "bypass", None, json!(true))?
        .revise(&cat, "R1C1", LEVEL, None, json!(3.))?;
    let r = rehearse(&cat, &base, &revised)?;
    assert_eq!(r["insertions"], 2);
    assert_eq!(r["revision_requests"], 2);
    assert_eq!(r["repeat_requests"], 0);
    assert_eq!(r["collateral_rejected"], true);
    assert_eq!(r["hardware_verified"], false);
    assert!(
        !cat.session_candidate(37)?["verified_edit"]
            .as_bool()
            .unwrap()
    );
    assert!(start(&cat, &base).is_err());
    Ok(())
}

#[test]
fn local_capture_changes_are_bound_to_the_verified_inventory() -> Result<()> {
    let raw = loader_catalog();
    let initial = Catalog::from_target(&raw)?;
    let files = |key: char| {
        AssetLibrary::new(
            digest(b"device"),
            initial.target_sha()?,
            [('a', "First"), (key, "Second")]
                .into_iter()
                .map(|(k, name)| Asset {
                    kind: Kind::CaptureV1,
                    name: name.into(),
                    key: k.to_string().repeat(64),
                    factory: false,
                })
                .collect(),
        )
    };
    let cat = Catalog::from_target(&raw)?.with_library(&files('b')?.encode()?)?;
    let base = draft(&cat, json!({"R1C6":{"id":14000,"assets":["First"]}}))?;
    let next = base.revise(&cat, "R1C6", "assets", None, json!(["Second"]))?;
    let r = rehearse(&cat, &base, &next)?;
    assert_eq!(r["initial_requests"], 1);
    assert_eq!(r["revision_requests"], 1);
    assert_eq!(r["repeat_requests"], 0);
    assert!(!r.to_string().contains(&"a".repeat(64)));
    let other = Catalog::from_target(&raw)?.with_library(&files('c')?.encode()?)?;
    assert!(rehearse(&other, &base, &next).is_err());
    assert!(rehearse(&initial, &base, &next).is_err());
    Ok(())
}
