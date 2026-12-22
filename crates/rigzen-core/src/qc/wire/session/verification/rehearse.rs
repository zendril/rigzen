//! Exercise the actual request encoder, positional leaf selection and
//! reversal for every proposed control. No hardware or actual preset is used.
use super::*;
use crate::qc::{
    preset::{Block, BypassRow, Chain, Param, ParamValue, Preset},
    source::{install::test_insertion, repository::Trial},
};

pub(in crate::qc) fn blank() -> Preset {
    Preset {
        chains: (0..4)
            .map(|_| Chain {
                models: (0..8).map(|_| Block::default()).collect(),
                ..Default::default()
            })
            .collect(),
        bypass: (0..4)
            .map(|_| BypassRow {
                columns: (0..8).map(|_| Default::default()).collect(),
            })
            .collect(),
        ..Default::default()
    }
}

pub(in crate::qc) fn synthetic(t: &Trial) -> Block {
    let mut block = Block {
        hash: t.id,
        params: (0..=t.count)
            .map(|_| Param {
                param_values: vec![ParamValue::from_float(0.5); 8],
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    t.synthetic_looper(&mut block);
    t.synthetic_room(&mut block);
    for field in t.assets.iter().flat_map(|a| a.fields()) {
        block.params[field.index]
            .param_values
            .fill(ParamValue::from_text(String::new()));
    }
    for p in &t.probes {
        block.params[p.index]
            .param_values
            .fill(ParamValue::from_float(
                p.measured_start.unwrap_or(p.expected),
            ));
    }
    block
}

pub(super) fn tone(revisions: &[plan::Revision]) -> Result<Value> {
    let mut grid = blank();
    let mut id = 1;
    for (&col, t) in &revisions[0].blocks {
        crate::qc::source::install::isolated_insertion(id, col, t.id)?;
        id += 1;
        let old = grid.encode_to_vec();
        grid.chains[2].models[usize::from(col)] = synthetic(t);
        if t.bypass.is_some() {
            let mask = &mut grid.bypass[2].columns[usize::from(col)];
            mask.scene_mode = Some(false);
            mask.scenes = vec![crate::qc::preset::Flag { bypass: false }; 8];
        }
        compare::inserted_at(&old, &grid.encode_to_vec(), t, col.into())?;
    }
    let (_, mut result) =
        tone::exercise(&grid.encode_to_vec(), revisions, |_, col, change, _, _| {
            match change {
                tone::Change::File(seq, field) => {
                    crate::qc::source::install::isolated_asset(seq, col, &field)?;
                }
                tone::Change::Scalar(index, target) => {
                    rehearse_scalar(id, 2, col, index, target)?;
                }
                tone::Change::Bypass(model, to) => {
                    crate::qc::source::install::isolated_bypass(id, col, model, to)?;
                }
            }
            id += 1;
            Ok(())
        })?;
    result["mode"] = "synthetic".into();
    result["device_access"] = false.into();
    result["request_encodings"] = (id - 1).into();
    Ok(result)
}

pub(super) fn check(trials: &[Trial]) -> Result<Value> {
    let empty = blank().encode_to_vec();
    let mut adjustments = 0;
    let mut id = 1u64;
    for t in trials {
        test_insertion(id, t.id)?;
        id += 1;
        let mut grid = blank();
        grid.chains[2].models[0] = synthetic(t);
        if t.bypass_test {
            let mask = &mut grid.bypass[2].columns[0];
            mask.scene_mode = Some(false);
            mask.scenes = vec![
                crate::qc::preset::Flag {
                    bypass: t.bypass.unwrap_or(false)
                };
                8
            ];
        }
        let baseline = grid.encode_to_vec();
        compare::inserted(&empty, &baseline, t)?;
        if t.bypass_test {
            let (from, edited) = compare::bypass(&baseline, 0, t.id)?;
            let (observed, reversed) = compare::bypass(&edited, 0, t.id)?;
            ensure!(
                from != observed && reversed == baseline,
                "synthetic bypass rehearsal failed"
            );
            for value in [observed, from] {
                crate::qc::source::install::isolated_bypass(id, 0, t.id, value)?;
                id += 1;
            }
        }
        for p in &t.probes {
            let target = rehearse_scalar(id, 2, 0, p.index, p.target)?;
            id += 1;
            let (from, edited) = compare::scalar(&baseline, t.id, p.index, target)?;
            let actual = Preset::decode(edited.as_slice())?;
            ensure!(
                baseline != edited
                    && from.to_bits() == p.measured_start.unwrap_or(p.expected).to_bits()
                    && actual.chains[2].models[0].params[p.index]
                        .param_values
                        .iter()
                        .all(|v| v
                            .normalized()
                            .is_ok_and(|n| n.to_bits() == target.to_bits())),
                "synthetic control address or projected float mismatch"
            );
            let restore = rehearse_scalar(id, 2, 0, p.index, from)?;
            id += 1;
            let (observed, reversed) = compare::scalar(&edited, t.id, p.index, restore)?;
            ensure!(
                observed.to_bits() == target.to_bits() && reversed == baseline,
                "synthetic reversal mismatch"
            );
            adjustments += 1;
        }
    }
    Ok(
        json!({"mode":"synthetic","device_access":false,"insertions":trials.len(),
        "model_adjustments":trials.iter().filter(|t|!t.probes.is_empty()).count(),
        "edits_and_reversals":adjustments,"request_encodings":id-1}),
    )
}

#[test]
fn dual_ir_updates_touch_only_matching_keys_and_automatic_names() -> Result<()> {
    use crate::qc::assets::{Asset, AssetLibrary, Kind};
    let ir = |n| Asset {
        key: format!("CIR_{n:x}"),
        name: format!("Room {n}"),
        kind: Kind::Ir,
        factory: false,
    };
    let library = AssetLibrary::new("a".repeat(64), "b".repeat(64), vec![ir(1), ir(2), ir(3)])?;
    let revision = |n| -> Result<plan::Revision> {
        let t = Trial {
            id: 29004,
            name: "Dual (ST)".into(),
            count: 24,
            plugin: false,
            probes: vec![],
            bypass: None,
            bypass_test: false,
            hidden_room: false,
            assets: library.resolve(29004, &[ir(1).name, ir(n).name])?,
        };
        Ok(plan::Revision {
            id: format!("test-{n}"),
            blocks: [(3, t)].into(),
        })
    };
    let revisions = [revision(2)?, revision(3)?, revision(3)?];
    let report = tone(&revisions)?;
    assert_eq!(report["selector_writes"], 3);
    assert_eq!(report["steps"][1]["changes"], 1);
    assert_eq!(report["steps"][2]["changes"], 0);
    let mut grid = blank();
    let first = &revisions[0].blocks[&3];
    grid.chains[2].models[3] = synthetic(first);
    let label = &first.assets[1].fields()[1];
    assert!(crate::qc::source::install::isolated_asset(128, 3, label).is_err());
    let mut indices = vec![];
    let (actual, _) = tone::exercise(&grid.encode_to_vec(), &revisions, |_, col, change, _, _| {
        let tone::Change::File(_, field) = change else {
            panic!("unexpected setting")
        };
        assert_eq!(col, 3);
        indices.push(field.index);
        Ok(())
    })?;
    assert_eq!(indices, vec![2, 10, 10]);
    for (index, value) in [(2, "CIR_1"), (10, "CIR_3"), (22, "Room 1"), (23, "Room 3")] {
        grid.chains[2].models[3].params[index]
            .param_values
            .fill(ParamValue::from_text(value.into()));
    }
    assert_eq!(actual, grid.encode_to_vec());
    grid.chains[2].models[3].params[22].param_values[1] = ParamValue::from_text("foreign".into());
    assert!(
        compare::selector(
            &grid.encode_to_vec(),
            3,
            &first.assets[0].fields()[1],
            false
        )
        .is_err()
    );
    Ok(())
}
