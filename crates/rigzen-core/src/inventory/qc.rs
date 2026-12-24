use super::*;

#[cfg(test)]
mod tests;

fn includes(proofs: &Value, op: &str) -> bool {
    proofs
        .as_array()
        .is_some_and(|list| list.iter().any(|value| value == op))
}

fn keys<'a>(scope: &'a Value, lists: &[&str]) -> BTreeSet<&'a str> {
    lists
        .iter()
        .flat_map(|&name| scope[name].as_array().into_iter().flatten())
        .filter_map(Value::as_str)
        .collect()
}

fn insertion_hold(candidate: bool, history: &Value) -> Option<&'static str> {
    if !candidate || history == &json!([false]) {
        None
    } else if history
        .as_array()
        .is_some_and(|rows| rows.contains(&Value::Bool(true)))
    {
        Some("review_bypassed_insertion")
    } else {
        Some("check_insertion_first")
    }
}

fn access(enabled: bool, eligible: bool) -> State {
    match (enabled, eligible) {
        (true, true) => Supported,
        (true, false) => Blocked,
        _ => Unsupported,
    }
}

// Join by physical index first. A label or category alone cannot identify a control.
struct Cell<'a> {
    id: u32,
    model: &'a str,
    detail: &'a Value,
    live: BTreeSet<&'a str>,
    scenes: BTreeSet<&'a str>,
    mic: BTreeSet<&'a str>,
    eligible: bool,
    sidechain: Option<usize>,
}

impl Cell<'_> {
    // Dependencies remain separate operations, even when the underlying
    // selector has a label in the flat list of device parameters.
    fn grouped(&self, index: usize) -> Option<&str> {
        self.detail["controls"].as_array()?.iter().find_map(|f| {
            let members = f["working_edit_blocked"]["observed_indices"].as_array()?;
            (f["index"] == index || members.iter().any(|i| *i == index))
                .then(|| f["key"].as_str())
                .flatten()
        })
    }

    fn groups(&self, rows: &mut Vec<Row>) -> Result<()> {
        let coupled = &self.detail["coupled_settings"];
        for group in coupled["groups"].as_array().into_iter().flatten() {
            let key = group["selector"]
                .as_str()
                .context("missing QC group name")?;
            let trial = &coupled["isolated_trials"][key];
            let working = trial["working_group"] == true;
            rows.push(Row::new(
                format!("qc/{}/group/{key}", self.id),
                "qc_group",
                self.model,
                key,
                Stages {
                    understand: Supported,
                    author: Supported,
                    live: if self.eligible && working {
                        Partial
                    } else {
                        Blocked
                    },
                    scene: Unsupported,
                    reverse: if working { Supported } else { Unverified },
                    ..Stages::default()
                },
                if working {
                    "exact_group_only"
                } else {
                    "requires_group_trial"
                },
                json!({"activation":group["observed"],"reset":group["insertion"],
                    "group_evidence":trial,"requires_complete_group":true}),
            ));
        }
        let route = &self.detail["sidechain"];
        if route.is_object() {
            let draft = route["offline_authoring"] == true;
            let live = route["connected_edit"] == true;
            rows.push(Row::new(
                format!("qc/{}/sidechain", self.id),
                "qc_sidechain",
                self.model,
                "Sidechain",
                Stages {
                    understand: if draft { Partial } else { Unverified },
                    author: access(draft, true),
                    live: if live && self.eligible {
                        Partial
                    } else if draft {
                        Blocked
                    } else {
                        Unsupported
                    },
                    scene: Unsupported,
                    ..Stages::default()
                },
                if live {
                    "requires_dynamic_source_and_flags"
                } else if draft {
                    "sidechain_draft_only"
                } else {
                    "unknown_source_layout"
                },
                json!({"scope":route["connected_scope"],"requires":route["requires"],
                    "declared_sources":route["declared_sources"],"qualification":route["qualification"]}),
            ));
        }
        Ok(())
    }

    fn parameter(&self, index: usize, raw: &Value, field: &Value) -> Row {
        let key = field["key"].as_str().unwrap_or_default();
        let label = raw["label"].as_str().unwrap_or_default();
        let live = self.live.contains(key);
        let mic = self.mic.contains(key);
        let pair = mic
            && (field["selector"]["declared_pair_only"] == true
                || field["selector"]["measured_pair_only"] == true);
        let scenes = self.scenes.contains(key);
        let proof = &self.detail["isolated_test"];
        let measured = proof["settings"]
            .get(key)
            .is_some_and(|p| p["index"] == index);
        let blocked =
            field["working_edit_blocked"].is_object() || raw["working_edit_blocked"].is_object();
        let shared = field["shared"] == true;
        let draft = shared || field["scenes"] == true || live || mic;
        let grouped = self.grouped(index);
        let dependency = self.sidechain == Some(index);
        let conditional = ["requires", "requires_all", "requires_one_of"]
            .iter()
            .any(|&k| !field[k].is_null());
        let reason = if dependency {
            "see_sidechain"
        } else if !blocked && grouped.is_some() {
            "complete_group_only"
        } else if blocked {
            "changes_other_settings"
        } else if pair {
            "measured_microphone_pair"
        } else if mic {
            "factory_selector"
        } else if (live || scenes) && !self.eligible {
            "session_prerequisite"
        } else if conditional && (live || scenes) {
            "requires_prerequisite_settings"
        } else if scenes && live {
            "shared_and_scenes"
        } else if live {
            "shared_only"
        } else if let Some(reason) = field["draft_only"].as_str() {
            reason
        } else if draft {
            "outside_session_keys"
        } else {
            raw["status"].as_str().unwrap_or("declaration_only")
        };
        let stages = Stages {
            understand: if field["domain"].is_object() || live || mic {
                Supported
            } else {
                Unverified
            },
            author: if draft {
                Supported
            } else if grouped.is_some()
                || (dependency && self.detail["sidechain"]["offline_authoring"] == true)
            {
                Partial
            } else {
                Unsupported
            },
            live: if blocked || grouped.is_some() || dependency {
                Blocked
            } else {
                access(live || mic, self.eligible)
            },
            scene: if blocked || grouped.is_some() || dependency {
                Blocked
            } else {
                access(scenes, self.eligible)
            },
            reverse: if measured || mic {
                Supported
            } else {
                Unverified
            },
            ..Stages::default()
        };
        let mut row = Row::new(
            format!("qc/{}/parameter/{index}", self.id),
            "qc_parameter",
            self.model,
            if key.is_empty() { label } else { key },
            stages,
            reason,
            json!({"index":index,"key":field["key"],"label":label,
                "type":raw["type"],"domain":field["domain"]["kind"],
                "unit":field["domain"]["unit"],"min":field["domain"]["min"],"max":field["domain"]["max"],
                "insertion_default_observed":proof["insertion_defaults"].get(key).is_some() || mic ||
                    (measured && proof["settings"][key]["insertion_normalized"].is_number()),
                "measured_values_only":pair || (field["hidden"]==true && field["shared_write_observed"]==true),
                "audio_verified":field["audio_verified"],
                "default_matches":proof["insertion_defaults"][key]["matches_declaration"],
                "working_trial":measured,"factory_menu_trial":mic && !pair,"factory_pair_trial":pair,
                "session_key":live,"scene_key":scenes,
                "requires":field["requires"],"requires_all":field["requires_all"],
                "requires_one_of":field["requires_one_of"],"group":grouped,"sidechain":dependency,
                "choices":field["domain"]["choices"],"selector_choices":field["selector"]["choices"]}),
        );
        // The shared menu is still complete. A separately measured scene
        // pair must never be presented as evidence for its other positions.
        if scenes && field["scene_choices"].is_array() {
            row.evidence["scene_choices"] = field["scene_choices"].clone();
            row.evidence["scene_measured_values_only"] = true.into();
        }
        row
    }
}

impl Builder {
    // A serial proof never establishes a split. These rows describe eligibility
    // for a new preview, independent of the actual blocks and assigned paths.
    // These operations have different prerequisites from a same-path move.
    // Consume the catalog's combined permissions, never a raw trial count.
    fn structures(&mut self, models: &Value) {
        let routes = &models["routing"];
        let parallel = routes["parallel"] == true;
        let serial_remove = includes(&models["verified_structural_operations"], "remove");
        let split = &models["verified_parallel_structural_operations"];
        let stereo = routes["stereo"]["same_unit_trial_loaded"] == true;
        for (operation, layout, declared, ready, basis) in [
            (
                "transfer",
                "Parallel",
                parallel,
                includes(split, "transfer"),
                "parallel_transfer",
            ),
            (
                "collapse",
                "Parallel",
                parallel,
                includes(split, "collapse"),
                "parallel_collapse",
            ),
            (
                "unlink",
                "Linked serial",
                routes["linked_serial"] == true,
                serial_remove,
                "serial_remove",
            ),
            (
                "stereo",
                "Mirrored split",
                parallel && routes["stereo"].is_object(),
                stereo,
                "mirrored_reversal",
            ),
        ] {
            let qualified = declared && ready;
            self.rows.push(Row::new(
                format!("qc/structure/{operation}"),
                "qc_structure", layout, operation,
                Stages {
                    understand: Supported,
                    author: access(declared, true),
                    live: if qualified { Partial } else if declared { Blocked } else { Unsupported },
                    scene: NotApplicable,
                    reverse: if qualified && operation != "unlink" { Partial } else { Unverified },
                    ..Stages::default()
                },
                if qualified { "requires_fresh_route_checks" } else if declared { "missing_operation_trial" } else { "missing_route_declarations" },
                json!({"layout_declared":declared,"prerequisite":basis,"prerequisite_met":qualified,
                    "requires_routing_permission":true, "requires_structure_permission":operation!="stereo"}),
            ));
        }
    }

    fn chains(&mut self, models: &Value) -> Result<()> {
        self.structures(models);
        let routes = models["routing"]
            .as_object()
            .context("missing QC layouts")?;
        for (name, available) in routes.iter().filter(|(_, v)| v.is_boolean()) {
            let split = name.contains("parallel");
            let proofs = &models[if split {
                "verified_parallel_structural_operations"
            } else {
                "verified_structural_operations"
            }];
            for op in ["move", "replace", "remove"] {
                let tested = includes(proofs, op);
                let layout = available == true;
                let reason = if !layout {
                    "missing_route_declarations"
                } else if !tested {
                    if split {
                        "requires_serial_and_parallel_trials"
                    } else {
                        "requires_serial_trial"
                    }
                } else {
                    "requires_fresh_route_checks"
                };
                self.rows.push(Row::new(
                    format!("qc/chain/{name}/{op}"),
                    "qc_chain",
                    name,
                    op,
                    Stages {
                        understand: Supported,
                        author: access(layout, true),
                        live: access(layout, tested),
                        scene: NotApplicable,
                        reverse: if tested { Partial } else { Unverified },
                        ..Stages::default()
                    },
                    reason,
                    json!({"isolated_operation_trial":tested,"split":split,"same_path_only":true,
                        "requires_unassigned_block":true,"layout_declared":layout}),
                ));
            }
        }
        Ok(())
    }

    pub(super) fn catalog(&mut self, book: &Catalog) -> Result<()> {
        self.chains(&book.tone_models(None)?)?;
        let summary = book.summary();
        self.scopes.insert(
            "qc".into(),
            profile::hash(&(
                &summary["sha256"],
                book.inventory_scope()?,
                book.trial_reviews(),
            ))?,
        );
        self.direct.bind(book)?;
        let mut cells = 0;
        let mut live = 0;
        let mut scenes = 0;
        let mut shared_only = 0;
        let mut extra = 0;
        for id in book.inventory_ids() {
            let info = book.query(Some(id), None, None)?;
            let raw = &info["model"];
            let scope = &raw["offline_authoring"];
            let supported = scope["scope"] != "excluded";
            let detail = if supported {
                book.tone_models(Some(id))?["models"][0].take()
            } else {
                Value::Null
            };
            let model = raw["name"].as_str().context("missing QC model name")?;
            let role = detail["role"].as_str().unwrap_or("excluded");
            let cell = role == "cell";
            let session = &detail["catalog_session"];
            let proof = &detail["isolated_test"];
            let eligible = session["eligible"] == true;
            let reason = if !supported {
                scope["reason"].as_str().unwrap_or("excluded")
            } else if !cell {
                role
            } else if eligible {
                "session_eligible"
            } else if session["requires_library"] == true {
                "requires_library"
            } else if session["requires_model_trial"] == true {
                "requires_model_trial"
            } else {
                "session_prerequisite"
            };
            self.rows.push(Row::new(format!("qc/{id}"), if cell {"qc_block"} else {"qc_other"}, model, role, Stages {
                understand: if supported { Supported } else { Unverified },
                author: access(supported,true),
                live: if cell { access(true,eligible) } else if supported {Partial} else {Unsupported},
                scene: if cell {access(session["scenes"] == true,eligible)} else {NotApplicable},
                ..Stages::default()
            }, reason, json!({"id":id,"profile":scope["scope"],"inserted":proof["inserted"] == true,
                "parameter_count":raw["parameter_count"],"default_differences":proof["default_disagreements"],
                "plugins_required":raw["has_plugin_dependency"],"assets_required":scope["required_assets"]})));
            let params = raw["controls"].as_array();
            if !cell {
                for (i, param) in params.into_iter().flatten().enumerate() {
                    self.rows.push(Row::new(
                        format!("qc/{id}/declaration/{i}"),
                        "qc_other_parameter",
                        model,
                        param["label"].as_str().unwrap_or_default(),
                        Stages {
                            author: if supported { Unverified } else { Unsupported },
                            live: if supported { Unverified } else { Unsupported },
                            ..Stages::default()
                        },
                        reason,
                        json!({"type":param["type"],"index":i}),
                    ));
                }
                continue;
            }
            cells += 1;
            let by_index: BTreeMap<usize, _> = detail["controls"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|f| Some((f["index"].as_u64()? as usize, f)))
                .collect();
            let c = Cell {
                id,
                model,
                detail: &detail,
                sidechain: raw["metadata"]["sidechain"]
                    .as_str()
                    .and_then(|i| i.parse().ok()),
                eligible,
                live: keys(session, &["numeric_keys", "extended_keys"]),
                scenes: keys(
                    session,
                    &[
                        "scene_numeric_keys",
                        "scene_switch_keys",
                        "scene_choice_keys",
                        "scene_dependent_keys",
                    ],
                ),
                mic: keys(session, &["mic_keys"]),
            };
            let mut discovered = BTreeSet::new();
            for (i, param) in params.into_iter().flatten().enumerate() {
                ensure!(param["index"] == i, "QC parameter out of order");
                let field = by_index.get(&i).copied().unwrap_or(&Value::Null);
                if let Some(key) = field["key"].as_str() {
                    ensure!(discovered.insert(key), "duplicate QC control key for {id}");
                }
                let mut row = c.parameter(i, param, field);
                if book.factory_selector(id, i) {
                    row.evidence["factory_selector"] = true.into();
                }
                if crate::qc::models::fields(id).is_some_and(|layout| {
                    raw["parameter_count"] == layout.len()
                        && params.is_some_and(|p| p.len() == layout.len())
                }) {
                    self.direct.observe(book, &row, id, i);
                }
                self.rows.push(row);
            }
            ensure!(
                c.live.is_subset(&discovered)
                    && c.scenes.is_subset(&discovered)
                    && c.mic.is_subset(&discovered),
                "unmatched QC session keys on model {id}"
            );
            live += c.live.len();
            scenes += c.scenes.len();
            shared_only += c.live.difference(&c.scenes).count();
            extra += discovered
                .difference(&c.live)
                .filter(|k| !c.scenes.contains(**k))
                .count();
            c.groups(&mut self.rows)?;
            self.bypass(book, &c);
        }
        self.qc = Some(
            json!({"firmware":summary["firmware"],"origin":summary["firmware_source"],
            "entries":book.inventory_ids().count(),"blocks":cells,"session_keys":live,"scene_keys":scenes,
            "shared_only":shared_only,"other_named_keys":extra,"trials":summary["isolated_tests"]}),
        );
        Ok(())
    }

    fn bypass(&mut self, book: &Catalog, c: &Cell<'_>) {
        let session = &c.detail["catalog_session"];
        let live = session["shared_bypass"] == true;
        let scenes = session["scene_bypass"] == true;
        let observed = c.detail["isolated_test"]["shared_bypass_verified"] == true;
        let trial = book.ordinary_bypass_trial(c.id);
        let ordinary = trial.is_ok();
        let history = &c.detail["isolated_test"]["inserted_bypass_states"];
        let candidate = ordinary
            && (!live || (!scenes && observed && trial.is_ok_and(|t| t.bypass_index().is_ok())));
        let reason = if candidate && !c.eligible {
            "session_prerequisite"
        } else if let Some(hold) = insertion_hold(candidate, history) {
            hold
        } else if !live && ordinary {
            self.shared.push(c.id);
            "shared_trial_available"
        } else if !live {
            "outside_ordinary_trial"
        } else if !c.eligible {
            "session_prerequisite"
        } else if scenes {
            "shared_and_scenes"
        } else if candidate {
            self.scenes.push(c.id);
            "scene_trial_available"
        } else {
            "shared_only"
        };
        self.rows.push(Row::new(
            format!("qc/{}/bypass", c.id),
            "qc_bypass",
            c.model,
            "Bypass",
            Stages {
                understand: Supported,
                author: access(c.detail["bypass"]["shared"] == true, true),
                live: access(live, c.eligible),
                scene: access(scenes, c.eligible),
                reverse: if observed { Supported } else { Unverified },
                ..Stages::default()
            },
            reason,
            json!({"shared_trial":observed,"ordinary_model":ordinary,"scene_trial":c.detail["isolated_test"]["scene_bypass_verified"] == true,"inserted_bypass_states":history}),
        ));
    }
}
