//! Replay a synthetic parallel session from placement through native
//! creation, a new edit visit and a separate variation round trip.
use super::*;
use crate::{
    qc::source::repository::Measurement,
    tone::{
        Draft,
        catalog_session::{Reopened, SavedTone},
    },
};

mod adopt;
mod inverse;
mod routing;

const ALT: u8 = 11;
const TITLE: &str = "Blue Echo 04";
const LEVEL: &str = "Level (dB)";
const MIX: &str = "R3.mixer";

fn fresh(grid: &CreatedGrid, time: u64) -> CreatedGrid {
    CreatedGrid {
        state: Observation {
            device: grid.device().into(),
            active_scene: grid.state.active_scene,
            ..obs(time, grid.position(), grid.dirty())
        },
        preset: grid.preset.clone(),
        listing: grid.listing.clone(),
        catalog: grid.catalog.clone(),
    }
}

fn mutate(grid: &mut CreatedGrid, edit: impl FnOnce(&mut Preset)) -> Result<()> {
    let mut p = Preset::decode(grid.working_grid())?;
    edit(&mut p);
    grid.preset = p.encode_to_vec();
    Ok(())
}

fn source() -> Result<(Catalog, Draft, SavedTone, CreatedGrid)> {
    let (session, d, e) = parallel_save()?;
    let mut c = Catalog::from_target(e.recalled.target_data().1)?;
    c.add_observations(
        &c.target_sha()?,
        session.current().device(),
        [(
            37,
            Measurement {
                defaults: [(LEVEL.into(), json!({"index":0,"insertion_normalized":0.25}))].into(),
                settings: [(LEVEL.into(), json!({"index":0}))].into(),
                bypass: false,
            },
        )]
        .into(),
    )?;
    let sample = fresh(&e.recalled, 55);
    let (proof, _) = SavedTone::from_save(session, &d, Isolation::default(), e, &c)?;
    Ok((c, d, proof, sample))
}

fn open() -> Result<(Catalog, Draft, Reopened)> {
    let (c, d, save, g) = source()?;
    let s = save.reopen(&d, &c, &g, fresh(&g, 56))?;
    Ok((c, d, s))
}

#[test]
fn inventory_keeps_catalog_save_instances_private_and_separate() -> Result<()> {
    use crate::inventory::{Builder, Query};
    let (catalog, _, save, _) = source()?;
    let primary = Builder::new(Some(&catalog))?.finish()?;
    let mut builder = Builder::new(Some(&catalog))?;
    assert!(builder.add_qc_variation(&save).is_err());
    builder.add_qc_save(&save)?;
    assert!(builder.add_qc_save(&save).is_err());
    let report = builder.finish()?;
    let summary = report.summary();
    assert_eq!(summary["qc"]["saved_examples"], 1);
    assert_eq!(summary["qc"]["reopened_examples"], 0);
    assert_eq!(summary["qc"]["reopened_edited_examples"], 0);
    assert_eq!(summary["kinds"]["qc_save"], 1);
    assert_eq!(summary["kinds"]["qc_saved_block"], 4);
    for (kind, totals) in primary.summary()["totals"].as_object().unwrap() {
        assert_eq!(summary["totals"][kind], *totals);
    }
    let query = |kind, search| {
        report.query(Query {
            kind: Some(kind),
            search,
            stage: Some("recall"),
            state: Some("supported"),
            ..Query::default()
        })
    };
    let session = query("qc_save", None)?;
    let evidence = &session["rows"][0]["evidence"];
    assert_eq!(evidence["unrelated_records_unchanged"], 255);
    assert_eq!(evidence["all_records_unchanged_during_recall"], 256);
    assert_eq!(evidence["independent_saved_bytes_verified"], false);
    let blocks = query("qc_saved_block", Some("Model 37"))?;
    assert_eq!(blocks["matches"], 2);
    assert_eq!(blocks["rows"][0]["model"], "Test");
    assert_eq!(query("qc_block", None)?["matches"], 0);
    let text = json!([session, blocks]).to_string();
    for key in ["save_id", "definition_id", "evidence_sha256"] {
        assert!(!text.contains(save.receipt()[key].as_str().unwrap()));
    }
    for key in [
        "destination",
        "round_trip_via",
        "name",
        "R3C2",
        "R4C2",
        "Level (dB)",
    ] {
        assert!(!text.contains(key));
    }
    Ok(())
}

#[test]
fn inventory_requires_matching_declarations_and_unit_for_original_qc_saves() -> Result<()> {
    use crate::inventory::Builder;
    let (catalog, _, save, grid) = source()?;
    let mut other = Catalog::load(&catalog.encode()?)?;
    other.add_observations(
        &other.target_sha()?,
        &digest(b"another unit"),
        Default::default(),
    )?;
    let different = Catalog::from_target(&verification_catalog())?;
    let raw = grid.target_data().1;
    let declared = Catalog::import(raw, crate::firmware::COROS)?;
    for book in [None, Some(&different), Some(&other), Some(&declared)] {
        let mut builder = Builder::new(book)?;
        assert!(builder.add_qc_save(&save).is_err());
        assert!(
            builder.finish()?.summary()["kinds"]
                .get("qc_save")
                .is_none()
        );
    }
    let declarations = Catalog::from_target(raw)?;
    let mut builder = Builder::new(Some(&declarations))?;
    builder.add_qc_save(&save)?;
    assert_eq!(builder.finish()?.summary()["qc"]["trials"], Value::Null);
    Ok(())
}

fn insert(grid: &mut CreatedGrid, pos: u8, title: &str) {
    let at = grid.listing.len() - (256 - usize::from(pos)) * 2;
    let row = [
        field(10, format!("{title}.pb").as_bytes()),
        field(26, title.as_bytes()),
    ]
    .concat();
    grid.listing.splice(at..at + 2, field(58, &row));
}

#[test]
fn reopened_requires_final_definition_and_two_fresh_observations() -> Result<()> {
    for issue in [
        "draft",
        "unit",
        "time",
        "position",
        "slot",
        "second read",
        "scene",
        "title",
        "dirty",
        "layout",
        "clean drift",
        "unmodeled",
        "sidechain",
    ] {
        let (c, mut d, save, mut g) = source()?;
        match issue {
            "draft" => d = d.revise(&c, "R3C2", LEVEL, None, json!(-6))?,
            "unit" => g.state.device = digest(b"other"),
            "time" => g.state.observed_us = 54,
            "position" => g.state.position = ALT,
            "slot" => {
                let at = g.listing.windows(7).position(|v| v == b"Test.pb").unwrap();
                g.listing[at] = b'F';
            }
            "scene" => g.state.active_scene = 1,
            "title" => mutate(&mut g, |p| p.name = "Other".into())?,
            "dirty" => g.state.dirty = true,
            "layout" => {
                g.state.dirty = true;
                mutate(&mut g, |p| p.chains[2].split_control_points[0].mix += 1)?;
            }
            "clean drift" => pan(&mut g)?,
            "sidechain" => {
                g.state.dirty = true;
                mutate(&mut g, |p| {
                    p.chains[3].models[1].sidechain_source_flag = Some(true)
                })?;
            }
            "unmodeled" => {
                g.state.dirty = true;
                pan(&mut g)?;
                mutate(&mut g, |p| p.chains[3].out_portid = 19)?;
            }
            _ => {}
        }
        let mut again = fresh(&g, 56);
        if issue == "second read" {
            again.state.dirty = true;
        }
        assert!(save.reopen(&d, &c, &g, again).is_err(), "{issue}");
    }
    Ok(())
}

#[test]
fn repeat_writes_nothing_and_cannot_save_or_change_layout() -> Result<()> {
    let (c, d, save, mut g) = source()?;
    // Previous visits can legitimately fill other slots.
    insert(&mut g, ALT, "Other");
    let s = save.reopen(&d, &c, &g, fresh(&g, 56))?;
    let review = s.preview_cached(&d, &c)?;
    assert_eq!(review["request_count"], 0);
    let p = s.preview(&d, &c, fresh(&g, 57))?;
    assert!(p.require_preview("wrong").is_err());
    let id = review["preview_id"].as_str().unwrap();
    let (s, r) = p.verify(
        id,
        |n| {
            assert_eq!(n, 0);
            Ok(fresh(&g, 58))
        },
        fresh(&g, 59),
    )?;
    assert_eq!(r["request_count"], 0);
    assert_eq!(r["preset_switched"], false);
    assert_eq!(s.status()?["dirty"], false);
    assert!(VariationPlan::new(s, &d, &c, 12, TITLE, Isolation::default()).is_err());
    Ok(())
}

fn pan(g: &mut CreatedGrid) -> Result<()> {
    mutate(g, |p| {
        p.chains[2].mixer[0].params[3]
            .param_values
            .fill(ParamValue::from_float(0.75))
    })
}

#[test]
fn manual_control_conflict_blocks_and_other_edits_preserve_it() -> Result<()> {
    let (c, d, save, mut g) = source()?;
    pan(&mut g)?;
    g.state.dirty = true;
    let s = save.reopen(&d, &c, &g, fresh(&g, 56))?;
    let status = s.status()?;
    assert_eq!(status["pending_manual_changes"][0]["control"], "PAN B");
    let conflict = d.revise(&c, MIX, "PAN B", None, json!(4))?;
    let report = s.preview_cached(&conflict, &c)?;
    assert_eq!(report["can_apply"], false);
    assert_eq!(report["request_count"], 0);
    let draft = d.revise(&c, "R3C2", LEVEL, None, json!(-6))?;
    let update = s.preview(&draft, &c, fresh(&g, 57))?;
    assert_eq!(update.review()["request_count"], 1);
    assert_eq!(
        update.review()["pending_manual_changes"][0]["control"],
        "PAN B"
    );
    let mut changed = fresh(&g, 59);
    mutate(&mut changed, |p| {
        p.chains[2].models[1].params[0]
            .param_values
            .fill(ParamValue::from_float(0.0625))
    })?;
    let id = update.review()["preview_id"].as_str().unwrap().to_owned();
    let (s, _) = update.verify(
        &id,
        |i| {
            Ok(if i == 0 {
                fresh(&g, 58)
            } else {
                fresh(&changed, 59)
            })
        },
        fresh(&changed, 60),
    )?;
    let status = s.status()?;
    assert_eq!(status["pending_manual_changes"][0]["control"], "PAN B");
    let adopted = Draft::parse(
        status["manual_revision"]["yaml"]
            .as_str()
            .unwrap()
            .as_bytes(),
        &c,
    )?;
    let proposal = s.preview_cached(&adopted, &c)?;
    assert_eq!(proposal["request_count"], 0);
    assert_eq!(proposal["pending_manual_changes"], json!([]));
    assert!(VariationPlan::new(s, &draft, &c, ALT, TITLE, Isolation::default()).is_err());
    Ok(())
}

fn edited() -> Result<(Catalog, Draft, Reopened)> {
    let (c, d, s) = open()?;
    let (draft, updated) = edit_mixer(&c, &d, s)?;
    Ok((c, draft, updated))
}

fn edit_mixer(c: &Catalog, d: &Draft, s: Reopened) -> Result<(Draft, Reopened)> {
    let prior = fresh(s.current(), 57);
    let draft = d.revise(c, MIX, "LEVEL A (dB)", Some('B'), json!(0))?;
    let update = s.preview(&draft, c, fresh(&prior, 57))?;
    assert_eq!(update.review()["scene_selections"], json!(["B", "A"]));
    assert_eq!(update.review()["request_count"], 3);
    let mut changed = fresh(&prior, 60);
    changed.state.dirty = true;
    mutate(&mut changed, |p| {
        let level = crate::qc::catalog::range(11000, 0)
            .unwrap()
            .normalize(0.0)
            .unwrap();
        p.chains[2].mixer[0].params[0].param_values[1] = ParamValue::from_float(level as f32);
    })?;
    let id = update.review()["preview_id"].as_str().unwrap().to_owned();
    let (s, _) = update.verify(
        &id,
        |i| {
            let mut g = fresh(if i < 2 { &prior } else { &changed }, 58 + i as u64);
            g.state.active_scene = u8::from(i == 1 || i == 2);
            Ok(g)
        },
        fresh(&changed, 62),
    )?;
    assert_eq!(s.preview_cached(&draft, c)?["request_count"], 0);
    Ok((draft, s))
}

#[test]
fn variation_cannot_reuse_a_title_or_position() -> Result<()> {
    for (pos, name) in [(POS, TITLE), (ALT, "Test"), (ALT, ""), (ALT, "../test")] {
        let (c, d, s) = edited()?;
        assert!(VariationPlan::new(s, &d, &c, pos, name, Isolation::default()).is_err());
    }
    Ok(())
}

fn variation_reads(s: &Reopened) -> Result<VariationEvidence> {
    let before = fresh(s.current(), 63);
    let mut created = fresh(&before, 64);
    insert(&mut created, ALT, TITLE);
    created.state.position = ALT;
    created.state.dirty = false;
    mutate(&mut created, |p| p.name = TITLE.into())?;
    let mut original = fresh(s.original(), 65);
    original.listing = created.listing.clone();
    let recalled = fresh(&created, 66);
    Ok(VariationEvidence {
        paired_h90: None,
        before,
        created,
        original,
        recalled,
        checks: CatalogSaveChecks {
            outputs: std::array::from_fn(|_| output()),
            libraries: [None, None],
        },
    })
}

#[test]
fn variation_checks_the_original_and_the_recall_and_reopens_itself() -> Result<()> {
    let (c, d, s) = edited()?;
    let mut e = variation_reads(&s)?;
    let plan = VariationPlan::new(s, &d, &c, ALT, TITLE, Isolation::default())?;
    assert_eq!(plan.review()["create_count"], 1);
    assert_eq!(plan.review()["overwrite"], false);
    assert_eq!(plan.review()["selection_count"], 2);
    let ok = plan.verify(&e)?;
    assert_eq!(ok["original_working_bytes_restored"], true);
    assert_eq!(ok["persisted_across_recall"], true);
    for which in ["before", "created", "original", "recalled"] {
        let target: fn(&mut VariationEvidence) -> &mut CreatedGrid = match which {
            "before" => |e| &mut e.before,
            "created" => |e| &mut e.created,
            "original" => |e| &mut e.original,
            _ => |e| &mut e.recalled,
        };
        let unchanged = target(&mut e).preset.clone();
        pan(target(&mut e))?;
        assert!(plan.verify(&e).is_err(), "{which}");
        target(&mut e).preset = unchanged;
    }
    let alt = Draft::parse(ok["saved_yaml"].as_str().unwrap().as_bytes(), &c)?;
    let new = fresh(&e.recalled, 67);
    let saved = plan.saved_tone(e)?;
    let mut inventory = crate::inventory::Builder::new(Some(&c))?;
    assert!(inventory.add_qc_save(&saved).is_err());
    assert_eq!(saved.variation_source, Some("reopened"));
    inventory.add_qc_variation(&saved)?;
    assert!(inventory.add_qc_variation(&saved).is_err());
    assert!(saved.check_definition(&d).is_err());
    let next = saved.reopen(&alt, &c, &new, fresh(&new, 68))?;
    assert_eq!(next.position(), ALT);
    assert_eq!(next.preview_cached(&alt, &c)?["request_count"], 0);
    Ok(())
}
