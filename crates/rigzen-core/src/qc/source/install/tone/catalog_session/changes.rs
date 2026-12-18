//! Compare the player's last definition, the fresh native observation and
//! the next definition. Preserve unrelated supported manual changes. Reject
//! anything else, including a changed assignment or an unexplained byte.
use super::*;

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Key {
    File(usize),
    Bypass,
    Numeric(String),
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Raw {
    File(Option<Selection>),
    Bypass(bool),
    Number(u32),
}

pub(super) type Addressed = (u8, Key);
pub(super) type Settings = BTreeMap<Addressed, Raw>;

pub(super) enum Step {
    Route,
    Insert(u8),
    Edit(Addressed, Raw),
}

impl Step {
    pub fn request(&self, bound: &Binding, id: u64, ordinal: usize) -> Result<(u16, Vec<u8>)> {
        let action = match self {
            Self::Route => Action::Ports {
                row: 0,
                input: 1,
                output: 19,
            },
            Self::Insert(column) => Action::Insert {
                row: 0,
                column: *column,
                model: bound.blocks[column].id,
            },
            Self::Edit((c, Key::Bypass), Raw::Bypass(v)) => Action::Setting {
                change: Operation::Bypass {
                    at: Address::Cell { row: 0, column: *c },
                    model: bound.blocks[c].id,
                    scene: None,
                    bypassed: *v,
                },
            },
            Self::Edit((c, Key::Numeric(key)), Raw::Number(bits)) => {
                let index = bound.controls[c].numeric[key].index;
                return Ok((
                    wire::GRID,
                    sparse::catalog_scalar(id, *c, index, f32::from_bits(*bits))?,
                ));
            }
            Self::Edit((c, Key::File(_)), Raw::File(Some(selection))) => {
                // The longest capture key and name need a two-byte ID.
                // Only the checked key is sent, never a companion label.
                let seq = 128 + u64::try_from(ordinal)?;
                ensure!(seq < 16384, "too many QC selectors");
                return Ok((
                    wire::GRID,
                    sparse::asset(seq, 0, *c, &selection.fields()[0])?,
                ));
            }
            _ => anyhow::bail!("unsupported QC setting type"),
        };
        let (command, body) = action.request(id, 'A')?;
        ensure!(command == wire::GRID, "unexpected catalog session command");
        Ok((command, body))
    }

    pub fn project(&self, bound: &Binding, grid: &[u8]) -> Result<Vec<u8>> {
        let Self::Edit((c, key), raw) = self else {
            anyhow::bail!("an insertion requires device defaults")
        };
        let model = bound.blocks[c].id;
        let next = match (key, raw) {
            (Key::Numeric(key), Raw::Number(bits)) => {
                let index = bound.controls[c].numeric[key].index;
                compare::scalar_at(
                    grid,
                    0,
                    usize::from(*c),
                    model,
                    index,
                    f32::from_bits(*bits),
                )?
                .1
            }
            (Key::Bypass, Raw::Bypass(bypass)) => {
                let (old, next) = compare::bypass_at(grid, 0, *c, model)?;
                ensure!(old != *bypass, "redundant QC bypass");
                next
            }
            (Key::File(_), Raw::File(Some(file))) => {
                let mut changed = grid.to_vec();
                for (i, field) in file.fields().iter().enumerate() {
                    changed = compare::selector_at(&changed, 0, *c, field, false)?.1;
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
            Step::Route => Action::Ports {
                row: 0,
                input: 1,
                output: 19,
            }
            .compare_placement(old, new, &Value::Null),
            Step::Insert(c) => {
                compare::insertion(old, new, &bound.blocks[c], 0, usize::from(*c), (1, 19))
            }
            Step::Edit(..) => {
                ensure!(
                    self.project(bound, old)? == new,
                    "QC readback differs from the exact approved change"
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
                restored = Step::Edit(key.clone(), value.clone()).project(bound, &restored)?;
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
        ensure!(
            requested.keys().eq(old.keys()) && actual.keys().eq(old.keys()),
            "QC requested an unsupported control"
        );
        let mut changes = vec![];
        let mut steps = vec![];
        let mut manual = vec![];
        let mut pending = vec![];
        let mut conflicts = vec![];
        let mut result = actual.clone();
        let mut projected = current.to_vec();
        for (key, value) in &requested {
            let previous = &old[key];
            let now = &actual[key];
            if now == previous && now == value {
                continue;
            }
            let change = next.difference(key, previous, now, value);
            if now != previous {
                manual.push(change.clone());
                if now == value {
                    continue;
                }
                if previous == value {
                    pending.push(change)
                } else {
                    conflicts.push(change)
                }
                continue;
            }
            let step = Step::Edit(key.clone(), value.clone());
            step.request(next, u64::MAX, steps.len())?;
            projected = step.project(next, &projected)?;
            *result.get_mut(key).context("missing QC control")? = value.clone();
            changes.push(change);
            steps.push(step);
        }
        ensure!(
            steps.len() <= 998,
            "catalog tone exceeds QC journal capacity"
        );
        let can_apply = conflicts.is_empty();
        let mut review = json!({"format":"rigzen.tone.catalog.update","version":1,"mode":"qc_catalog",
            "definition_id":next.draft.id()?,"changes":changes,"can_apply":can_apply,
            "manual_changes":manual,"conflicts":conflicts,"pending_manual_changes":pending,
            "request_count":if can_apply {steps.len()} else {0},"working_sha256":digest(current),
            "before_sha256":digest(current),"saved":false,"includes_save":false,"working_only":true});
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
