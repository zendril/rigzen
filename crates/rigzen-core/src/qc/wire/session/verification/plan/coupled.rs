//! Isolated trial of one Multivoicer selector. The QC can change four
//! additional controls with that one request. A separate trial can restore
//! four retained intervals only after full, independent v1 journal replay.
use super::{strict::Action, *};
use crate::qc::{
    Catalog,
    preset::{Flag, ParamValue},
    source::install::{catalog_scalar, test_insertion},
    wire::GRID,
};

pub const FORMAT: &str = "rigzen.qc.coupled-selector";
const MODEL: u32 = 18012;
type Group = [(usize, f32, f32); 5];

#[derive(Clone, Copy, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Step {
    Insert,
    Selector { index: usize, bits: u32 },
    RestoreInterval { index: usize, bits: u32 },
    Select { position: u8 },
}

impl Action for Step {
    const INTENT: &'static str = "coupled_selector";
    const OBSERVATION: &'static str = "coupled_readback";

    fn selection(self) -> Option<u8> {
        match self {
            Self::Select { position } => Some(position),
            _ => None,
        }
    }

    fn packet(self, id: u64, _: &[u8]) -> Result<(u16, Vec<u8>)> {
        let data = match self {
            Self::Insert => test_insertion(id, MODEL)?,
            Self::Selector { index, bits } => {
                let allowed = match index {
                    49 => [1_f32, 25. / 26.],
                    50 => [0_f32, 1. / 17.],
                    _ => anyhow::bail!("protected Multivoicer address"),
                };
                ensure!(
                    allowed.iter().any(|n| n.to_bits() == bits),
                    "unreviewed Multivoicer choice"
                );
                catalog_scalar(id, 2, 0, index, f32::from_bits(bits))?
            }
            Self::RestoreInterval { index, bits } => {
                let original: f32 = match index {
                    7 | 19 => 18. / 28.,
                    13 => 16. / 28.,
                    25 => 21. / 28.,
                    _ => anyhow::bail!("protected Multivoicer interval"),
                };
                ensure!(
                    original.to_bits() == bits,
                    "unreviewed Multivoicer interval"
                );
                catalog_scalar(id, 2, 0, index, original)?
            }
            Self::Select { .. } => anyhow::bail!("unexpected Multivoicer selection packet"),
        };
        Ok((GRID, data))
    }
}

struct Expected {
    change: Step,
    off: Step,
    changed: Vec<u8>,
    retained: Vec<u8>,
}

fn project(insertion: &[u8], selected: Group, protected: Group) -> Result<Expected> {
    ensure!(
        !compare::bypass(insertion, 0, MODEL)?.0,
        "unexpected Multivoicer bypass"
    );
    for (index, initial, _) in protected {
        let (actual, _) = compare::scalar(insertion, MODEL, index, initial)?;
        ensure!(
            actual.to_bits() == initial.to_bits(),
            "other Multivoicer group changed"
        );
    }
    let mut changed = insertion.to_vec();
    for (index, initial, target) in selected {
        let (actual, next) = compare::scalar(&changed, MODEL, index, target)?;
        ensure!(
            actual.to_bits() == initial.to_bits(),
            "unexpected Multivoicer insertion at {index}"
        );
        changed = next;
    }
    let (index, from, to) = selected[0];
    let (_, retained) = compare::scalar(&changed, MODEL, index, from)?;
    let mut original = retained.clone();
    for &(field, value, _) in &selected[1..] {
        original = compare::scalar(&original, MODEL, field, value)?.1;
    }
    ensure!(
        original == insertion && retained != changed && retained != insertion,
        "invalid Multivoicer group projection"
    );
    Ok(Expected {
        change: Step::Selector {
            index,
            bits: to.to_bits(),
        },
        off: Step::Selector {
            index,
            bits: from.to_bits(),
        },
        changed,
        retained,
    })
}

fn other(key: &str) -> &'static str {
    if key == "VOICING" {
        "MIDI CH"
    } else {
        "VOICING"
    }
}

// A direct restore can only start after Off produced the exact retained
// projection. Every next packet depends on the previous complete grid.
fn restore_intervals(
    selected: Group,
    retained: &[u8],
    insertion: &[u8],
    mut confirm: impl FnMut(Step, &[u8], &[u8]) -> Result<()>,
) -> Result<()> {
    ensure!(selected[0].0 == 49, "expected VOICING");
    let mut previous = retained.to_vec();
    for &(index, original, retained_value) in &selected[1..] {
        let (actual, next) = compare::scalar(&previous, MODEL, index, original)?;
        ensure!(
            actual.to_bits() == retained_value.to_bits() && next != previous,
            "unexpected retained interval at {index}"
        );
        confirm(
            Step::RestoreInterval {
                index,
                bits: original.to_bits(),
            },
            &previous,
            &next,
        )?;
        previous = next;
    }
    ensure!(
        previous == insertion,
        "Multivoicer intervals did not restore the insertion"
    );
    Ok(())
}

impl VerificationPlan {
    pub fn coupled_selector(
        source: VacantGrid,
        spare: u8,
        model: u32,
        key: &str,
        isolation: Isolation,
    ) -> Result<Self> {
        Self::selector_trial(source, spare, model, key, isolation, None)
    }

    pub fn restore_retained(
        source: VacantGrid,
        spare: u8,
        model: u32,
        key: &str,
        isolation: Isolation,
        evidence: &Catalog,
    ) -> Result<Self> {
        Self::selector_trial(source, spare, model, key, isolation, Some(evidence))
    }

    fn selector_trial(
        source: VacantGrid,
        spare: u8,
        model: u32,
        key: &str,
        isolation: Isolation,
        evidence: Option<&Catalog>,
    ) -> Result<Self> {
        ensure!(model == MODEL, "--coupled-selector requires --id 18012");
        let mut plan = Self::new(source, spare, &[MODEL], 0, false, isolation)?;
        let catalog = Catalog::from_target(plan.source.target_data().1)?;
        let selected = catalog.multivoicer_group(key)?;
        let protected = catalog.multivoicer_group(other(key))?;
        let trial = &mut plan.trials[0];
        ensure!(
            trial.count == 56 && !trial.plugin,
            "unsupported Multivoicer layout"
        );
        trial.probes.clear();
        trial.bypass_test = false;
        let mut grid = rehearse::blank();
        let empty = grid.encode_to_vec();
        Step::Insert.packet(1, &empty)?;
        let mut block = rehearse::synthetic(trial);
        for (index, initial, _) in selected.fields.into_iter().chain(protected.fields) {
            block.params[index]
                .param_values
                .fill(ParamValue::from_float(initial));
        }
        grid.chains[2].models[0] = block;
        let mask = &mut grid.bypass[2].columns[0];
        mask.scene_mode = Some(false);
        mask.scenes = vec![Flag { bypass: false }; 8];
        let insertion = grid.encode_to_vec();
        compare::inserted(&empty, &insertion, trial)?;
        let group = project(&insertion, selected.fields, protected.fields)?;
        group.change.packet(2, &insertion)?;
        group.off.packet(3, &group.changed)?;
        let mut review = json!({
            "format":FORMAT,"version":1,"firmware":crate::firmware::COROS,
            "start":plan.source.report(false)?,"alternate":spare,"isolation":isolation,
            "catalog_sha256":catalog.draft_sha(),"model":MODEL,"name":trial.name,
            "cell":"R3C1","disconnected_row":true,"scope":"shared",
            "selector":key,"fields":selected.labels,"protected_selector":other(key),
            "expected_change":"selector_and_four_voices",
            "allowed_off_results":["exact_insertion","four_voices_retained"],
            "max_parameter_writes":2,"dependent_writes":0,
            "grid_requests":3,"selection_requests":2,"saved_preset_writes":0,
            "port_writes":0,"max_bypass_writes":0,"audio_playback":false,
            "method":"Insert on disconnected row 3. Change one selector and check all five settings across eight scenes. Select Off. Require exact restoration or precisely four retained voice settings. Discard the isolated insertion through the alternate blank and verify exact return."
        });
        if let Some(prior) = evidence {
            ensure!(
                key == "VOICING" && prior.target_sha()? == catalog.draft_sha(),
                "direct restoration requires a matching VOICING trial"
            );
            review["prior_journal_sha256"] =
                prior.retained_voicing_journal(plan.source.device())?.into();
            restore_intervals(
                selected.fields,
                &group.retained,
                &insertion,
                |step, old, _| {
                    step.packet(u64::MAX, old)?;
                    Ok(())
                },
            )?;
            review["version"] = 2.into();
            review["max_parameter_writes"] = 6.into();
            review["dependent_writes"] = 4.into();
            review["grid_requests"] = 7.into();
            review["allowed_off_results"] = json!(["four_voices_retained"]);
            review["method"] = "Reproduce the exact observed VOICING change and retained intervals after Off. Restore each of the four intervals to its measured insertion value, checking all grid bytes after each request. Discard the isolated insertion through the alternate blank and verify exact return.".into();
            for row in &mut review["fields"]
                .as_array_mut()
                .context("missing Multivoicer fields")?[1..]
            {
                row["direct_write"] = true.into();
                row["restore_only"] = true.into();
            }
        }
        plan.complete_trial(review)
    }
}

pub fn exercise(
    plan: &VerificationPlan,
    mut execute: impl FnMut(Step, u8, &[u8], bool) -> Result<Vec<u8>>,
) -> Result<Value> {
    let key = plan.review()["selector"]
        .as_str()
        .context("missing Multivoicer selector")?;
    let catalog = Catalog::from_target(plan.source.target_data().1)?;
    let selected = catalog.multivoicer_group(key)?;
    let protected = catalog.multivoicer_group(other(key))?;
    let start = plan.source.position();
    let before = plan.source.working_grid();
    let inserted = execute(Step::Insert, start, before, false)?;
    compare::inserted(before, &inserted, &plan.trials[0])?;
    let group = project(&inserted, selected.fields, protected.fields)?;
    let changed = execute(group.change, start, &inserted, true)?;
    ensure!(
        changed == group.changed,
        "Multivoicer change differs from the complete five-setting projection"
    );
    let off = execute(group.off, start, &changed, true)?;
    let restored = off == inserted;
    ensure!(
        restored || off == group.retained,
        "Multivoicer Off changed unexpected settings. Inspect the private journal"
    );
    let direct = plan.review()["version"] == 2;
    let departure = if direct {
        ensure!(
            !restored && key == "VOICING",
            "expected exactly four retained Multivoicer intervals"
        );
        restore_intervals(selected.fields, &off, &inserted, |step, old, expected| {
            ensure!(
                execute(step, start, old, true)? == expected,
                "Multivoicer interval restoration differed from its complete projection"
            );
            Ok(())
        })?;
        &inserted
    } else {
        &off
    };
    let alternate = execute(
        Step::Select {
            position: plan.spare,
        },
        start,
        departure,
        true,
    )?;
    strict::blank(plan, plan.spare, &alternate)?;
    ensure!(
        execute(
            Step::Select { position: start },
            plan.spare,
            &alternate,
            false
        )? == before,
        "Multivoicer trial did not return to the exact starting blank"
    );
    let mut result = json!({
        "format":"rigzen.qc.coupled-selector.result","version":1,"plan_id":plan.approval,
        "model":MODEL,"selector":key,"parameter_writes":2,"dependent_writes":0,
        "change_verified":true,"affected_settings":5,"scenes_per_setting":8,
        "off_restored_group":restored,"retained_voice_settings":if restored {0} else {4},
        "clean_blank":true,"returned_to_start":true,"directory_unchanged":true,
        "saved_preset_writes":0,"audio_playback":false
    });
    if direct {
        result["version"] = 2.into();
        result["parameter_writes"] = 6.into();
        result["dependent_writes"] = 4.into();
        result["direct_restoration_verified"] = true.into();
    }
    Ok(result)
}

pub fn replay(
    catalog: &mut Catalog,
    source: VacantGrid,
    preview: &Value,
    journal: &[u8],
    read: impl FnMut(usize) -> Result<Vec<u8>>,
) -> Result<()> {
    let key = preview["selector"]
        .as_str()
        .context("missing Multivoicer selector")?;
    let plan = VerificationPlan::selector_trial(
        source,
        serde_json::from_value(preview["alternate"].clone())?,
        serde_json::from_value(preview["model"].clone())?,
        key,
        serde_json::from_value(preview["isolation"].clone())?,
        (preview["version"] == 2).then_some(&*catalog),
    )?;
    ensure!(
        plan.review()["catalog_sha256"] == catalog.target_sha()?,
        "QC Multivoicer declarations differ"
    );
    let mut log = strict::Replay::new(&plan, preview, journal, read)?;
    let result = exercise(&plan, |step, position, old, dirty| {
        log.step(step, position, old, dirty)
    })?;
    let restored = result["off_restored_group"] == true;
    log.finish(result)?;
    catalog.record_multivoicer(
        plan.source.device(),
        key,
        restored,
        journal,
        preview["version"] == 2,
    )
}
