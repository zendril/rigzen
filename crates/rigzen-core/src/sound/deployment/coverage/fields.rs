//! Classify the projected representation, including resolved MIDI. A path
//! in a group covers its whole subtree. Repeated QC array positions share
//! one rule. New top-level fields fall back to unknown.
use super::*;

#[derive(Serialize)]
struct Group {
    classification: Class,
    values: usize,
    paths: BTreeSet<String>,
}

#[derive(Default, Serialize)]
struct Fields(BTreeMap<&'static str, Group>);

fn count(value: &Value) -> usize {
    match value {
        Value::Array(a) => a.iter().map(count).sum(),
        Value::Object(o) => o.values().map(count).sum(),
        Value::Null => 0,
        _ => 1,
    }
}

impl Fields {
    fn add(&mut self, area: &'static str, path: &str, value: &Value) {
        let row = self.0.entry(area).or_insert_with(|| Group {
            classification: if area == "other" {
                Class::Unknown
            } else {
                Class::FullyManaged
            },
            values: 0,
            paths: BTreeSet::new(),
        });
        row.values += count(value);
        row.paths.insert(path.to_owned());
    }

    fn grid(&mut self, path: &str, v: &Value, in_cell: bool) {
        match v {
            Value::Array(a) => {
                for item in a {
                    self.grid(&format!("{path}/*"), item, in_cell)
                }
            }
            Value::Object(o) => {
                for (key, item) in o {
                    let p = format!("{path}/{}", crate::sound::path_key(key));
                    let group = match key.as_str() {
                        "cells" | "model" | "parameters" | "input" | "output" | "splitter"
                        | "combined_splitter" | "mixer" => {
                            self.grid(&p, item, in_cell || key == "cells");
                            continue;
                        }
                        "expression" | "bypass_expression" | "expression_bypass_info" => {
                            "expression"
                        }
                        "values" | "bypass" => {
                            let Some(states) = item.as_object() else {
                                self.add("other", &p, item);
                                continue;
                            };
                            for (state, v) in states {
                                let area = match state.as_str() {
                                    "scenes" => "scenes",
                                    "shared" if in_cell => "preset",
                                    "shared" => "routing",
                                    _ => "other",
                                };
                                self.add(
                                    area,
                                    &format!("{p}/{}", crate::sound::path_key(state)),
                                    v,
                                );
                            }
                            continue;
                        }
                        "input_port" | "output_port" | "split_points" | "split_bypass"
                        | "mix_bypass" | "sidechain_sink" | "sidechain_source" => "routing",
                        "id" | "name" | "index" | "unit" | "notify" => {
                            if in_cell {
                                "preset"
                            } else {
                                "routing"
                            }
                        }
                        _ => "other",
                    };
                    self.add(group, &p, item);
                }
            }
            Value::Null => {}
            _ => self.add("other", path, v),
        }
    }

    fn quad(&mut self, doc: &Value) -> Result<()> {
        for (key, v) in doc.as_object().context("missing QC representation")? {
            let path = format!("/{}", crate::sound::path_key(key));
            let area = match key.as_str() {
                "rows" => {
                    self.grid(&path, v, false);
                    continue;
                }
                "name"
                | "volume"
                | "pan"
                | "tempo"
                | "tempo_program"
                | "layout_codes"
                | "recompile_codes"
                | "side_chain_follow_exists"
                | "migration_flag"
                | "firmware" => "preset",
                "default_scene" | "scenes" | "scene_tempo" => "scenes",
                "stomps" => "stomps",
                "midi" => "preset_midi",
                _ => "other",
            };
            self.add(area, &path, v);
        }
        Ok(())
    }

    fn pedal(&mut self, path: &str, doc: &Value) -> Result<()> {
        for (key, v) in doc.as_object().context("missing H90 representation")? {
            let p = format!("{path}/{}", crate::sound::path_key(key));
            let area = match key.as_str() {
                "a" | "b" | "algorithm" if v.is_object() => {
                    self.pedal(&p, v)?;
                    continue;
                }
                "assignments" => {
                    for (i, a) in v
                        .as_array()
                        .context("missing H90 controller records")?
                        .iter()
                        .enumerate()
                    {
                        let area = if a["kind"] == "midi_cc" || a["input"].get("midi_cc").is_some()
                        {
                            "midi_assignments"
                        } else {
                            "assignments"
                        };
                        self.add(area, &format!("{p}/{i}"), a);
                    }
                    continue;
                }
                "routing" => "routing",
                "targets" => "assignments",
                "format" | "version" | "settings_sha256" | "firmware" | "name" | "program"
                | "label" | "algorithm" | "code" | "properties" | "product" | "preset_name"
                | "controls" | "auxiliary" | "objects" => "program",
                _ => "other",
            };
            self.add(area, &p, v);
        }
        Ok(())
    }
}

#[test]
fn scene_values_and_midi_controllers_have_unambiguous_paths() {
    let mut fields = Fields::default();
    fields
        .quad(&json!({"rows":[{"cells":[
            {"bypass":{"shared":true}},{"bypass":{"scenes":{"A":false}}}
        ]}]}))
        .unwrap();
    fields
        .pedal(
            "",
            &json!({"a":{"algorithm":{"assignments":[{"kind":"midi_cc"},{"kind":"expression"}]}},
        "b":{"assignments":[{"input":{"midi_cc":8}},{"input":{"local":3}}]}}),
        )
        .unwrap();
    let report = json!(fields);
    assert_eq!(
        report["preset"]["paths"],
        json!(["/rows/*/cells/*/bypass/shared"])
    );
    assert_eq!(
        report["scenes"]["paths"],
        json!(["/rows/*/cells/*/bypass/scenes"])
    );
    assert_eq!(
        report["midi_assignments"]["paths"],
        json!(["/a/algorithm/assignments/0", "/b/assignments/0"])
    );
    assert_eq!(report["assignments"]["values"], 2);
}

#[test]
fn new_top_level_fields_cannot_inherit_an_automatic_management_claim() {
    let mut fields = Fields::default();
    fields
        .quad(&json!({"future_feature":{"nested":true}}))
        .unwrap();
    fields.pedal("", &json!({"future_control":[1,2]})).unwrap();
    let report = json!(fields);
    assert_eq!(report["other"]["classification"], "unknown");
    assert_eq!(report["other"]["values"], 3);
}

pub(super) fn assess(item: &Member, requirements: &[&crate::sound::Requirement]) -> Result<Value> {
    let mut fields = Fields::default();
    let mut inherited = Value::Null;
    let doc = if let Some(grid) = &item.qc {
        let raw = serde_json::to_value(grid)?;
        fields.quad(&raw)?;
        raw
    } else {
        let (raw, kill) = match &item.sound.configuration {
            Configuration::Resolved(c) if c.h90.is_some() => {
                let p = c.h90.as_ref().context("missing H90 program")?;
                (serde_json::to_value(p)?, p.kill_dry_sources())
            }
            Configuration::H90Program(p) => (serde_json::to_value(p)?, p.kill_dry_sources()),
            _ => {
                return Ok(json!({"classification":Class::Unknown,"resolved":false,
                "requirements":requirements,
                "next_check":"Resolve the draft to a complete independent definition."}));
            }
        };
        inherited = json!(kill);
        fields.pedal("", &raw)?;
        raw
    };
    let total = count(&doc);
    ensure!(
        fields.0.values().map(|g| g.values).sum::<usize>() == total,
        "incomplete configuration classification"
    );
    Ok(
        json!({"classification":if fields.0.contains_key("other") || !requirements.is_empty(){Class::Unknown}else{Class::FullyManaged},
        "requirements":requirements,
        "resolved":true,"values":total,"groups":fields,"inherits_global_kill_dry":inherited}),
    )
}
