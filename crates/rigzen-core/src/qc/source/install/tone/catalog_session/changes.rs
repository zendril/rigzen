//! Compare the player's last definition, the fresh native observation and
//! the next definition. Preserve unrelated supported manual changes. Reject
//! anything else, including a changed assignment or an unexplained byte.
use super::*;

mod branches;

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Key {
    File(usize),
    Mic(usize),
    Bypass(Option<char>),
    Numeric(String, Option<char>),
    Label(char),
    Multivoicer,
    Stereo,
}

impl Key {
    pub(super) fn active_scene(&self) -> Option<char> {
        match self {
            Self::Bypass(s) | Self::Numeric(_, s) => *s,
            Self::File(_) | Self::Mic(_) | Self::Label(_) | Self::Multivoicer | Self::Stereo => {
                None
            }
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Raw {
    File(Option<Selection>),
    Mic(String),
    Bypass(bool),
    Number(u32),
    Label(String),
    Multivoicer(Option<String>),
    Stereo(bool),
}

pub(super) type Addressed = (Slot, Key);
pub(super) type Settings = BTreeMap<Addressed, Raw>;

pub(super) enum Step {
    Multivoicer(coupled::Write),
    Sidechain(sidechain::Link),
    Route(Action, Option<crate::qc::preset::Split>),
    Insert(Slot),
    Structure {
        row: u8,
        vacant: Vec<u8>,
        prior: Option<routing::Layout>,
        retiring: bool,
        operation: wire::catalog_structure::Change,
        before: Vec<u8>,
    },
    Assign(Addressed),
    Select {
        from: char,
        to: char,
    },
    Microphone {
        column: Slot,
        index: usize,
        from: String,
        to: String,
    },
    Edit(Addressed, Raw),
}

impl Step {
    fn edits(bound: &Binding, address: &Addressed, before: &Raw, after: &Raw) -> Result<Vec<Self>> {
        if let (column, Key::Multivoicer) = address {
            return bound.coupled.changes(*column, before, after);
        }
        Ok(vec![Self::edit(address, before, after)?])
    }

    fn edit(address: &Addressed, before: &Raw, after: &Raw) -> Result<Self> {
        if let (column, Key::Mic(index)) = address {
            let (Raw::Mic(from), Raw::Mic(to)) = (before, after) else {
                anyhow::bail!("changed QC microphone setting type")
            };
            return Ok(Self::Microphone {
                column: *column,
                index: *index,
                from: from.clone(),
                to: to.clone(),
            });
        }
        Ok(Self::Edit(address.clone(), after.clone()))
    }

    pub fn active_scene(&self) -> char {
        match self {
            Self::Select { from, .. } => *from,
            Self::Edit((_, key), _) => key.active_scene().unwrap_or('A'),
            _ => 'A',
        }
    }

    pub fn next_scene(&self) -> char {
        match self {
            Self::Select { to, .. } => *to,
            _ => self.active_scene(),
        }
    }

    pub fn request(&self, bound: &Binding, id: u64, ordinal: usize) -> Result<(u16, Vec<u8>)> {
        let action = match self {
            Self::Multivoicer(change) => return change.request(bound, id),
            Self::Sidechain(link) => return link.request(id),
            Self::Edit((Slot::STEREO, Key::Stereo), Raw::Stereo(split)) => {
                return bound.stereo_packet(id, *split);
            }
            Self::Route(Action::Split { row, points }, Some(previous))
                if (points.split, points.mix) == (-1, -1) =>
            {
                ensure!(
                    (1..8).contains(&previous.split)
                        && (previous.split + 1..8).contains(&previous.mix),
                    "missing active QC split to clear"
                );
                return crate::qc::source::install::grid_requests::clear_split(id, *row);
            }
            Self::Route(action, _) => return action.request(id, self.active_scene()),
            Self::Insert(column) => Action::Insert {
                row: column.row(),
                column: column.column(),
                model: bound.blocks[column].id,
            },
            Self::Structure {
                row,
                operation,
                before,
                vacant,
                prior,
                ..
            } => {
                return routing::Layout::scope(prior.as_ref(), vacant)
                    .request(id, *row, *operation, before);
            }
            Self::Assign((c, Key::Numeric(key, None)))
                if !c.is_mixer()
                    && (crate::qc::models::model(bound.blocks[c].id).is_none()
                        || bound.controls[c].numeric[key]
                            .measured_scene_field(bound.blocks[c].id)) =>
            {
                let index = bound.controls[c].numeric[key].index;
                return Ok((
                    wire::GRID,
                    sparse::catalog_assign(id, c.row(), c.column(), index)?,
                ));
            }
            Self::Assign((c, Key::Bypass(None)))
                if bound.controls[c].generated_scene_bypass.is_some() =>
            {
                let index = bound.blocks[c].measured_bypass_index()?;
                ensure!(
                    bound.controls[c].generated_scene_bypass == Some(index),
                    "untested QC scene bypass address"
                );
                return Ok((
                    wire::GRID,
                    sparse::catalog_assign(id, c.row(), c.column(), index)?,
                ));
            }
            Self::Assign(address) => Action::Setting {
                change: scenes::operation(bound, address)?,
            },
            Self::Select { to, .. } => Action::Setting {
                change: Operation::SelectScene { scene: *to },
            },
            Self::Microphone {
                column,
                index,
                from,
                to,
            } => {
                let menu = bound.microphones.menu(*column, *index)?;
                return Ok((
                    wire::GRID,
                    menu.packet(id, column.row(), column.column(), from, to)?,
                ));
            }
            Self::Edit((_, Key::Label(scene)), Raw::Label(name)) => Action::Setting {
                change: Operation::Label {
                    scene: *scene,
                    label: name.clone(),
                },
            },
            Self::Edit((c, Key::Bypass(scene)), Raw::Bypass(v)) => Action::Setting {
                change: Operation::Bypass {
                    at: c.address(),
                    model: bound.blocks[c].id,
                    scene: *scene,
                    bypassed: *v,
                },
            },
            Self::Edit((c, Key::Numeric(key, scene)), Raw::Number(bits)) if c.is_mixer() => {
                Action::Setting {
                    change: Operation::Value {
                        at: c.address(),
                        model: lanes::id(),
                        index: lanes::index(key)?,
                        scene: *scene,
                        value: crate::qc::preset::ParamValue::from_float(f32::from_bits(*bits)),
                    },
                }
            }
            Self::Edit((c, Key::Numeric(key, Some(scene))), Raw::Number(bits))
                if crate::qc::models::model(bound.blocks[c].id).is_none()
                    || bound.controls[c].numeric[key].measured_scene_field(bound.blocks[c].id) =>
            {
                ensure!(self.active_scene() == *scene, "wrong active QC scene");
                let index = bound.controls[c].numeric[key].index;
                return Ok((
                    wire::GRID,
                    sparse::catalog_scalar(id, c.row(), c.column(), index, f32::from_bits(*bits))?,
                ));
            }
            Self::Edit((c, Key::Numeric(key, Some(scene))), Raw::Number(bits)) => Action::Setting {
                change: Operation::Value {
                    at: c.address(),
                    model: bound.blocks[c].id,
                    index: bound.controls[c].numeric[key].index,
                    scene: Some(*scene),
                    value: crate::qc::preset::ParamValue::from_float(f32::from_bits(*bits)),
                },
            },
            Self::Edit((c, Key::Numeric(key, None)), Raw::Number(bits)) => {
                let index = bound.controls[c].numeric[key].index;
                return Ok((
                    wire::GRID,
                    sparse::catalog_scalar(id, c.row(), c.column(), index, f32::from_bits(*bits))?,
                ));
            }
            Self::Edit((c, Key::File(_)), Raw::File(Some(selection))) => {
                // The longest capture key and name need a two-byte ID.
                // Only the checked key is sent, never a companion label.
                let seq = 128 + u64::try_from(ordinal)?;
                ensure!(seq < 16384, "too many QC selectors");
                return Ok((
                    wire::GRID,
                    sparse::asset(seq, c.row(), c.column(), &selection.fields()[0])?,
                ));
            }
            _ => anyhow::bail!("unsupported QC setting type"),
        };
        let (command, body) = action.request(id, self.active_scene())?;
        let expected = match self {
            Self::Select { .. } => wire::SCENE,
            Self::Edit((_, Key::Label(_)), _) => wire::SCENE_LABEL,
            _ => wire::GRID,
        };
        ensure!(command == expected, "unexpected catalog session command");
        Ok((command, body))
    }

    pub fn project(&self, bound: &Binding, grid: &[u8]) -> Result<Vec<u8>> {
        match self {
            Self::Multivoicer(change) => return change.project(bound, grid),
            Self::Sidechain(link) => return link.project(grid),
            Self::Edit((Slot::STEREO, Key::Stereo), Raw::Stereo(split)) => {
                return bound.project_stereo(grid, *split);
            }
            Self::Select { .. } => return Ok(grid.to_vec()),
            Self::Assign(address) => return scenes::assign(bound, address, grid),
            Self::Microphone {
                column,
                index,
                from,
                to,
            } => {
                let menu = bound.microphones.menu(*column, *index)?;
                let (actual, next) = menu.project(grid, column.row(), column.column(), to)?;
                ensure!(
                    actual == *from && from != to && next != grid,
                    "QC microphone selection changed before the approved edit"
                );
                return Ok(next);
            }
            Self::Edit((c, Key::Numeric(key, scene)), Raw::Number(bits)) if c.is_mixer() => {
                return lanes::project(grid, *c, key, *scene, *bits);
            }
            Self::Edit((_, Key::Label(s)), Raw::Label(name)) => {
                let next = scenes::rename(grid, *s, name)?;
                ensure!(next != grid, "redundant QC label");
                return Ok(next);
            }
            _ => {}
        }
        let Self::Edit((c, key), raw) = self else {
            anyhow::bail!("an insertion requires device defaults")
        };
        let (row, col) = (usize::from(c.row()), c.column());
        let model = bound.blocks[c].id;
        let next = match (key, raw) {
            (Key::Numeric(key, Some(scene)), Raw::Number(bits)) => {
                let index = bound.controls[c].numeric[key].index;
                let table = compare::numeric_table(grid, row, col.into(), model, index, true)?;
                let mut changed = grid.to_vec();
                changed[table.leaves[scenes::index(*scene)?].clone()]
                    .copy_from_slice(&bits.to_le_bytes());
                changed
            }
            (Key::Numeric(key, None), Raw::Number(bits)) => {
                let index = bound.controls[c].numeric[key].index;
                sidechain::scalar(&bound.draft, grid, *c, model, index, f32::from_bits(*bits))?
            }
            (Key::Bypass(Some(scene)), Raw::Bypass(bypass)) => {
                compare::scene_bypass(grid, row, col, model, scenes::index(*scene)?, *bypass)?
            }
            (Key::Bypass(None), Raw::Bypass(bypass)) => {
                let (old, next) = compare::bypass_at(grid, row, col, model)?;
                ensure!(old != *bypass, "redundant QC bypass");
                next
            }
            (Key::File(_), Raw::File(Some(file))) => {
                let mut changed = grid.to_vec();
                for (i, field) in file.fields().iter().enumerate() {
                    changed = compare::selector_at(&changed, row, col, field, false)?.1;
                    ensure!(i != 0 || changed != grid, "redundant QC file key update");
                }
                changed
            }
            _ => anyhow::bail!("changed QC setting type"),
        };
        ensure!(next != grid, "redundant QC edit");
        Ok(next)
    }

    pub fn compare(&self, bound: &Binding, old: &[u8], new: &[u8]) -> Result<()> {
        match self {
            Step::Route(action, previous) => {
                routing::compare_action(action, previous.as_ref(), old, new)
            }
            Step::Insert(c) => {
                let row = usize::from(c.row());
                compare::insertion(
                    old,
                    new,
                    &bound.blocks[c],
                    row,
                    usize::from(c.column()),
                    bound.draft.doc.layout().ports()[row],
                )?;
                // Stop before placing another block if the new model has
                // unexpected defaults or cannot accept its assignments.
                bound.inspect_columns(new, true, |column| column == *c)?;
                for table in bound.assignments.iter().filter(|t| t.column == *c) {
                    scenes::check_inserted(bound, table, new)?;
                }
                Ok(())
            }
            Step::Structure {
                row,
                operation,
                before,
                vacant,
                prior,
                retiring,
            } => {
                ensure!(
                    before == old,
                    "QC structural change started on a different grid"
                );
                let replacement = match operation {
                    wire::catalog_structure::Change::Replace { column, .. } => {
                        Some(&bound.blocks[&Slot::cell(*row, *column)])
                    }
                    _ => None,
                };
                routing::Layout::scope(prior.as_ref(), vacant).compare(
                    *row,
                    *operation,
                    old,
                    new,
                    replacement,
                )?;
                if !retiring && bound.draft.doc.routed() {
                    ensure!(
                        bound.routes(new, Some(bound))?.is_empty(),
                        "QC routing changed after structural edit"
                    );
                    bound.check_branches(new, false)?;
                }
                if let wire::catalog_structure::Change::Replace { column, .. } = operation {
                    bound.inspect_columns(new, true, |col| col == Slot::cell(*row, *column))?;
                }
                Ok(())
            }
            Step::Sidechain(_)
            | Step::Multivoicer(_)
            | Step::Edit(..)
            | Step::Assign(..)
            | Step::Select { .. }
            | Step::Microphone { .. } => {
                ensure!(
                    self.project(bound, old)? == new,
                    "QC readback differs from the exact approved change"
                );
                ensure!(
                    branches::safe_after(bound, self, new)?,
                    "QC bypass disabled the last active block on a branch"
                );
                Ok(())
            }
        }
    }
}

pub(super) struct Delta {
    pub review: Value,
    pub steps: Vec<Step>,
    pub result: Settings,
    pub projected: Vec<u8>,
}

impl Delta {
    /// Rebuild an observed change from the prior native state using only
    /// supported settings. Hidden values, names, routes, MIDI and every
    /// other byte must survive exactly, including native empty fields.
    pub fn observed(
        bound: &Binding,
        prior: &Settings,
        before: &[u8],
        fresh: &[u8],
    ) -> Result<Settings> {
        if before == fresh {
            return Ok(prior.clone());
        }
        let read = bound.inspect(fresh, false)?;
        ensure!(prior.keys().eq(read.keys()), "QC working controls changed");
        let mut restored = before.to_vec();
        for (key, value) in &read {
            if *value != prior[key] {
                for step in Step::edits(bound, key, &prior[key], value)? {
                    restored = step.project(bound, &restored)?;
                }
            }
        }
        ensure!(
            restored == fresh,
            "unexpected QC manual change outside the supported controls. No settings sent"
        );
        Ok(read)
    }

    pub fn new(
        old: &Settings,
        actual: &Settings,
        defaults: &Settings,
        next: &Binding,
        current: &[u8],
        catalog: Option<&Catalog>,
    ) -> Result<Self> {
        let requested = next.requested(defaults);
        let mut old = old.clone();
        let mut actual = actual.clone();
        let mut steps = vec![];
        let mut assigned = vec![];
        let mut after_activation = Vec::new();
        for table in &next.assignments {
            let address = table.key(None);
            let activate = table.activate(next, defaults, &old, &actual, &requested)?;
            if old.contains_key(&address) {
                // Promote the prior and the observed values independently,
                // so manual edits still participate in the three-way check.
                table.expand(&mut old);
                table.expand(&mut actual);
                let (column, key) = &address;
                let name = match key {
                    Key::Numeric(name, _) => name.as_str(),
                    Key::Bypass(_) => "bypass",
                    _ => anyhow::bail!("unsupported QC assignment"),
                };
                assigned.push(
                    json!({"at":binding::at(*column),"model":next.model(*column),"control":name}),
                );
                if activate {
                    after_activation.push(Step::Assign(address));
                } else {
                    steps.push(Step::Assign(address));
                }
            }
        }
        ensure!(
            requested.keys().eq(old.keys()) && actual.keys().eq(old.keys()),
            "QC requested an unsupported control"
        );
        let mut changes = vec![];
        let mut edits = BTreeMap::<char, Vec<Step>>::new();
        let mut manual = vec![];
        let mut pending = vec![];
        let mut conflicts = vec![];
        let mut result = actual.clone();
        for (key, value) in &requested {
            let previous = &old[key];
            let now = &actual[key];
            use crate::sound::revision::{Decision, compare};
            let decision = compare(Some(previous), now, value);
            if decision == Decision::Matched && previous == now {
                continue;
            }
            let change = next.difference(key, previous, now, value);
            if now != previous {
                manual.push(change.clone());
            }
            match decision {
                Decision::Matched => continue,
                Decision::Preserve => {
                    pending.push(change);
                    continue;
                }
                Decision::Conflict => {
                    conflicts.push(change);
                    continue;
                }
                Decision::Apply => {}
            }
            for step in Step::edits(next, key, now, value)? {
                edits.entry(step.active_scene()).or_default().push(step);
            }
            *result.get_mut(key).context("missing QC control")? = value.clone();
            changes.push(change);
        }
        let mut active = 'A';
        let mut visits = vec![];
        for (scene, mut group) in edits {
            next.order_modes(&mut group, &actual, &result, &requested)?;
            if scene != active {
                steps.push(Step::Select {
                    from: active,
                    to: scene,
                });
                visits.push(scene);
                active = scene;
            }
            if scene == 'A' && !after_activation.is_empty() {
                // Keep order_modes' restore / mode / override sequence.
                // The parent readback must precede any assignment of its
                // child, which in turn must precede the first scene edit.
                let (shared, rest): (Vec<_>, Vec<_>) = group
                    .into_iter()
                    .partition(|s| matches!(s, Step::Edit((_, Key::Numeric(_, None)), _)));
                steps.extend(shared);
                steps.append(&mut after_activation);
                steps.extend(rest);
            } else {
                steps.extend(group);
            }
        }
        ensure!(
            after_activation.is_empty(),
            "missing approved QC parent activation"
        );
        if active != 'A' {
            steps.push(Step::Select {
                from: active,
                to: 'A',
            });
            visits.push('A');
        }
        let sidechain = sidechain::plan(&next.draft, current, &mut steps, &mut changes)?;
        ensure!(
            steps.len() <= 998,
            "catalog tone exceeds QC journal capacity"
        );
        let can_apply = conflicts.is_empty();
        let (projected, bypass_order) = branches::project(next, current, &mut steps, can_apply)?;
        let mut review = json!({"format":"rigzen.tone.catalog.update","version":1,"mode":"qc_catalog",
            "definition_id":next.draft.id()?,"changes":changes,"can_apply":can_apply,
            "manual_changes":manual,"conflicts":conflicts,"pending_manual_changes":pending,
            "request_count":if can_apply {steps.len()} else {0},"working_sha256":digest(current),
            "before_sha256":digest(current),"saved":false,"includes_save":false,"working_only":true});
        if steps
            .iter()
            .any(|step| matches!(step, Step::Edit((Slot::STEREO, Key::Stereo), _)))
        {
            review["requires_routing_approval"] = true.into();
            review["stereo"] = stereo::scope(true);
        }
        if let Some(sidechain) = sidechain {
            review["sidechain"] = sidechain;
        }
        if let Some(order) = bypass_order {
            review["branch_bypass_order"] = order;
        }
        if next.draft.doc.routed() {
            next.draft.describe_route(&mut review)?;
        }
        next.pin_mic_scope(&mut review)?;
        if next.has_scenes() {
            review["scene_assignments"] = json!(assigned);
            review["scene_selections"] = json!(visits);
            review["final_scene"] = json!('A');
        }
        if can_apply {
            ensure!(
                next.inspect(&projected, false)? == result,
                "QC projected changes did not converge"
            );
            review["expected_working_sha256"] = json!(digest(&projected));
            if !pending.is_empty()
                && let Some(catalog) = catalog
            {
                review["manual_revision"] =
                    crate::source::manual_proposal(next.adoption(catalog, &result, &requested));
            }
        }
        Ok(Self {
            review,
            steps,
            result,
            projected,
        })
    }
}
