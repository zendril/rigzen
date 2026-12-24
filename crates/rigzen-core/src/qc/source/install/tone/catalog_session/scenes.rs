//! Resolve A-H assignments through the registry or matching model trials.
//! The catalog normalizer and registered scales must agree where both apply.
use super::*;
use crate::qc::{
    edit::{fields, messages},
    models,
};
use std::collections::BTreeSet;

pub(super) struct Assignment {
    pub column: Slot,
    // None is the registered or independently verified bypass address.
    pub control: Option<String>,
    pub values: BTreeMap<char, Raw>,
}

impl Assignment {
    pub fn bind(
        draft: &Draft,
        catalog: &Catalog,
        column: Slot,
        scope: &SessionControls,
    ) -> Result<Vec<Self>> {
        let block = &draft.doc.blocks[&binding::at(column)];
        let id = block.id;
        let mut tables = vec![];
        if let Some(map) = block.bypass.as_ref().and_then(Value::as_object) {
            ensure!(
                scope.bypass && catalog.scene_bypass_index(id).is_some(),
                "unverified bypass scene assignment on model {id}"
            );
            let mut values = BTreeMap::new();
            for (scene, value) in map {
                values.insert(
                    scene.parse()?,
                    Raw::Bypass(value.as_bool().context("expected scene bypass flag")?),
                );
            }
            tables.push(Self {
                column,
                control: None,
                values,
            });
        }
        let mut controls = BTreeMap::new();
        let mut scenes = BTreeMap::<char, BTreeMap<String, Value>>::new();
        for (name, value) in &block.controls {
            // The microphone binder separately validates the exact shared
            // key and its channel. A factory choice is never a scene table.
            if catalog_mic::selector(id, name).is_some() {
                continue;
            }
            let Some(map) = value.as_object() else {
                continue;
            };
            let scale = scope
                .numeric
                .get(name)
                .with_context(|| format!("unverified scene control {id} {name}"))?;
            if let Some(children) = scope.preserved_children(name) {
                ensure!(
                    (scale.scene_switch(id) || scale.scene_choice())
                        && !scope
                            .numeric
                            .iter()
                            .any(|(key, field)| children.contains_key(&field.index)
                                && block.controls.contains_key(key)),
                    "scene {name} keeps every dependent setting shared and unchanged"
                );
            } else if name == "SYNC"
                && models::model(id).is_none()
                && scope
                    .numeric
                    .values()
                    .any(|field| field.modes().any(|(key, _, _)| key == "SYNC"))
            {
                let children = scope
                    .sync_children
                    .as_ref()
                    .context("missing independent QC SYNC reversal")?;
                ensure!(
                    scale.scene_switch(id)
                        && children
                            .iter()
                            .all(|child| !block.controls.contains_key(child)),
                    "scene SYNC keeps both shared settings at their measured values"
                );
            }
            // Measured menus may have additional declared labels. Bind them
            // through the same two-endpoint validator as hidden numbers.
            if !scale.measured_scene_pair() && (scale.scene_switch(id) || scale.scene_choice()) {
                let mut values = BTreeMap::new();
                for (scene, value) in map {
                    let position = scale.scene_switch_value(id, value)?;
                    values.insert(scene.parse()?, Raw::Number(position.to_bits()));
                }
                controls.insert(name, values);
                continue;
            }
            if scale.modes().next().is_some() {
                ensure!(
                    scale.scene_dependent(scope)
                        && scale
                            .modes()
                            .all(|(mode, _, required)| block.controls.get(mode)
                                == Some(&scope.numeric[mode].value(required))),
                    "unverified QC scene dependent or changed shared parent {id} {name}"
                );
            } else {
                ensure!(
                    models::control(id, scale.index)
                        .is_some_and(|c| c.build && c.condition.is_none() && c.range().is_some())
                        || (scale.verified_edit && catalog.scene_trial(id, scale.index)),
                    "unsupported scene control {id} {name}"
                );
            }
            controls.insert(name, BTreeMap::new());
            for (scene, v) in map {
                scenes
                    .entry(scene.parse()?)
                    .or_default()
                    .insert(name.clone(), v.clone());
            }
        }
        // Normalize all overrides on the model together. Each scene
        // requires at most one catalog layout and registry comparison.
        for (scene, values) in scenes {
            let requested = if values.keys().any(|key| {
                scope.numeric[key].modes().next().is_some()
                    || scope.numeric[key].measured_scene_pair()
                    || scope.numeric[key].scene_mic_level(id)
            }) {
                let mut all = catalog.trial(id)?;
                catalog.bind_session_values(&mut all, scope, &values)?;
                all.probes.retain(|p| values.contains_key(&p.key));
                ensure!(
                    all.probes.len() == values.len(),
                    "unbound dependent QC scene setting"
                );
                all
            } else {
                catalog.requested_trial(id, &values, None)?
            };
            for p in requested.probes {
                ensure!(
                    scope.numeric[&p.key].index == p.index,
                    "QC scene control index changed"
                );
                controls
                    .get_mut(&p.key)
                    .context("unexpected QC scene control")?
                    .insert(scene, Raw::Number(p.target.to_bits()));
            }
        }
        tables.extend(controls.into_iter().map(|(name, values)| Self {
            column,
            control: Some(name.clone()),
            values,
        }));
        Ok(tables)
    }

    pub fn key(&self, scene: Option<char>) -> Addressed {
        (
            self.column,
            match &self.control {
                None => Key::Bypass(scene),
                Some(name) => Key::Numeric(name.clone(), scene),
            },
        )
    }

    pub fn expand(&self, settings: &mut Settings) {
        // Native assignment starts with the currently shared value in all
        // eight slots. An inherited override still refers to insertion time.
        if let Some(value) = settings.remove(&self.key(None)) {
            for scene in SCENES {
                settings.insert(self.key(Some(scene)), value.clone());
            }
        }
    }

    /// Prior to the first assignment, a verified activation may move a
    /// parent from its exact measured default. Later revisions keep every
    /// required parent shared and fixed, including zero-write revisions.
    pub(super) fn activate(
        &self,
        bound: &Binding,
        defaults: &Settings,
        old: &Settings,
        actual: &Settings,
        requested: &Settings,
    ) -> Result<bool> {
        let Some(name) = self.control.as_ref().filter(|_| !self.column.is_mixer()) else {
            return Ok(false);
        };
        let scope = &bound.controls[&self.column];
        let scale = &scope.numeric[name];
        let mut activate = false;
        if let Some(children) = scope.preserved_children(name) {
            for (key, child) in &scope.numeric {
                if let Some(&bits) = children.get(&child.index) {
                    let address = (self.column, Key::Numeric(key.clone(), None));
                    ensure!(
                        [old, actual, requested, defaults]
                            .iter()
                            .all(|s| s.get(&address) == Some(&Raw::Number(bits))),
                        "restore shared {key} before using scene {name}"
                    );
                }
            }
            if let Some(prior) = old.get(&self.key(None)) {
                let expected = Raw::Number(scale.declared.to_bits());
                ensure!(
                    *prior == expected && actual.get(&self.key(None)) == Some(&expected),
                    "restore the shared {name} value before assigning scenes"
                );
            }
        }
        if name == "SYNC"
            && let Some(children) = &scope.sync_children
        {
            // Never convert a changed shared mode into an assignment or
            // silently discard an earlier time, rate or note override.
            for key in children {
                let address = (self.column, Key::Numeric(key.clone(), None));
                let value = scope.numeric[key]
                    .observed
                    .context("unmeasured QC SYNC setting")?;
                ensure!(
                    [old, actual, requested, defaults]
                        .iter()
                        .all(|s| s.get(&address) == Some(&Raw::Number(value.to_bits()))),
                    "restore shared {key} before using scene {name}"
                );
            }
            let shared = self.key(None);
            if let Some(prior) = old.get(&shared) {
                let expected = Raw::Number(scale.declared.to_bits());
                ensure!(
                    *prior == expected && actual.get(&shared) == Some(&expected),
                    "restore the measured shared SYNC value before assigning scenes"
                );
            }
        }
        for (mode, initial, active) in scale.modes() {
            let key = (self.column, Key::Numeric(mode.to_owned(), None));
            let required = Raw::Number(active.to_bits());
            ensure!(
                scale.scene_dependent(scope)
                    && requested.get(&key) == Some(&required)
                    && defaults.get(&key) == Some(&Raw::Number(initial.to_bits()))
                    && old.get(&key) == actual.get(&key),
                "QC scene assignment needs unchanged shared parent {mode}"
            );
            if actual.get(&key) != Some(&required) {
                ensure!(
                    old.contains_key(&self.key(None)) && defaults.get(&key) == actual.get(&key),
                    "QC scene control {name} needs unchanged shared parent {mode} at {}",
                    binding::at(self.column)
                );
                activate = true;
            }
        }
        Ok(activate)
    }

    pub(super) fn fixed_parent(&self, bound: &Binding, state: &Settings) -> Result<()> {
        if !self.column.is_mixer()
            && let Some(name) = &self.control
        {
            for (mode, _, active) in bound.controls[&self.column].numeric[name].modes() {
                let key = (self.column, Key::Numeric(mode.to_owned(), None));
                ensure!(
                    state.get(&key) == Some(&Raw::Number(active.to_bits())),
                    "QC scene control {name} needs unchanged shared parent {mode} at {}",
                    binding::at(self.column)
                );
            }
        }
        Ok(())
    }

    pub fn read(&self, bound: &Binding, data: &[u8], settings: &mut Settings) -> Result<()> {
        self.fixed_parent(bound, settings)?;
        let c = self.column;
        if c.is_mixer() {
            let index = lanes::index(
                self.control
                    .as_deref()
                    .context("expected a QC mixer control")?,
            )?;
            let table = compare::mixer_table(data, c.row(), lanes::id(), index, true)?;
            for (scene, value) in SCENES.into_iter().zip(table.values) {
                settings.insert(self.key(Some(scene)), Raw::Number(value.to_bits()));
            }
            return Ok(());
        }
        let id = bound.blocks[&c].id;
        if let Some(name) = &self.control {
            let scale = &bound.controls[&c].numeric[name];
            require_shared_parent(bound, c, name, data, false)?;
            let table = compare::numeric_table(
                data,
                usize::from(c.row()),
                c.column().into(),
                id,
                scale.index,
                true,
            )?;
            for (scene, value) in SCENES.into_iter().zip(table.values) {
                scale.check_scene_step(value)?;
                settings.insert(self.key(Some(scene)), Raw::Number(value.to_bits()));
            }
        } else {
            if bound.controls[&c].generated_scene_bypass.is_some() {
                compare::check_bypass_address(data, c.row().into(), c.column(), &bound.blocks[&c])?;
            }
            compare::with_bypass(data, usize::from(c.row()), c.column(), id, |b| {
                ensure!(b.scene_mode == Some(true), "missing QC bypass assignment");
                for (scene, value) in SCENES.into_iter().zip(&b.scenes) {
                    settings.insert(self.key(Some(scene)), Raw::Bypass(value.bypass));
                }
                Ok(())
            })?;
        }
        Ok(())
    }
}

impl Binding {
    pub(super) fn has_scenes(&self) -> bool {
        !self.assignments.is_empty() || !self.draft.doc.scenes.is_empty()
    }

    pub(super) fn assigned(&self, key: &Addressed) -> bool {
        let control = match &key.1 {
            Key::Numeric(name, None) => Some(name),
            Key::Bypass(None) => None,
            _ => return false,
        };
        self.assignments
            .iter()
            .any(|a| a.column == key.0 && a.control.as_ref() == control)
    }

    pub(super) fn max_settings_requests(&self) -> usize {
        self.max_column_requests(|_| true) + self.draft.doc.scenes.len()
    }

    pub(super) fn max_column_requests(&self, includes: impl Fn(Slot) -> bool) -> usize {
        let mut settings: usize = self
            .blocks
            .keys()
            .copied()
            .filter(|&c| includes(c))
            .map(|c| &self.draft.doc.blocks[&binding::at(c)])
            .map(|b| b.controls.len() + usize::from(b.bypass.is_some()) + b.assets.len())
            .sum();
        for (r, _) in self.draft.doc.splits() {
            let slot = Slot::mixer(r);
            if includes(slot) {
                settings += self
                    .draft
                    .doc
                    .lanes
                    .get(&binding::at(slot))
                    .map_or(0, BTreeMap::len);
            }
        }
        // Each table counted above is one assignment. Add only its explicit
        // overrides and one round through the applicable non-A scenes.
        let mut overrides = 0;
        let mut visits = BTreeSet::new();
        for table in self.assignments.iter().filter(|a| includes(a.column)) {
            overrides += table.values.len();
            visits.extend(table.values.keys().copied().filter(|s| *s != 'A'));
        }
        settings + overrides + visits.len() + usize::from(!visits.is_empty())
    }
}

pub(super) fn operation(bound: &Binding, address @ (column, key): &Addressed) -> Result<Operation> {
    ensure!(bound.assigned(address), "unapproved QC scene assignment");
    let model = bound.model(*column);
    let at = column.address();
    Ok(match key {
        Key::Numeric(name, None) => Operation::Parameter {
            at,
            model,
            index: bound.parameter(*column, name)?,
            scene_assigned: true,
            expression: crate::qc::source::plain_expression(),
        },
        Key::Bypass(None) => Operation::AssignBypass {
            at,
            model,
            scene_assigned: true,
        },
        _ => anyhow::bail!("unsupported QC scene assignment"),
    })
}

fn require_shared_parent(
    bound: &Binding,
    column: Slot,
    name: &str,
    data: &[u8],
    insertion: bool,
) -> Result<()> {
    let scope = &bound.controls[&column];
    let scale = &scope.numeric[name];
    if let Some(children) = scope.preserved_children(name) {
        for (&index, &bits) in children {
            let table = compare::numeric_table(
                data,
                column.row().into(),
                column.column().into(),
                bound.model(column),
                index,
                false,
            )?;
            table.require_shared(data)?;
            ensure!(
                table.values[0].to_bits() == bits,
                "shared QC {name} companion changed at {index}"
            );
        }
    }
    if name == "SYNC"
        && let Some(children) = &scope.sync_children
    {
        for key in children {
            let child = &scope.numeric[key];
            let table = compare::numeric_table(
                data,
                column.row().into(),
                column.column().into(),
                bound.model(column),
                child.index,
                false,
            )?;
            table.require_shared(data)?;
            ensure!(
                child.observed.map(f32::to_bits) == Some(table.values[0].to_bits()),
                "shared QC SYNC setting {key} changed"
            );
        }
    }
    for (mode, initial, active) in scale.modes() {
        ensure!(
            scale.scene_dependent(scope),
            "unverified QC scene prerequisite"
        );
        let expected = if insertion { initial } else { active };
        let parent = compare::numeric_table(
            data,
            usize::from(column.row()),
            column.column().into(),
            bound.model(column),
            scope.numeric[mode].index,
            false,
        )?;
        parent.require_shared(data)?;
        ensure!(
            parent.values[0].to_bits() == expected.to_bits(),
            "QC scene parent {mode} changed"
        );
    }
    Ok(())
}

pub(super) fn assign(bound: &Binding, address: &Addressed, data: &[u8]) -> Result<Vec<u8>> {
    project_assignment(bound, address, data, false)
}

/// Before any mode edit, verify the native assignment address and the
/// exact measured shared insertion scope. This projection is discarded.
/// Actual assignment and every later read require the active mode.
pub(super) fn check_inserted(bound: &Binding, table: &Assignment, data: &[u8]) -> Result<()> {
    project_assignment(bound, &table.key(None), data, true).map(|_| ())
}

fn project_assignment(
    bound: &Binding,
    address @ (column, key): &Addressed,
    data: &[u8],
    insertion: bool,
) -> Result<Vec<u8>> {
    let op = operation(bound, address)?;
    let model = bound.model(*column);
    // Check the same native address, trailer and expression requirements
    // as registered tones before projecting the exact changed bytes.
    let measured_bypass =
        matches!(key, Key::Bypass(None)) && bound.controls[column].generated_scene_bypass.is_some();
    let measured_field = !column.is_mixer()
        && matches!(key,Key::Numeric(name,None) if bound.controls[column].numeric[name].measured_scene_field(model));
    if models::model(model).is_some() && !measured_bypass && !measured_field {
        ensure!(
            crate::qc::source::install::checkpoint::apply(
                &mut crate::qc::decode_binary(data)?,
                &op
            )?,
            "unexpected QC scene assignment"
        );
    } else {
        // Binding::new has required device-scoped scene evidence and an
        // independently verified shared edit for this exact address.
        match key {
            Key::Numeric(_, None) => {}
            Key::Bypass(None) => {
                let trial = &bound.blocks[column];
                ensure!(
                    bound.controls[column].generated_scene_bypass
                        == Some(trial.measured_bypass_index()?),
                    "untested QC scene bypass address"
                );
                compare::check_bypass_address(data, column.row().into(), column.column(), trial)?;
            }
            _ => anyhow::bail!("unsupported catalog assignment"),
        }
    }
    match key {
        Key::Numeric(name, None) => {
            let index = bound.parameter(*column, name)?;
            let table = if column.is_mixer() {
                compare::mixer_table(data, column.row(), model, index, false)?
            } else {
                require_shared_parent(bound, *column, name, data, insertion)?;
                compare::numeric_table(
                    data,
                    usize::from(column.row()),
                    column.column().into(),
                    model,
                    index,
                    false,
                )?
            };
            // An unmeasured manual value must never become the inherited
            // starting value of eight assigned hidden settings.
            if !column.is_mixer() {
                bound.controls[column].numeric[name].check_scene_step(table.values[0])?;
            }
            let mode = table.mode.context("missing QC scene assignment field")?;
            ensure!(
                data[mode.clone()] == [0],
                "noncanonical QC scene assignment"
            );
            let mut next = data.to_vec();
            next[mode.start] = 1;
            Ok(next)
        }
        Key::Bypass(None) => {
            Ok(compare::assign_bypass(data, column.row().into(), column.column(), model)?.1)
        }
        _ => anyhow::bail!("unsupported QC scene assignment"),
    }
}

pub(super) fn index(scene: char) -> Result<usize> {
    SCENES
        .iter()
        .position(|s| *s == scene)
        .context("choose a QC scene A through H")
}

// Scene labels live at preset scope, outside the eight grid columns.
pub(super) fn label(scene: char) -> Addressed {
    (Slot::GLOBAL, Key::Label(scene))
}

pub(super) fn read_labels(data: &[u8], settings: &mut Settings, required: bool) -> Result<()> {
    let labels = messages(&fields(data, 0..data.len())?, 15)?;
    if labels.is_empty() && !required {
        return Ok(());
    }
    ensure!(labels.len() == SCENES.len(), "incomplete QC scene labels");
    for (s, span) in SCENES.into_iter().zip(labels) {
        settings.insert(
            label(s),
            Raw::Label(std::str::from_utf8(&data[span])?.to_owned()),
        );
    }
    Ok(())
}

pub(super) fn rename(data: &[u8], scene: char, name: &str) -> Result<Vec<u8>> {
    ensure!(
        name.len() <= 32 && !name.chars().any(char::is_control),
        "invalid QC scene label"
    );
    let labels = messages(&fields(data, 0..data.len())?, 15)?;
    ensure!(labels.len() == SCENES.len(), "incomplete QC scene labels");
    let span = &labels[index(scene)?];
    let mut old_len = vec![];
    prost::encoding::encode_varint(span.len() as u64, &mut old_len);
    let start = span
        .start
        .checked_sub(old_len.len())
        .context("missing QC scene label length")?;
    ensure!(
        data[start..span.start] == old_len,
        "noncanonical QC scene label length"
    );
    let mut next = Vec::with_capacity(data.len() + name.len());
    next.extend_from_slice(&data[..start]);
    prost::encoding::encode_varint(name.len() as u64, &mut next);
    next.extend_from_slice(name.as_bytes());
    next.extend_from_slice(&data[span.end..]);
    Ok(next)
}
