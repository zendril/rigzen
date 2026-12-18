//! Exercise the published authoring and rehearsal paths without opening a
//! transport. The optional archive only contributes aggregate diagnostics.
use super::*;
use crate::h90::{install::WorkingObservation, models::Shape};
use crate::source::Adjustment;

/// Build an input from the registry, including each available mapping.
/// Explicit values for fields with no default are synthetic test inputs.
fn bank(side: char, model: &'static Model) -> Value {
    let mut controls = json!({});
    let mut assignments = json!({});
    for f in &model.controls {
        if !model.initial.contains_key(f.key) {
            controls[f.key] = json!(f.choices.first().copied().unwrap_or(f.min));
        }
    }
    for t in model.mappings.iter().filter(|t| t.sides.contains(&side)) {
        assignments[t.key] = match t.kind {
            Kind::HotSwitch => json!({"hot_switch":2,"end":0.5}),
            Kind::Expression => json!({"expression":[0,1]}),
            Kind::Midi => json!({"midi_cc":t.editable_cc[0],"range":[0,1]}),
        };
    }
    json!({"algorithm":model.name,"controls":controls,"assignments":assignments})
}

fn edit(at: &str, control: &str, value: Value) -> Adjustment {
    Adjustment {
        at: at.to_string(),
        control: control.to_string(),
        value,
        scene: None,
    }
}

fn exercise(layout: &Shape, route: &str) -> Result<Value> {
    let mut document = json!({"format":FORMAT,"version":1,"name":"Regression","routing":route});
    for (side, model) in layout.sides() {
        document[side.to_ascii_lowercase().to_string()] = bank(side, model);
    }
    let (start, report) = Tone::check_document(&serde_json::to_vec(&document)?, true)?;
    ensure!(
        report["native_roundtrip_verified"] == true,
        "program changed during encoding"
    );
    let mut controls = Vec::new();
    let mut assignments = Vec::new();
    let mut working = Vec::new();
    for (side, model) in layout.sides() {
        let name = side.to_string();
        let bank = if side == 'A' {
            &start.a
        } else {
            start.b.as_ref().context("missing B")?
        };
        for (index, f) in model.controls.iter().enumerate() {
            let current = bank.controls[f.name].number(f)?;
            let value = if let Some(labels) = f.labels {
                json!(labels[usize::from(current == 0.)])
            } else {
                let [low, high] =
                    if let (Some(low), Some(high)) = (f.choices.first(), f.choices.last()) {
                        [*low, *high]
                    } else {
                        [f.min, f.max]
                    };
                json!(if current == high { low } else { high })
            };
            controls.push(edit(&name, f.key, value));
            if let Some(rule) = model.working_input(side, index) {
                let [low, high] = rule.bounds().map(f64::from);
                ensure!(
                    rule.accepts(current),
                    "no reversible start at {side}.{}",
                    f.name
                );
                working.push(edit(
                    &name,
                    f.name,
                    json!(if current == high { low } else { high }),
                ));
            }
        }
        let address = format!("{}.assignments", side.to_ascii_lowercase());
        for target in model.mappings.iter().filter(|t| t.sides.contains(&side)) {
            let value = match target.kind {
                Kind::HotSwitch => json!({"hot_switch":2,"end":0.75}),
                Kind::Expression => json!({"expression":[1,0]}),
                Kind::Midi => json!({"midi_cc":target.editable_cc.last(),"range":[0.875,0.125]}),
            };
            assignments.push(edit(&address, target.key, value));
        }
    }
    let program = start.revise_many(&controls)?.revise_many(&assignments)?;
    let reread = Tone::parse(program.yaml()?.as_bytes())?;
    ensure!(
        program == reread && program.definition()? != start.definition()?,
        "revision did not survive the H90 round trip"
    );
    let mut session = Rehearsal::default();
    session.apply(&start, None)?;
    let mut revised = start.clone();
    if !working.is_empty() {
        revised = start.revise_many(&working)?;
        let preview = session.preview(&revised)?;
        let approval = preview["preview_id"]
            .as_str()
            .context("working edit blocked")?;
        let result = session.apply(&revised, Some(approval))?;
        ensure!(
            result["working_edits"] == working.len()
                && session.apply(&revised, Some(approval)).is_err(),
            "working rehearsal count or stale approval mismatch"
        );
    }
    let repeat = session.apply(&revised, None)?;
    ensure!(
        repeat["working_edits"] == 0,
        "identical H90 revision would write"
    );
    let saved = session.save(&revised)?;
    ensure!(
        saved["simulated_save"] == true && saved["native_roundtrip_verified"] == true,
        "H90 simulated save failed"
    );
    Ok(
        json!({"a":layout.effects[0],"b":layout.effects[1],"routing":route,
        "program_controls_revised":controls.len(),"assignments_revised":assignments.len(),
        "working_edits_rehearsed":working.len(),"repeat_edits":0,
        "native_roundtrip_verified":true,"simulated_save":true}),
    )
}

fn display_drafts(names: &BTreeSet<&str>) -> Result<Value> {
    use display::{DISPLAY, Domain};
    let mut reports = Vec::new();
    for (name, profile) in DISPLAY.iter().filter(|(n, _)| names.contains(n.as_str())) {
        ensure!(
            BOOK.named(name).is_none(),
            "overlapping display and native profiles"
        );
        let document =
            serde_json::to_vec(&json!({"format":draft::FORMAT,"version":1,"name":"Display",
             "a":{"algorithm":name},"b":{"algorithm":name}}))?;
        ensure!(
            Tone::trial_candidate(&document).is_err(),
            "display profile became a trial candidate"
        );
        // One revision per control allows different prerequisites on the
        // same knob (e.g. the oscillator or envelope on Instant Phaser).
        for (key, domain) in &profile.controls {
            let mut edits = Vec::new();
            let (low, high) = match domain {
                Domain::Number {
                    min, max, requires, ..
                } => {
                    if let Some(c) = requires {
                        edits.push(edit("A", &c.control, json!(c.any_of.first())));
                        edits.push(edit("B", &c.control, json!(c.any_of.last())));
                    }
                    (json!(min), json!(max))
                }
                Domain::Choice { choices, .. } => (json!(choices.first()), json!(choices.last())),
                Domain::Values { values, .. } => (json!(values.first()), json!(values.last())),
            };
            edits.push(edit("A", key, low.clone()));
            edits.push(edit("B", key, high.clone()));
            let revised = draft::check(&document, names, Some(&edits), false)?;
            let yaml = revised["yaml"]
                .as_str()
                .context("missing display draft")?
                .as_bytes();
            let repeated = draft::check(yaml, names, Some(&edits), false)?;
            ensure!(
                revised["changed"] == true
                    && repeated["changed"] == false
                    && revised["definition"]["a"]["controls"][key] == low
                    && revised["definition"]["b"]["controls"][key] == high
                    && revised["yaml"] == repeated["yaml"]
                    && revised["eligible_for_review"] == false
                    && revised["native_roundtrip_verified"] == false,
                "invalid display-only H90 revision for {name}.{key}"
            );
        }
        reports.push(
            json!({"algorithm":name,"controls_on_each_side":profile.controls.len(),
                            "unchanged_repeat":true}),
        );
    }
    Ok(json!(reports))
}

fn arrangements(names: &BTreeSet<&str>) -> Result<Value> {
    // Use each directory entry on both sides. A rotation gives coverage
    // linear in the size of the catalog, without claiming every pairing.
    let effects = names
        .iter()
        .copied()
        .filter(|name| *name != BOOK.thru.name)
        .collect::<Vec<_>>();
    for (i, a) in effects.iter().enumerate() {
        let b = effects[(i + 1) % effects.len()];
        let pair = json!({"format":draft::FORMAT,"version":1,"name":"Pair","routing":"series",
            "a":{"algorithm":a},"b":{"algorithm":b}});
        let baseline = draft::check(&serde_json::to_vec(&pair)?, names, None, false)?;
        let edits = [
            edit("layout", "routing", json!("parallel")),
            edit("a.settings", "input_gain_db", json!(-2.0)),
            edit("b.settings", "tails", json!(true)),
            edit("program", "mix_percent", json!(75)),
        ];
        let revised = draft::check(
            baseline["yaml"]
                .as_str()
                .context("missing draft YAML")?
                .as_bytes(),
            names,
            Some(&edits),
            false,
        )?;
        let d = &revised["definition"];
        ensure!(
            d["a"]["algorithm"] == *a
                && d["b"]["algorithm"] == b
                && d["routing"] == "parallel"
                && d["a"]["settings"]["input_gain_db"] == -2.0
                && d["b"]["settings"]["tails"] == true
                && d["program"]["mix_percent"] == 75,
            "H90 draft did not retain the arrangement"
        );
    }

    // Exercise all combinations for which both sides have independent,
    // reviewed native control and assignment profiles.
    let side = |letter: char| {
        BOOK.algorithms
            .iter()
            .filter(move |m| m.mappings.iter().any(|t| t.sides.contains(&letter)))
    };
    let mut layouts = Vec::new();
    for a in side('A') {
        for b in std::iter::once(None).chain(side('B').map(Some)) {
            for route in ["series", "parallel"] {
                let mut pair = json!({"format":draft::FORMAT,"version":1,"name":"Pair",
                    "routing":route,"a":bank('A',a)});
                if let Some(b) = b {
                    pair["b"] = bank('B', b);
                }
                let result = draft::check(&serde_json::to_vec(&pair)?, names, None, false)?;
                ensure!(
                    result["native_roundtrip_verified"] == true,
                    "incomplete H90 composition"
                );
                let eligible = BOOK
                    .layout([a.code, b.map_or(BOOK.thru.code, |m| m.code)])
                    .is_some_and(|s| s.create.contains(&route));
                ensure!(
                    result["eligible_for_review"] == eligible,
                    "unexpected H90 draft promotion"
                );
                layouts.push(json!({"a":a.name,"b":b.map_or(BOOK.thru.name,|m|m.name),
                    "routing":route,"eligible_for_review":eligible}));
            }
        }
    }
    Ok(json!({"algorithms_on_both_sides":effects.len(),
        "arrangements_revised":effects.len(),"native_roundtrips":layouts}))
}

pub fn regression(
    observation: Option<&WorkingObservation>,
    expected: Option<usize>,
) -> Result<Value> {
    let mut count = BOOK.algorithms.len();
    let mut captured = Value::Null;
    if let Some(observation) = observation {
        let models = observation.models(None)?;
        count = usize::try_from(
            models["coverage"]["algorithms"]
                .as_u64()
                .context("missing H90 algorithm count")?,
        )?;
        captured = json!({"coverage":models["coverage"],"saved_programs":models["saved_programs"]});
    }
    if let Some(expected) = expected {
        ensure!(
            count == expected,
            "expected {expected} H90 algorithms excluding Thru, found {count}"
        );
    }
    let mut names = draft::directory(observation)?;
    let mut drafts = arrangements(&names)?;
    ensure!(
        drafts["algorithms_on_both_sides"] == count,
        "H90 algorithm coverage mismatch"
    );
    if observation.is_none() {
        names.extend(display::DISPLAY.keys().map(String::as_str));
    }
    drafts["display"] = display_drafts(&names)?;
    let mut programs = Vec::new();
    for layout in &BOOK.layouts {
        for route in &layout.create {
            programs.push(exercise(layout, route).with_context(|| {
                format!("H90 regression failed for {:?} {route}", layout.effects)
            })?);
        }
    }
    ensure!(!programs.is_empty(), "missing H90 regression programs");
    Ok(
        json!({"format":"rigzen.h90.regression","version":1,"firmware":crate::firmware::H90,
        "algorithms":count,"registered_algorithms":BOOK.algorithms.len(),"capture":captured,
        "drafts":drafts,"programs":programs,"simulation":true,"device_access":false,"device_writes":0,
        "hardware_verified":false,"saved":false,"recall_verified":false}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_native_compositions_never_expand_the_live_layouts() -> Result<()> {
        use crate::h90::{builder, install::References};
        let mut doc = Tone::parse(EXAMPLE.as_bytes())?;
        let mut b: Bank = serde_json::from_value(bank('B', BOOK.named("Spring").unwrap()))?;
        b.normalize('B', Mode::Program, false, None)?;
        doc.b = Some(b);
        doc.routing = Some("parallel".into());
        doc.name = Some("Synthetic reference".into());
        let mut d = doc.definition()?;
        let raw = builder::build(&d)?;
        assert!(Definition::read(&raw).is_err());
        assert!(Tone::parse(&serde_json::to_vec(&doc)?).is_err());
        let mut refs = References::default();
        refs.add(raw.clone())?;
        assert!(refs.add(raw).is_err());
        assert!(refs.add(b"invalid".to_vec()).is_err());
        let report = refs.include(json!({}), Some("spring"));
        let pair = &report["references"]["layouts"][0];
        assert_eq!(pair["a"], "Room");
        assert_eq!(pair["b"], "Spring");
        assert_eq!(pair["checked_files"], 1);
        assert_eq!(pair["with_creation_encoder"], 0);
        assert_eq!(pair["rebuilt_controls"], 22);
        assert!(!report.to_string().contains("Synthetic reference"));
        assert_eq!(
            refs.include(json!({}), Some("Rotary"))["references"]["layouts"],
            json!([])
        );
        d.a.algorithm.as_mut().unwrap().code = BOOK.named("Spring").unwrap().code;
        assert!(refs.add(builder::build(&d)?).is_err());
        Ok(())
    }

    #[test]
    fn all_registered_layouts_rehearse_their_editable_controls() -> Result<()> {
        let count = BOOK.algorithms.len();
        assert!(regression(None, Some(count + 1)).is_err());
        let report = regression(None, Some(count))?;
        assert_eq!(report["drafts"]["algorithms_on_both_sides"], count);
        let native = report["drafts"]["native_roundtrips"].as_array().unwrap();
        assert!(native.iter().any(|row| row["a"] == "Room"
            && row["b"] == "Spring"
            && row["routing"] == "parallel"
            && row["eligible_for_review"] == false));
        let programs = report["programs"].as_array().unwrap();
        assert_eq!(
            programs.len(),
            BOOK.layouts.iter().map(|s| s.create.len()).sum::<usize>()
        );
        for item in programs {
            assert!(item["working_edits_rehearsed"].as_u64().unwrap() > 0);
            assert!(item["program_controls_revised"].as_u64().unwrap() > 0);
            assert!(item["assignments_revised"].as_u64().unwrap() > 0);
            assert_eq!(item["native_roundtrip_verified"], true);
            assert_eq!(item["repeat_edits"], 0);
        }
        assert_eq!(report["saved"], false);
        assert_eq!(report["device_writes"], 0);
        Ok(())
    }
}
