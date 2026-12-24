use super::*;
use crate::{firmware, qc::source::Definition};
use prost::Message;

fn desired() -> Result<Definition> {
    let mut q = Definition::read(&qc::source::tests::install_grid("Prior"))?;
    q.midi.on_load.clear();
    Ok(q)
}

fn observed(order: u64, device: &str, dirty: bool, scene: char) -> Result<Qc> {
    #[derive(Message)]
    struct Listing {
        #[prost(string, tag = "1")]
        key: String,
        #[prost(string, tag = "3")]
        name: String,
        #[prost(bytes = "vec", repeated, tag = "7")]
        slots: Vec<Vec<u8>>,
    }
    let mut slots = vec![vec![]; 256];
    slots[0] = b"\x0a\x03one\x1a\x05Prior".to_vec();
    let raw = Listing {
        key: "set".into(),
        name: "Stage".into(),
        slots,
    }
    .encode_to_vec();
    let (directory, binding) =
        qc::wire::Directory::read_listing(&raw, 0, "Prior", digest(device.as_bytes()), order)?;
    let grid = desired()?.encode()?;
    let mut snapshot = qc::parse_binary(&grid)?;
    snapshot.firmware = Some(firmware::COROS.into());
    snapshot.active_scene = Some(scene);
    let meta = serde_json::to_vec(&json!({
        "source":"live_working_grid","qc":snapshot,
        "session":{"device":"Quad Cortex","firmware":firmware::COROS,"position":0,
        "active_scene":scene as u8 - b'A',"dirty":dirty,"directory":directory,"binding":binding}
    }))?;
    Qc::decode(digest(&meta), &meta, &grid)?.with_target(
        &raw,
        &qc::source::repository::tests::example_for(&grid, "binding", false),
    )
}

#[test]
fn a_later_matching_selection_can_preserve_the_recalled_grid_only() -> Result<()> {
    let earlier = observed(1, "first", false, 'A')?;
    let current = [observed(2, "first", false, 'A')?];
    let archives = || Inventory::archives(&current, None, None);
    let mut layout = json!({"format":"rigzen.deployment","version":1,
        "devices":{"qc":{"family":"quad-cortex"}},
        "presets":{"one":{"source":"preset.json","setlist":"Stage","position":0}}});
    let review = |l: &Value, inv: &Inventory<'_>, grid: Definition| {
        let data = source::Source::from_qc(grid)?.json()?;
        plan(
            &serde_json::to_vec(l)?,
            Scope::Rig,
            inv,
            &recovery::Review::default(),
            |_| Ok(data.clone()),
        )
    };
    let first = review(&layout, &archives()?, desired()?)?;
    let history = archives()?.bind_return(&earlier, &json!({"check_id":"synthetic"}))?;
    let second = review(&layout, &history, desired()?)?;
    let action = |v: &Value| {
        v["steps"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == "sound/one")
            .unwrap()
            .clone()
    };
    assert_eq!(action(&first)["action"], "blocked");
    assert_eq!(action(&second)["action"], "skip");
    assert_eq!(action(&second)["detail"]["state"], "recalled_unchanged");
    assert_eq!(second["summary"]["matching"], 0);
    assert_eq!(second["summary"]["recalled_unchanged"], 1);
    assert_eq!(
        second["summary"]["independent_qc_saved_bytes_verified"],
        false
    );
    assert_eq!(second["execution_allowed"], false);
    assert_eq!(second["device_writes"], 0);
    assert_ne!(first["review_sha256"], second["review_sha256"]);
    let mut changed = desired()?;
    changed.name = "Revision".into();
    assert_eq!(
        action(&review(&layout, &history, changed)?)["action"],
        "blocked"
    );
    layout["protected"] = json!([{"device":"qc","setlist":"Stage","position":0}]);
    assert_eq!(
        action(&review(&layout, &history, desired()?)?)["action"],
        "blocked"
    );
    layout["presets"]["one"]["position"] = 1.into();
    assert!(review(&layout, &history, desired()?).is_err());
    Ok(())
}

#[test]
fn duplicate_reversed_dirty_wrong_scene_or_wrong_unit_cannot_skip() -> Result<()> {
    let returned = observed(5, "first", false, 'A')?;
    for later in [
        observed(5, "first", false, 'A')?,
        observed(4, "first", false, 'A')?,
        observed(6, "first", true, 'A')?,
        observed(6, "first", false, 'B')?,
        observed(6, "second", false, 'A')?,
    ] {
        assert!(
            Inventory::archives(&[later], None, None)?
                .bind_return(&returned, &Value::Null)
                .is_err()
        );
    }
    assert!(
        Inventory::simulated_empty()
            .bind_return(&returned, &Value::Null)
            .is_err()
    );
    Ok(())
}
