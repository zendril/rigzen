use super::*;
use crate::qc::{catalog_mic, source::repository::tests::example_for};

const LEFT: &str = "IR SELECTOR [1]";
const RIGHT: &str = "IR SELECTOR [9]";
const A: &str = "Series_Example_A";
const B: &str = "Series_Example_B";
const C: &str = "Series_Example_C";

struct Fixture {
    catalog: Catalog,
    target: Vec<u8>,
}

impl Fixture {
    fn new() -> Result<Self> {
        let (grid, bytes) = catalog_mic::fixture()?;
        let target = example_for(&grid, "token", false);
        let mut catalog = Catalog::from_target(&target)?;
        let menus = catalog_mic::menus(&catalog, 12079, &bytes)?;
        catalog.add_verified_mics(&catalog.target_sha()?, &digest(b"device"), menus)?;
        Ok(Self { catalog, target })
    }

    fn sound(&self, controls: Value) -> Result<Draft> {
        draft(
            &self.catalog,
            json!({"R1C2":{"id":12079,"controls":controls}}),
        )
    }

    fn observe(&self, t: u64, bytes: &[u8]) -> Result<VacantGrid> {
        VacantGrid::example(t, 7, true, listing(), &self.target, bytes.to_vec())
    }

    fn start(&self, cat: &Catalog, draft: &Draft) -> Result<Start> {
        let before = |t| VacantGrid::example(t, 4, false, listing(), &self.target, blank()?);
        Start::new(draft, cat, before(1)?, before(2)?, 7)
    }

    fn initial(&self, draft: &Draft) -> Result<Update> {
        let bound = Binding::new(draft, &self.catalog, Purpose::Working)?;
        // The sparse receiver uses 0.5 for unmeasured parameters, which
        // is invalid for a switch. Use the complete synthetic cabinet.
        let mut grid = Preset::decode(rehearsal::inserted(&bound)?.as_slice())?;
        let mut full = Preset::decode(catalog_mic::fixture()?.0.as_slice())?;
        grid.chains[0].models[1] = full.chains[0].models.remove(1);
        let data = grid.encode_to_vec();
        let defaults = bound.inspect(&data, true)?;
        let history = History {
            last_structure: None,
            baseline: VacantGrid::example(1, 4, false, listing(), &self.target, blank()?)?,
            defaults: defaults.clone(),
            start_id: "synthetic".into(),
            revision: 0,
        };
        Session {
            history,
            bound,
            current: self.observe(4, &data)?,
            actual: defaults,
            pending: json!([]),
            manual_revision: None,
        }
        .initial()
    }

    fn active(&self, base: &Draft) -> Result<Session> {
        let plan = self.initial(base)?;
        let read = self.observe(5, plan.observed().working_grid())?;
        plan.verify(None, |_| panic!("no writes"), read)
    }
}

fn apply_key(grid: &[u8], index: usize, key: &str) -> Result<Vec<u8>> {
    let mut p = Preset::decode(grid)?;
    p.chains[0].models[1].params[index]
        .param_values
        .fill(ParamValue::from_text(key.into()));
    Ok(p.encode_to_vec())
}

#[test]
fn only_pinned_menus_grant_selectors_and_insertion_must_match_both_defaults() -> Result<()> {
    let f = Fixture::new()?;
    let plain = Catalog::from_target(&f.target)?;
    let base = f.sound(json!({}))?;
    let requested = f.sound(json!({(LEFT):{"label":"C"}}))?;
    assert!(Start::validate_request(&requested, &plain).is_err());
    assert!(f.sound(json!({(RIGHT):{"key":C}})).is_err());
    assert!(f.sound(json!({(LEFT):{"B":{"key":C}}})).is_err());
    let old = Binding::new(&base, &plain, Purpose::Working)?;
    let pinned = Binding::new(&base, &f.catalog, Purpose::Working)?;
    assert_eq!(
        old.control_scope()?,
        digest(&serde_json::to_vec(&old.controls)?)
    );
    assert_ne!(old.control_scope()?, pinned.control_scope()?);
    assert!(
        old.continuation(&base, &f.catalog, Purpose::Working)
            .is_err()
    );
    let mut changed = Catalog::from_target(&f.target)?;
    let mut menus = f.catalog.verified_mics(12079);
    menus.get_mut(&1).unwrap().choices.remove(C);
    changed.add_verified_mics(&changed.target_sha()?, &digest(b"device"), menus)?;
    assert_ne!(
        f.start(&changed, &base)?.review()["start_id"],
        f.start(&f.catalog, &base)?.review()["start_id"]
    );
    assert!(
        pinned
            .continuation(&base, &changed, Purpose::Working)
            .is_err()
    );
    let data = rehearsal::inserted(&pinned)?;
    for index in [1, 9] {
        assert!(pinned.inspect(&apply_key(&data, index, B)?, true).is_err());
        assert!(
            pinned
                .inspect(&apply_key(&data, index, "Unknown")?, false)
                .is_err()
        );
    }
    Ok(())
}

#[test]
fn two_shared_channels_verify_only_their_own_steps_and_omission_restores_each_default() -> Result<()>
{
    let f = Fixture::new()?;
    let pair = f.sound(json!({(LEFT):{"label":"C"},(RIGHT):{"key":B}}))?;
    let start = f.start(&f.catalog, &pair)?;
    assert_eq!(start.review()["max_settings_requests"], 2);
    let plan = f.initial(&pair)?;
    assert_eq!(plan.review()["request_count"], 2);
    assert_eq!(
        plan.review()["control_scope_sha256"],
        start.review()["control_scope_sha256"]
    );
    assert!(plan.review().get("scene_assignments").is_none());
    let before = plan.observed().working_grid().to_vec();
    let first = apply_key(&before, 1, C)?;
    let second = apply_key(&first, 9, B)?;
    let capture = |n: usize| f.observe(5 + n as u64, [&before, &first, &second][n]);
    let build = plan.review()["build_id"].as_str().unwrap().to_owned();
    let mut permit = plan.authorize(&build)?;
    let intent = permit.record()?;
    permit.begin(capture(0)?)?;
    let menus = f.catalog.verified_mics(12079);
    for (n, index, to) in [(1, 1, C), (2, 9, B)] {
        let expected = menus[&index].packet(19, 0, 1, A, to)?;
        assert_eq!(permit.request(19)?, (wire::GRID, expected));
        assert_eq!(permit.next_scene()?, 'A');
        if n == 1 {
            assert!(permit.accept(capture(2)?).is_err());
            assert!(
                permit
                    .accept(f.observe(6, &apply_key(&before, 1, B)?)?)
                    .is_err()
            );
        }
        permit.accept(capture(n)?)?;
    }
    let receipt = serde_json::to_vec_pretty(&permit.completed_report()?)?;
    let applied =
        f.initial(&pair)?
            .verify(Some((&intent, &receipt)), capture, f.observe(8, &second)?)?;
    independent(&applied, &pair)?;
    let status = applied.status()?;
    assert_eq!(
        status["insertion_defaults"]["R1C2"]["controls"][LEFT],
        json!({"key":A})
    );
    assert_eq!(
        status["working"]["R1C2"]["controls"][RIGHT],
        json!({"key":B})
    );
    assert_eq!(
        applied.preview_cached(&pair, &f.catalog)?["request_count"],
        0
    );
    let reset = f.sound(json!({}))?;
    let report = rehearse(&f.catalog, &pair, &reset)?;
    assert_eq!(report["initial_requests"], 2);
    assert_eq!(report["revision_requests"], 2);
    assert_eq!(report["repeat_requests"], 0);
    let update = applied.preview(&reset, &f.catalog, f.observe(9, &second)?)?;
    assert_eq!(update.review()["changes"][0]["after"], json!({"key":A}));
    assert_eq!(update.review()["expected_working_sha256"], digest(&before));
    Ok(())
}

#[test]
fn manual_mic_requires_exact_adoption_and_conflicts_only_on_the_same_channel() -> Result<()> {
    let f = Fixture::new()?;
    let c = &f.catalog;
    let base = f.sound(json!({}))?;
    let session = f.active(&base)?;
    let changed = apply_key(session.current().working_grid(), 1, B)?;
    let other = f.sound(json!({(RIGHT):{"label":"B"}}))?;
    let next = session.preview(&other, c, f.observe(10, &changed)?)?;
    assert_eq!(next.review()["can_apply"], true);
    assert_eq!(next.review()["request_count"], 1);
    assert_eq!(next.review()["changes"][0]["control"], RIGHT);
    assert_eq!(next.review()["pending_manual_changes"][0]["control"], LEFT);
    assert_eq!(
        next.review()["expected_working_sha256"],
        digest(&apply_key(&changed, 9, B)?)
    );

    let clash = f.sound(json!({(LEFT):{"key":C},(RIGHT):{"key":B}}))?;
    let blocked = f
        .active(&base)?
        .preview(&clash, c, f.observe(10, &changed)?)?;
    assert_eq!(blocked.review()["can_apply"], false);
    assert_eq!(blocked.review()["request_count"], 0);
    assert_eq!(blocked.review()["conflicts"][0]["before"], json!({"key":B}));
    let id = blocked.review()["build_id"].as_str().unwrap().to_owned();
    assert!(blocked.authorize(&id).is_err());

    let observed = || -> Result<Session> {
        let stay = f
            .active(&base)?
            .preview(&base, c, f.observe(10, &changed)?)?;
        stay.verify(
            None,
            |_| panic!("preserve manual edit"),
            f.observe(11, &changed)?,
        )
    };
    assert!(observed()?.into_save(&base).is_err());
    let session = observed()?;
    let status = session.status()?;
    let yaml = status["manual_revision"]["yaml"]
        .as_str()
        .context("missing adoption")?;
    let adopt = Draft::parse(yaml.as_bytes(), c)?;
    assert_eq!(adopt.doc.blocks["R1C2"].controls[LEFT], json!({"key":B}));
    let cached = session.preview_cached(&adopt, c)?;
    assert_eq!(cached["request_count"], 0);
    assert_eq!(cached["pending_manual_changes"], json!([]));
    let drift = apply_key(&changed, 1, C)?;
    let stale = observed()?.preview(&adopt, c, f.observe(12, &drift)?)?;
    assert!(stale.require_safe_adoption(&cached).is_err());
    let applied = session
        .preview(&adopt, c, f.observe(12, &changed)?)?
        .verify(
            None,
            |_| panic!("adoption sent a write"),
            f.observe(13, &changed)?,
        )?;
    applied.into_save(&adopt)?;
    Ok(())
}

#[test]
fn adding_a_second_cabinet_keeps_shared_microphones_out_of_scene_tables() -> Result<()> {
    let f = Fixture::new()?;
    let c = &f.catalog;
    let first = f.sound(json!({(LEFT):{"label":"C"}}))?.revise(
        c,
        "scenes",
        "label",
        Some('D'),
        json!("Chorus"),
    )?;
    let initial = f.initial(&first)?;
    assert_eq!(initial.review()["request_count"], 2);
    assert_eq!(initial.review()["scene_assignments"], json!([]));
    assert_eq!(initial.review()["scene_selections"], json!([]));
    let mut doc = serde_json::to_value(&first.doc)?;
    doc["blocks"]["R1C3"] = json!({"id":12079,"controls":{(RIGHT):{"key":B}}});
    doc["blocks"]["R1C2"]["controls"][LEFT] = json!({"key":B});
    let next = Draft::parse(&serde_json::to_vec(&doc)?, c)?;
    let report = rehearse(c, &first, &next)?;
    assert_eq!(report["revision_insertions"], 1);
    assert_eq!(report["revision_settings_requests"], 2);
    assert_eq!(report["repeat_requests"], 0);
    Ok(())
}
