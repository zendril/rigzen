//! Small, typed changes to a validated standalone definition. A scene map
//! can expand a supported shared value. Extracting one scene is a separate,
//! explicitly named operation that never edits the original source.
use super::*;
use crate::qc::models;

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Changes {
    name: Option<String>,
    pub(crate) extract_scene: Option<char>,
    #[serde(default)]
    scenes: BTreeMap<char, String>,
    #[serde(default)]
    blocks: BTreeMap<String, Block>,
    #[serde(default)]
    lanes: BTreeMap<String, Lane>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Block {
    id: u32,
    #[serde(default)]
    controls: BTreeMap<String, Value>,
    bypass: Option<Value>,
    latch: Option<char>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Lane {
    id: u32,
    controls: BTreeMap<String, Value>,
}

fn lane_address(owner: &str) -> Option<(usize, models::Role)> {
    let (key, part) = owner.split_once('.')?;
    let [b'R', row @ b'1'..=b'4'] = *key.as_bytes() else {
        return None;
    };
    let role = match part {
        "input" => models::Role::Input,
        "output" => models::Role::Output,
        "mixer" => models::Role::Mixer,
        _ => return None,
    };
    Some((usize::from(row - b'1'), role))
}

/// Keep the variation editor and the capability report on the same list.
/// A continuous display domain is insufficient without a writable role,
/// an exact native layout and an unassigned expression record.
pub(super) fn lane_controls(owner: &str, model: &Model) -> BTreeMap<String, Vec<&'static str>> {
    let mut result = BTreeMap::new();
    let Some((_, role)) = lane_address(owner) else {
        return result;
    };
    if model.id != models::lane(role)
        || model.sidechain_sink == Some(true)
        || model.sidechain_source == Some(true)
        || models::fields(model.id).is_none_or(|fields| fields.len() + 1 != model.parameters.len())
    {
        return result;
    }
    for (i, p) in model.parameters.iter().enumerate() {
        if p.index == i
            && p.expression.is_none()
            && models::control(model.id, i)
                .is_some_and(|c| c.build && c.condition.is_none() && c.range().is_some())
        {
            let forms = match p.values {
                States::Shared(_) => vec!["shared", "scenes"],
                States::Scenes(_) => vec!["scenes"],
            };
            result.insert(author::setting_key(model.id, i), forms);
        }
    }
    result
}

// A partial table on a shared control starts with eight copies of the original
// setting. No scene can acquire a different value by omission.
fn revise<T: Clone>(
    current: &mut States<T>,
    update: Value,
    assignable: bool,
    parse: impl Fn(Value) -> Result<T>,
) -> Result<()> {
    if update.is_object() {
        let values: BTreeMap<char, Value> = serde_json::from_value(update)?;
        ensure!(
            !values.is_empty() && values.keys().all(|s| SCENES.contains(s)),
            "use one or more scene letters A through H"
        );
        if let States::Shared(original) = current {
            ensure!(assignable, "unsupported new scene assignment");
            *current = States::Scenes(SCENES.into_iter().map(|s| (s, original.clone())).collect());
        }
        let States::Scenes(table) = current else {
            unreachable!()
        };
        for (scene, value) in values {
            *table.get_mut(&scene).context("missing scene")? = parse(value)?;
        }
    } else {
        let States::Shared(old) = current else {
            anyhow::bail!("a scene-assigned control requires a scene map");
        };
        *old = parse(update)?;
    }
    Ok(())
}

fn revise_controls(
    owner: &str,
    model: &mut Model,
    changes: BTreeMap<String, Value>,
    switches: &BTreeSet<String>,
) -> Result<()> {
    let id = model.id;
    for (key, value) in changes {
        let p = model
            .parameters
            .iter_mut()
            .find(|p| author::setting_key(id, p.index) == key)
            .with_context(|| format!("unknown QC control {owner}.{key}"))?;
        let c = models::control(id, p.index).context("unregistered QC field")?;
        let switch = switches.contains(&format!("{owner}.param[{}]", p.index));
        ensure!(
            p.expression.is_none() && (c.range().is_some() || switch),
            "protected QC field {owner}.{key}"
        );
        let assign =
            c.build && c.condition.is_none() && (c.range().is_some() || c.switch_edit(true));
        revise(&mut p.values, value, assign, |v| {
            parameter_in(id, p.index, &v)?;
            Ok(v)
        })
        .with_context(|| format!("invalid QC control {owner}.{key}"))?;
    }
    Ok(())
}

fn extract_model_scene(model: &mut Model, letter: char) -> Result<()> {
    ensure!(
        model.sidechain_source != Some(true) && model.sidechain_sink != Some(true),
        "cannot extract a scene with sidechain connections"
    );
    for p in &mut model.parameters {
        if let States::Scenes(values) = &p.values {
            ensure!(
                p.expression.is_none(),
                "cannot flatten an expression-bound scene control"
            );
            let selected = values
                .get(&letter)
                .context("missing scene control")?
                .clone();
            // Copy the typed value without passing it through a displayed
            // range. The checked encoder must reproduce the native value.
            p.values = States::Shared(selected);
        }
    }
    Ok(())
}

impl Definition {
    /// A distinct, named source with the chosen sound shared across A-H.
    /// Leave every port, global, dependency and existing assignment intact.
    fn extract_scene(&mut self, letter: char) -> Result<()> {
        let scene = self
            .scenes
            .get(&letter)
            .context("unknown QC scene")?
            .clone();
        ensure!(
            // Preserve the global follow field verbatim. Its presence is
            // independent of the model source and sink flags checked below.
            self.installation_layout_gaps().is_empty(),
            "unsupported QC scene layout"
        );
        ensure!(
            self.midi.general.is_empty()
                && self.midi.general_v2.is_empty()
                && (self.midi.on_load.is_empty()
                    || (self.default_scene == 'A' && install::sole_pc(self).is_some())),
            "cannot extract a scene with unreviewed MIDI"
        );
        ensure!(
            self.scene_tempo.windows(2).all(|v| v[0] == v[1]),
            "scene tempo changes are unresolved"
        );
        extract_model_scene(&mut self.tempo_program, letter)?;
        for row in &mut self.rows {
            for table in [&row.split_bypass, &row.mix_bypass] {
                ensure!(
                    table.windows(2).all(|v| v[0] == v[1]),
                    "scene-dependent split or merge"
                );
            }
            for m in [
                Some(&mut row.input),
                Some(&mut row.output),
                row.splitter.as_mut(),
                row.combined_splitter.as_mut(),
                row.mixer.as_mut(),
            ]
            .into_iter()
            .flatten()
            {
                extract_model_scene(m, letter)?;
            }
            for cell in row.cells.iter_mut().flatten() {
                extract_model_scene(&mut cell.model, letter)?;
                if let States::Scenes(table) = &cell.bypass {
                    ensure!(
                        cell.model.expression_bypass_info.is_empty()
                            && cell.model.bypass_expression.len() <= 1
                            && cell.model.bypass_expression.iter().all(states::unassigned),
                        "cannot flatten an expression-bound scene bypass"
                    );
                    cell.bypass =
                        States::Shared(*table.get(&letter).context("missing bypass scene")?);
                }
            }
        }
        for s in self.scenes.values_mut() {
            s.clone_from(&scene);
        }
        Ok(())
    }

    fn latch(&mut self, r: usize, c: usize, letter: char) -> Result<()> {
        let switch = SCENES
            .iter()
            .position(|s| *s == letter)
            .context("use a footswitch A through H")? as u32;
        ensure!(
            self.midi.general.is_empty() && self.midi.general_v2.is_empty(),
            "cannot separate general MIDI from a stomp"
        );
        let (row, column) = (r as u32, c as u32);
        let s = &mut self.stomps;
        ensure!(
            !s.labels.contains_key(&switch)
                && !s.single_labels.contains_key(&switch)
                && !s.momentary.contains_key(&switch),
            "footswitch already configured"
        );
        let bound = s
            .assignments
            .iter()
            .filter(|a| a.stomp_index == switch || (a.row, a.column) == (row, column))
            .collect::<Vec<_>>();
        match bound.as_slice() {
            [] => s.assignments.push(Stomp {
                row,
                column,
                stomp_index: switch,
                kind: Some(0),
            }),
            [a] if (a.row, a.column, a.stomp_index, a.kind) == (row, column, switch, Some(0)) => {}
            _ => anyhow::bail!("footswitch or cell already in use"),
        }
        // An explicitly requested latch can also fill an omitted mode on
        // the very same single primary assignment. Never infer that mode.
        s.momentary.insert(switch, false);
        Ok(())
    }

    pub(crate) fn vary(&mut self, change: Changes) -> Result<()> {
        self.apply_changes(change, BTreeSet::new())
    }

    /// Resolve exact addresses against this complete source, preserving
    /// every unmentioned field. The variation editor owns all permissions.
    pub(crate) fn adjusted(&self, edits: &[crate::source::Adjustment]) -> Result<Self> {
        let mut ids = BTreeMap::new();
        self.visit_layout(|at, model, _| {
            ids.insert(at, model.id);
        });
        let mut changes = Changes::default();
        for edit in edits {
            let at = &edit.at;
            let control = &edit.control;
            let &id = ids
                .get(at)
                .with_context(|| format!("unknown QC position {at}"))?;
            ensure!(
                !edit.value.is_object() && !edit.value.is_array() && !edit.value.is_null(),
                "supply a single display value and optional scene"
            );
            let field = if lane_address(at).is_some() {
                let lane = changes.lanes.entry(at.clone()).or_insert_with(|| Lane {
                    id,
                    controls: BTreeMap::new(),
                });
                lane.controls.entry(control.clone()).or_default()
            } else {
                let block = changes.blocks.entry(at.clone()).or_insert_with(|| Block {
                    id,
                    controls: BTreeMap::new(),
                    bypass: None,
                    latch: None,
                });
                if control == "bypass" {
                    block.bypass.get_or_insert_default()
                } else {
                    block.controls.entry(control.clone()).or_default()
                }
            };
            if let Some(scene) = edit.scene {
                ensure!(
                    field.is_null()
                        || (field.is_object() && field.get(scene.to_string()).is_none()),
                    "overlapping QC settings for {at}.{control}"
                );
                field[scene.to_string()] = edit.value.clone();
            } else {
                ensure!(
                    field.is_null(),
                    "overlapping QC settings for {at}.{control}"
                );
                *field = edit.value.clone();
            }
        }
        let mut next = self.clone();
        next.vary(changes)?;
        Ok(next)
    }

    // Do not change the editable fields or checksums of complete sources.
    // Only a parsed standalone tone can request these extra shared modes.
    pub(super) fn vary_tone(&mut self, change: Changes) -> Result<()> {
        let mut extra = BTreeSet::new();
        self.visit_layout(|at, m, role| {
            if role.is_some() {
                return;
            }
            for p in &m.parameters {
                if models::control(m.id, p.index).is_some_and(|c| c.tone_gate)
                    && p.expression.is_none()
                    && matches!(p.values, States::Shared(_))
                {
                    extra.insert(format!("{at}.param[{}]", p.index));
                }
            }
        });
        self.apply_changes(change, extra)
    }

    fn apply_changes(&mut self, change: Changes, mut editable: BTreeSet<String>) -> Result<()> {
        ensure!(
            change.name.is_some()
                || !change.scenes.is_empty()
                || !change.blocks.is_empty()
                || !change.lanes.is_empty(),
            "empty QC variation"
        );
        if let Some(letter) = change.extract_scene {
            ensure!(
                change
                    .name
                    .as_ref()
                    .is_some_and(|n| n.trim() != self.name.trim())
                    && change.scenes.is_empty()
                    && change.blocks.is_empty()
                    && change.lanes.is_empty(),
                "scene extraction requires a new QC name and no other edits"
            );
            self.extract_scene(letter)?;
        }
        if let Some(name) = change.name {
            ensure!(
                !name.trim().is_empty() && name.len() <= 32 && !name.chars().any(char::is_control),
                "invalid QC name"
            );
            self.name = name;
        }
        for (scene, label) in change.scenes {
            ensure!(
                label.len() <= 32 && !label.chars().any(char::is_control),
                "invalid QC scene label"
            );
            self.scenes
                .get_mut(&scene)
                .context("unknown QC scene")?
                .label = label;
        }
        self.visit_states(|k, _, _, _, _| {
            editable.insert(k.to_owned());
            Ok(())
        })?;
        for (owner, lane) in change.lanes {
            let (r, role) =
                lane_address(&owner).with_context(|| format!("invalid QC lane address {owner}"))?;
            let row = &mut self.rows[r];
            let model = match role {
                models::Role::Input => &mut row.input,
                models::Role::Output => &mut row.output,
                models::Role::Mixer => row.mixer.as_mut().context("missing QC lane mixer")?,
                _ => anyhow::bail!("unsupported QC lane role"),
            };
            ensure!(
                lane.id == model.id && !lane.controls.is_empty(),
                "expected matching model and controls at {owner}"
            );
            let keys = lane_controls(&owner, model);
            for key in lane.controls.keys() {
                ensure!(
                    keys.contains_key(key),
                    "unknown or protected QC lane control {owner}.{key}"
                );
            }
            revise_controls(&owner, model, lane.controls, &BTreeSet::new())?;
        }
        for (owner, block) in change.blocks {
            ensure!(
                !block.controls.is_empty() || block.bypass.is_some() || block.latch.is_some(),
                "empty QC block variation"
            );
            let (r, c) = grid_address(&owner)?;
            let cell = self.rows[r].cells[c]
                .as_mut()
                .with_context(|| format!("empty QC cell {owner}"))?;
            let id = cell.model.id;
            ensure!(
                id == block.id
                    && models::model(id).is_some_and(|m| m.role == models::Role::Cell)
                    && models::fields(id)
                        .is_some_and(|fields| cell.model.parameters.len() == fields.len() + 1),
                "QC model or layout changed at {owner}"
            );
            revise_controls(&owner, &mut cell.model, block.controls, &editable)?;
            if let Some(v) = block.bypass {
                ensure!(
                    editable.contains(&format!("{owner}.bypass")),
                    "protected QC bypass {owner}"
                );
                revise(&mut cell.bypass, v, models::bypass(id).is_some(), |v| {
                    v.as_bool().context("expected a bypass boolean")
                })?;
            }
            if let Some(letter) = block.latch {
                ensure!(
                    cell.model.expression_bypass_info.is_empty()
                        && cell.model.bypass_expression.len() <= 1
                        && cell
                            .model
                            .bypass_expression
                            .iter()
                            .all(super::states::unassigned),
                    "expression assigned to bypass"
                );
                self.latch(r, c, letter)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_scene_preserves_every_selected_native_value_and_unrelated_field() -> Result<()> {
        use prost::Message;
        let original = example_preset()?;
        let mut preset = preset::Preset::decode(original.encode()?.as_slice())?;
        preset.side_chain_follow_exists = Some(true);
        let lane = &mut preset.chains[2].output_control[0].params[0];
        lane.scene_mode = true;
        for (i, value) in lane.param_values.iter_mut().enumerate() {
            *value = serde_json::from_value(json!({"float_value":i as f32 / 8.0}))?;
        }
        let source = Definition::read(&preset.encode_to_vec())?;
        let before = source.encode()?;
        for (i, letter) in SCENES.into_iter().enumerate() {
            let mut expected = preset::Preset::decode(before.as_slice())?;
            expected.name = "Single sound".into();
            let label = expected.scene_labels[i].clone();
            let color = expected.scene_colors[i];
            expected.scene_labels.fill(label);
            expected.scene_colors.fill(color);
            let bypass = &mut expected.bypass[0].columns[1];
            bypass.scene_mode = Some(false);
            bypass.scenes = flags(&[bypass.scenes[i].bypass; 8]);
            for (row, column, index) in [(2, 2, 1), (3, 3, 1), (2, 7, 0), (2, 8, 0)] {
                let chain = &mut expected.chains[row];
                let model = if column == 8 {
                    &mut chain.output_control[0]
                } else {
                    &mut chain.models[column]
                };
                let p = &mut model.params[index];
                let value = p.param_values[i].clone();
                p.scene_mode = false;
                p.param_values.fill(value);
            }
            let mut actual = source.clone();
            actual.vary(serde_json::from_value(
                json!({"name":"Single sound", "extract_scene":letter}),
            )?)?;
            assert_eq!(actual.encode()?, expected.encode_to_vec(), "scene {letter}");
        }
        assert_eq!(source.encode()?, before);
        Ok(())
    }

    #[test]
    fn lane_protections_are_shared_by_authoring_and_discovery() -> Result<()> {
        let original = example_preset()?;
        let name = "VOLUME (dB)";
        let owner = "R3.output";
        let volume = |m: &Model| lane_controls(owner, m).contains_key(name);
        assert!(volume(&original.rows[2].output));
        for kind in [
            "expression",
            "sidechain_source",
            "sidechain_sink",
            "role",
            "layout",
            "index",
        ] {
            let mut changed = original.clone();
            let lane = &mut changed.rows[2].output;
            match kind {
                "expression" => {
                    let mut assigned = plain_expression();
                    assigned.expression = Some(1);
                    lane.parameters[0].expression = Some(assigned);
                }
                "sidechain_source" => lane.sidechain_source = Some(true),
                "sidechain_sink" => lane.sidechain_sink = Some(true),
                "role" => lane.id = models::lane(models::Role::Input),
                "layout" => {
                    lane.parameters.pop();
                }
                "index" => lane.parameters[0].index = 1,
                _ => unreachable!(),
            }
            assert!(!volume(lane), "{kind}");
            let request = json!({"lanes":{(owner):{"id":lane.id,"controls":{(name):-5.0}}}});
            assert!(
                changed.vary(serde_json::from_value(request)?).is_err(),
                "{kind}"
            );
        }
        Ok(())
    }

    #[test]
    fn extract_scene_fails_closed_on_ambiguous_or_unresolved_state() -> Result<()> {
        let original = example_preset()?;
        for changes in [
            json!({"extract_scene":"A"}),
            json!({"name":original.name, "extract_scene":"A"}),
            json!({"name":"Copy", "extract_scene":"A", "scenes":{"C":"Conflict"}}),
            json!({"name":"Copy", "extract_scene":"B", "blocks":{"R1C2":{"id":46,"bypass":{"B":true}}}}),
            json!({"name":"Copy", "extract_scene":"B", "lanes":{"R3.output":{"id":23000,"controls":{"VOLUME (dB)":-5.0}}}}),
            json!({"name":"Copy", "extract_scene":"X"}),
        ] {
            assert!(
                original
                    .clone()
                    .vary(serde_json::from_value(changes)?)
                    .is_err()
            );
        }
        for kind in [
            "tempo",
            "mixer",
            "sidechain",
            "layout",
            "midi",
            "control",
            "bypass",
        ] {
            let mut changed = original.clone();
            let mut assigned = plain_expression();
            assigned.expression = Some(1);
            match kind {
                "tempo" => changed.scene_tempo[1] += 1,
                "mixer" => changed.rows[2].mix_bypass[0] = true,
                "sidechain" => changed.rows[0].input.sidechain_source = Some(true),
                "layout" => {
                    changed.rows[2].output.parameters.pop();
                }
                "midi" => {
                    changed.midi.general.insert(0, changed.midi.on_load[&0]);
                }
                "control" => {
                    changed.rows[2].cells[2].as_mut().unwrap().model.parameters[1].expression =
                        Some(assigned)
                }
                "bypass" => {
                    changed.rows[0].cells[1]
                        .as_mut()
                        .unwrap()
                        .model
                        .bypass_expression = vec![assigned]
                }
                _ => unreachable!(),
            }
            assert!(changed.extract_scene('A').is_err(), "{kind}");
        }
        Ok(())
    }

    #[test]
    fn explicit_latch_only_fills_an_unassigned_or_matching_unambiguous_primary() -> Result<()> {
        let mut d = example_preset()?;
        let original = d.encode()?;
        assert!(d.latch(0, 1, 'C').is_err());
        assert!(d.latch(0, 1, 'B').is_err());
        assert!(d.latch(2, 2, 'C').is_err());
        assert_eq!(d.encode()?, original);
        d.stomps.labels.clear();
        d.stomps.momentary.clear();
        let missing = d.encode()?;
        let mut grouped = d.clone();
        grouped.stomps.assignments.push(Stomp {
            row: 2,
            column: 2,
            stomp_index: 2,
            kind: Some(1),
        });
        assert!(grouped.latch(0, 1, 'C').is_err());
        d.latch(0, 1, 'C')?;
        let reread = Definition::read(&d.encode()?)?;
        assert_eq!(reread.stomps.assignments.len(), 1);
        assert_eq!(reread.stomps.momentary.get(&2), Some(&false));
        d.latch(2, 2, 'H')?;
        let mut reread = Definition::read(&d.encode()?)?;
        assert_eq!(reread.stomps.assignments.len(), 2);
        assert_eq!(reread.stomps.momentary.remove(&7), Some(false));
        reread.stomps.assignments.pop();
        reread.stomps.momentary.clear();
        assert_eq!(reread.encode()?, missing);
        Ok(())
    }
}
