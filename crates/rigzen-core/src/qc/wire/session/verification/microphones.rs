//! One reviewed cabinet at R3C1. Every non-default factory selection
//! starts from the original insertion and must reverse to its exact bytes.
use super::*;
use crate::qc::{
    catalog_mic::{self, Menu},
    preset::ParamValue,
    source::install::test_insertion,
    wire::GRID,
};
use std::collections::BTreeMap;
use strict::Action;

mod exchange;

pub(super) type Menus = BTreeMap<usize, Menu>;
pub(super) const FORMAT: &str = "rigzen.qc.microphone-verification";

// Keep each journal entry bounded. The complete, channel-specific
// menus are in the private preview and mandatory completion receipt.
fn address<S: serde::Serializer>(menu: &Menu, out: S) -> std::result::Result<S::Ok, S::Error> {
    json!({"model":menu.model,"index":menu.index}).serialize(out)
}

#[derive(Clone, Copy, Serialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub(super) enum Step<'a> {
    Insert {
        model: u32,
    },
    Microphone {
        #[serde(serialize_with = "address")]
        channel: &'a Menu,
        from: &'a str,
        to: &'a str,
    },
    Select {
        position: u8,
    },
}

impl Action for Step<'_> {
    const INTENT: &'static str = "microphone_trial";
    const OBSERVATION: &'static str = "microphone_readback";

    fn selection(self) -> Option<u8> {
        if let Self::Select { position } = self {
            Some(position)
        } else {
            None
        }
    }

    fn packet(self, id: u64, grid: &[u8]) -> Result<(u16, Vec<u8>)> {
        let body = match self {
            Self::Insert { model } => test_insertion(id, model)?,
            Self::Microphone { channel, from, to } => {
                ensure!(
                    (from == channel.default_key) != (to == channel.default_key)
                        && channel.project(grid, 2, 0, to)?.0 == from,
                    "unexpected QC microphone starting key"
                );
                channel.packet(id, 2, 0, from, to)?
            }
            Self::Select { .. } => anyhow::bail!("expected a QC microphone trial packet"),
        };
        Ok((GRID, body))
    }
}

fn cycle(
    menus: &Menus,
    insertion: &[u8],
    mut apply: impl FnMut(Step<'_>, &[u8], &[u8]) -> Result<()>,
) -> Result<usize> {
    // Validate both channels before changing either one.
    for channel in menus.values() {
        let (key, same) = channel.project(insertion, 2, 0, &channel.default_key)?;
        ensure!(
            key == channel.default_key && same == insertion,
            "QC factory microphone default differs on selector {}",
            channel.index
        );
    }
    let mut tested = 0;
    for channel in menus.values() {
        let default = &channel.default_key;
        for key in channel.choices.keys().filter(|key| *key != default) {
            let (old, chosen) = channel.project(insertion, 2, 0, key)?;
            let (prior, restored) = channel.project(&chosen, 2, 0, default)?;
            ensure!(
                old == *default && prior == *key && chosen != insertion && restored == insertion,
                "QC factory microphone change is not exactly reversible"
            );
            apply(
                Step::Microphone {
                    channel,
                    from: default,
                    to: key,
                },
                insertion,
                &chosen,
            )?;
            apply(
                Step::Microphone {
                    channel,
                    from: key,
                    to: default,
                },
                &chosen,
                insertion,
            )?;
            tested += 1;
        }
    }
    Ok(tested)
}

pub(super) fn review(plan: &VerificationPlan) -> Result<Value> {
    let trial = &plan.trials[0];
    let menus = &plan.microphones;
    ensure!(
        menus.keys().copied().eq([1, 9])
            && menus.iter().all(|(&index, menu)| menu.model == trial.id
                && menu.index == index
                && index < trial.count
                && menu.choices.contains_key(&menu.default_key)
                && menu.choices.len() > 1),
        "expected two QC microphone channels with defaults and alternatives"
    );
    let mut grid = rehearse::blank();
    let blank = grid.encode_to_vec();
    let insert = Step::Insert { model: trial.id };
    insert.packet(u64::MAX, &blank)?;
    let mut cabinet = rehearse::synthetic(trial);
    let mut selectors = BTreeMap::new();
    let mut channels = vec![];
    for menu in menus.values() {
        cabinet.params[menu.index]
            .param_values
            .fill(ParamValue::from_text(menu.default_key.clone()));
        let choices = menu
            .choices
            .iter()
            .map(|(k, v)| json!({"key":k,"label":v}))
            .collect::<Vec<_>>();
        selectors.insert(format!("IR SELECTOR [{}]", menu.index), choices);
        channels.push(json!({"index":menu.index,"default":menu.default_key,"alternatives":menu.choices.len()-1}));
    }
    let operator = json!({"format":"rigzen.mics","version":1,"firmware":crate::firmware::COROS,
        "cabinets":[{"id":trial.id,"model":trial.name,"selectors":selectors}]});
    let target = crate::qc::Catalog::from_target(plan.source.target_data().1)?;
    ensure!(
        catalog_mic::menus(&target, trial.id, &serde_json::to_vec(&operator)?)? == *menus,
        "selected QC microphone menus did not round trip"
    );
    grid.chains[2].models[0] = cabinet;
    let insertion = grid.encode_to_vec();
    compare::inserted(&blank, &insertion, trial)?;
    let alternatives = cycle(menus, &insertion, |step, old, _| {
        step.packet(u64::MAX, old)?;
        Ok(())
    })?;
    Ok(json!({
        "format":FORMAT,"version":1,"firmware":crate::firmware::COROS,"model":trial.id,
        "start":plan.source.report(false)?,"alternate":plan.spare,"isolation":plan.isolation,
        "catalog_sha256":plan.review()["catalog_sha256"],"cell":"R3C1","disconnected_row":true,
        "channels":channels,"operator_menu":operator,"alternatives":alternatives,
        "microphone_writes":alternatives*2,"grid_requests":1+alternatives*2,"selection_requests":2,
        "rehearsal":{"mode":"synthetic","device_access":false,"request_encodings":1+alternatives*2},
        "saved_preset_writes":0,"port_writes":0,"audio_playback":false,"asset_selection":false,
        "method":"Insert one cabinet on disconnected row 3. Verify each factory microphone from its own default, immediately restore it and return to the exact original blank."
    }))
}

pub(super) fn exercise(
    plan: &VerificationPlan,
    mut execute: impl FnMut(Step<'_>, u8, &[u8], bool) -> Result<Vec<u8>>,
) -> Result<Value> {
    if matches!(plan.review()["version"].as_u64(), Some(18 | 21)) {
        return exchange::exercise(plan, execute);
    }
    let trial = &plan.trials[0];
    let start = plan.source.position();
    let before = plan.source.working_grid();
    let insertion = execute(Step::Insert { model: trial.id }, start, before, false)?;
    compare::inserted(before, &insertion, trial)?;
    let alternatives = cycle(&plan.microphones, &insertion, |step, old, expected| {
        let actual = execute(step, start, old, true)?;
        ensure!(
            actual == expected,
            "QC microphone readback differed from the exact projected working grid"
        );
        Ok(())
    })?;
    ensure!(
        plan.review()["alternatives"] == alternatives,
        "incomplete QC microphone trial"
    );
    let empty = execute(
        Step::Select {
            position: plan.spare,
        },
        start,
        &insertion,
        true,
    )?;
    strict::blank(plan, plan.spare, &empty)?;
    let original = execute(Step::Select { position: start }, plan.spare, &empty, false)?;
    ensure!(
        original == before,
        "QC microphone trial did not restore the exact original blank"
    );
    let review = plan.review();
    Ok(
        json!({"format":"rigzen.qc.microphone-verification.result","version":1,
        "plan_id":plan.approval,"firmware":crate::firmware::COROS,"model":trial.id,
        "catalog_sha256":review["catalog_sha256"],"operator_menu":review["operator_menu"],
        "channels":review["channels"],"alternatives_verified":alternatives,"microphone_writes":2*alternatives,
        "grid_requests":1+2*alternatives,"selection_requests":2,"defaults_restored":true,"clean_blank":true,
        "returned_to_start":true,"directory_unchanged":true,"saved_preset_writes":0,"port_writes":0,
        "audio_playback":false,"audio_verified":false}),
    )
}

pub(super) fn replay(
    catalog: &mut crate::qc::Catalog,
    source: VacantGrid,
    preview: &Value,
    journal: &[u8],
    read: impl FnMut(usize) -> Result<Vec<u8>>,
) -> Result<()> {
    if matches!(preview["version"].as_u64(), Some(18 | 21)) {
        return exchange::replay(catalog, source, preview, journal, read);
    }
    let plan = VerificationPlan::microphones(
        source,
        serde_json::from_value(preview["alternate"].clone())?,
        serde_json::from_value(preview["model"].clone())?,
        &serde_json::to_vec(&preview["operator_menu"])?,
        serde_json::from_value(preview["isolation"].clone())?,
    )?;
    let digest = catalog.target_sha()?;
    ensure!(
        plan.review()["catalog_sha256"] == digest,
        "QC microphone trial uses different declarations"
    );
    let mut log = strict::Replay::new(&plan, preview, journal, read)?;
    let result = exercise(&plan, |task, pos, old, dirty| {
        log.step(task, pos, old, dirty)
    })?;
    log.finish(result)?;
    catalog.add_verified_mics(&digest, plan.source.device(), plan.microphones)
}
