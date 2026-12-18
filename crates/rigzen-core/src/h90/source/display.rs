//! A subset of display controls from the Eventide H90 Algorithm Guide.
//! See docs/h90.md for the chapters and scope. No device keys, native
//! defaults, encoders or assignments can be derived from these domains.
use super::*;
use std::sync::LazyLock;

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Domain {
    Number {
        min: f64,
        max: f64,
        unit: Option<String>,
        #[serde(default)]
        integer: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        step: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        requires: Option<Condition>,
    },
    Choice {
        choices: Vec<String>,
        #[serde(default)]
        mode_only: bool,
    },
    Values {
        unit: String,
        values: Vec<f64>,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Condition {
    pub(super) control: String,
    pub(super) any_of: Vec<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Display {
    chapter: String,
    pub(super) controls: BTreeMap<String, Domain>,
}

pub(super) static DISPLAY: LazyLock<BTreeMap<String, Display>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("display.json"))
        .expect("invalid bundled H90 display profiles")
});

pub(super) fn discovery(query: Option<&str>) -> Value {
    let algorithms = DISPLAY
        .iter()
        .filter(|(name, _)| query.is_none_or(|q| name.eq_ignore_ascii_case(q)))
        .collect::<BTreeMap<_, _>>();
    json!({"algorithms":algorithms,"source":"Eventide H90 Algorithm Guide","manual_version":"1.12.5",
        "scope":"draft_only","partial":true,"tempo_sync":false,
        "mode_only":"choose the named mode without an amount",
        "number":"inclusive bounds, step from min when listed",
        "values":"only the listed numbers",
        "requires":"same side control must have a listed value in the revised draft",
        "native_layout":false,"device_write_allowed":false,"assignments":false,
        "remove_control":{"remove":true}})
}

pub(super) fn validate(side: char, bank: &Bank) -> Result<()> {
    ensure!(
        bank.assignments.is_none(),
        "no assignment profile on H90 side {side}"
    );
    let model = DISPLAY.get(bank.algorithm.as_str());
    for (key, value) in &bank.controls {
        let domain = model
            .and_then(|m| m.controls.get(key.as_str()))
            .with_context(|| format!("no draft control {side}.{key} for {}", bank.algorithm))?;
        match domain {
            Domain::Choice { choices, .. } => ensure!(
                matches!(value, ControlValue::Label(s) if choices.contains(s)),
                "{side}.{key} needs one of {choices:?}"
            ),
            Domain::Values { values, .. } => ensure!(
                matches!(value, ControlValue::Number(v) if values.contains(v)),
                "{side}.{key} needs one of {values:?}"
            ),
            Domain::Number {
                min,
                max,
                integer,
                step,
                requires,
                ..
            } => {
                let ControlValue::Number(n) = value else {
                    bail!("{side}.{key} needs a number");
                };
                ensure!(
                    (*min..=*max).contains(n) && (!integer || n.fract() == 0.),
                    "{side}.{key} needs {} between {min} and {max}",
                    if *integer { "an integer" } else { "a number" }
                );
                if let Some(step) = step {
                    ensure!(
                        (n - min) % f64::from(*step) == 0.,
                        "{side}.{key} needs steps of {step}"
                    );
                }
                if let Some(c) = requires {
                    ensure!(
                        matches!(bank.controls.get(&c.control), Some(ControlValue::Label(v)) if c.any_of.contains(v)),
                        "{side}.{key} requires {side}.{} set to one of {:?}",
                        c.control,
                        c.any_of
                    );
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Adjustment;

    #[test]
    fn display_domains_are_strict_and_never_imply_native_layouts() -> Result<()> {
        // Parse through the same duplicate-key checks as a user document.
        let _: Value = crate::source::change_document(include_bytes!("display.json"))?;
        let mut doc = json!({"format":draft::FORMAT,"version":1,"name":"Display test"});
        let inspect = |d: &Value| draft::draft(&serde_json::to_vec(d)?, None, None, false);
        for (name, profile) in DISPLAY.iter() {
            assert!(BOOK.named(name).is_none());
            assert!(!profile.chapter.is_empty() && !profile.controls.is_empty());
            for (control, domain) in &profile.controls {
                let mut invalid = vec![json!(true), json!(null), json!({})];
                let mut required = json!({});
                match domain {
                    Domain::Choice { choices, .. } => {
                        assert!(choices.len() > 1);
                        assert_eq!(choices.len(), choices.iter().collect::<BTreeSet<_>>().len());
                        invalid.extend([json!("Unknown"), json!(0)]);
                        for label in choices {
                            doc["a"] = json!({"algorithm":name,"controls":{(control):label}});
                            let report = inspect(&doc)?;
                            assert_eq!(
                                report["definition"]["a"]["controls"][control],
                                label.as_str()
                            );
                            assert_eq!(report["native_roundtrip_verified"], false);
                            assert_eq!(report["eligible_for_review"], false);
                        }
                    }
                    Domain::Values { values, .. } => {
                        assert!(values.len() > 1 && values.windows(2).all(|w| w[0] < w[1]));
                        invalid.extend([json!("Unknown"), json!(values[0] + 0.5)]);
                        for value in values {
                            doc["a"] = json!({"algorithm":name,"controls":{(control):value}});
                            let report = inspect(&doc)?;
                            assert_eq!(report["definition"]["a"]["controls"][control], *value);
                        }
                    }
                    Domain::Number {
                        min,
                        max,
                        integer,
                        step,
                        requires,
                        ..
                    } => {
                        assert!(min < max);
                        invalid.extend([json!(min - 1.), json!(max + 1.), json!(min.to_string())]);
                        if *integer {
                            invalid.push(json!(min + 0.5));
                        }
                        if let Some(step) = step {
                            assert!(*step > 1);
                            invalid.push(json!(min + 1.));
                        }
                        if let Some(condition) = requires {
                            doc["a"] = json!({"algorithm":name,"controls":{(control):min}});
                            assert!(
                                inspect(&doc).is_err(),
                                "{name} allowed {control} without mode"
                            );
                            let Domain::Choice { choices, .. } =
                                &profile.controls[&condition.control]
                            else {
                                panic!("missing H90 mode selector for {name}.{control}");
                            };
                            assert!(!condition.any_of.is_empty());
                            for value in &condition.any_of {
                                assert!(choices.contains(value));
                            }
                            for value in choices {
                                doc["a"]["controls"][&condition.control] = json!(value);
                                assert_eq!(
                                    inspect(&doc).is_ok(),
                                    condition.any_of.contains(value),
                                    "{name}.{control} in {value}"
                                );
                            }
                            required[&condition.control] = json!(condition.any_of[0]);
                        }
                    }
                }
                for value in invalid {
                    doc["a"] = json!({"algorithm":name,"controls":required});
                    doc["a"]["controls"][control] = value;
                    assert!(inspect(&doc).is_err(), "{name} accepted invalid {control}");
                }
            }
        }
        Ok(())
    }

    #[test]
    fn validate_the_whole_revision_before_enforcing_display_modes() -> Result<()> {
        let raw=br#"{"format":"rigzen.h90.draft","version":1,"name":"Voices","a":{"algorithm":"MicroPitch"}}"#;
        let edit = |bytes: &[u8], changes: Value| {
            let edits = Adjustment::parse_list(&serde_json::to_vec(&changes)?)?;
            draft::draft(bytes, None, Some(&edits), false)
        };
        let rate = json!({"at":"A","control":"Mod Rate","value":0.25});
        let mode = json!({"at":"A","control":"Mod Source","value":"LFO"});
        let env = json!({"at":"A","control":"Mod Source","value":"+Env"});
        let clear = json!({"at":"A","control":"Mod Rate","value":{"remove":true}});
        assert!(edit(raw, json!([rate])).is_err());
        assert!(edit(raw, json!([mode, mode])).is_err());
        assert!(edit(raw, json!([clear])).is_err());
        let revised = edit(raw, json!([rate, mode]))?;
        assert_eq!(revised, edit(raw, json!([mode, rate]))?);
        let yaml = revised["yaml"].as_str().unwrap().as_bytes();
        assert!(edit(yaml, json!([env])).is_err());
        let removed = edit(yaml, json!([env, clear]))?;
        assert_eq!(
            removed["definition"]["a"]["controls"],
            json!({"Mod Source":"+Env"})
        );
        assert!(draft::check(yaml, &BTreeSet::from(["Room"]), None, false).is_err());
        assert!(draft::draft(yaml, None, None, true).is_err());
        assert!(Tone::trial_candidate(yaml).is_err());
        let mut promotion = revised["definition"].clone();
        promotion["format"] = json!(FORMAT);
        assert!(Tone::parse(&serde_json::to_vec(&promotion)?).is_err());
        Ok(())
    }
}
