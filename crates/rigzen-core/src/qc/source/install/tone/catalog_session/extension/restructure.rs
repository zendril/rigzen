//! An isolated test on the same unit gates each operation independently.
//! A placement can make one structural change to an unassigned block on its path.
//! All other settings are inherited exactly, including manual adjustments.
use super::*;
use wire::catalog_structure::Change;

pub(super) fn operation(old: &Binding, new: &Binding) -> Result<(u8, Change)> {
    let retiring = old.draft.changes_routing(&new.draft);
    if retiring {
        old.draft.check_retirement(&new.draft)?;
    }
    let changed = |left: &Binding, right: &Binding| {
        left.blocks
            .iter()
            .filter(|(col, t)| right.blocks.get(col).is_none_or(|r| r.id != t.id))
            .map(|(&col, t)| (col, t.id))
            .collect::<Vec<_>>()
    };
    let removed = changed(old, new);
    let added = changed(new, old);
    let row = removed
        .first()
        .context("missing QC structural source")?
        .0
        .row();
    let mut expected = old.draft.doc.clone();
    let check = |binding: &Binding, col: Slot| -> Result<()> {
        let b = &binding.blocks[&col];
        ensure!(
            !b.plugin
                && b.assets.is_empty()
                && !binding.assignments.iter().any(|a| a.column == col),
            "use an unassigned QC block without a plugin or file loader"
        );
        Ok(())
    };
    let op = match (removed.as_slice(), added.as_slice()) {
        ([(column, id)], []) => {
            check(old, *column)?;
            if retiring {
                expected.retire(&binding::at(*column), row == 2)?;
            } else {
                expected.blocks.remove(&binding::at(*column));
            }
            Change::Remove {
                column: column.column(),
                id: *id,
            }
        }
        ([(from, id)], [(to, next)])
            if id == next && from != to && !old.blocks.contains_key(to) =>
        {
            let transfer = row != to.row();
            if transfer {
                let span = old
                    .draft
                    .doc
                    .split_at(row & !1)
                    .context("move within one QC row or across a split")?;
                ensure!(
                    to.row() == row ^ 1
                        && [from, to]
                            .iter()
                            .all(|c| (span.split..=span.merge).contains(&(c.column() + 1))),
                    "keep the transfer inside the same QC split"
                );
            } else if let Some(span) = old.draft.doc.split_at(row & !1) {
                let section = |c: u8| (c + 1 < span.split, c + 1 > span.merge);
                ensure!(
                    section(from.column()) == section(to.column()),
                    "keep the QC model on its existing branch or common path"
                );
            }
            check(old, *from)?;
            check(new, *to)?;
            let block = expected
                .blocks
                .remove(&binding::at(*from))
                .context("unknown QC move source")?;
            expected.blocks.insert(binding::at(*to), block);
            let (from, to, id) = (from.column(), to.column(), *id);
            if transfer {
                Change::Transfer { from, to, id }
            } else {
                Change::Move { from, to, id }
            }
        }
        ([(column, before)], [(other, after)]) if column == other && before != after => {
            check(old, *column)?;
            check(new, *column)?;
            let at = binding::at(*column);
            expected
                .blocks
                .insert(at.clone(), new.draft.doc.blocks[&at].clone());
            Change::Replace {
                column: column.column(),
                before: *before,
                after: *after,
            }
        }
        _ => anyhow::bail!("preview one QC move, removal or replacement at a time"),
    };
    ensure!(
        serde_json::to_value(&expected)? == serde_json::to_value(&new.draft.doc)?
            && old.library == new.library,
        "keep the remaining QC definition unchanged in a structural revision"
    );
    Ok((row, op))
}

pub(super) fn remap((row, change): (u8, Change), values: &mut Settings) -> Result<()> {
    let (column, destination) = match change {
        Change::Move { from, to, .. } | Change::Transfer { from, to, .. } => (from, Some(to)),
        Change::Remove { column, .. } | Change::Replace { column, .. } => (column, None),
    };
    let previous = std::mem::take(values);
    for ((col, key), value) in previous {
        let target = if col == Slot::cell(row, column) {
            destination.map(|c| Slot::cell(change.target_row(row), c))
        } else {
            Some(col)
        };
        if let Some(to) = target {
            ensure!(
                values.insert((to, key), value).is_none(),
                "QC destination already has settings"
            );
        }
    }
    Ok(())
}

fn describe(row: u8, op: Change) -> Value {
    match op {
        Change::Move { from, to, id } | Change::Transfer { from, to, id } => {
            json!({"operation":"move","from":binding::at(Slot::cell(row,from)),"to":binding::at(Slot::cell(op.target_row(row),to)),"id":id})
        }
        Change::Remove { column, id } => {
            json!({"operation":"remove","at":binding::at(Slot::cell(row,column)),"id":id})
        }
        Change::Replace {
            column,
            before,
            after,
        } => {
            json!({"operation":"replace","at":binding::at(Slot::cell(row,column)),"before":before,"after":after})
        }
    }
}

pub(super) fn manual_matches(review: &Value, actual: &Value) -> bool {
    let mut expected = review["manual_changes"].clone();
    let change = &review["structural_change"];
    if change["operation"] != "move" {
        return expected == *actual;
    }
    let (Some(rows), Some(got)) = (expected.as_array_mut(), actual.as_array()) else {
        return false;
    };
    for row in rows.iter_mut() {
        if row["at"] == change["from"] {
            row["at"] = change["to"].clone();
        }
    }
    rows.len() == got.len() && rows.iter().all(|row| got.contains(row))
}

impl Session {
    pub(super) fn plan_restructure(
        &self,
        draft: &Draft,
        catalog: &Catalog,
        observed: &VacantGrid,
    ) -> Result<(Value, Binding, Vec<Step>)> {
        let next = Binding::new(draft, catalog, Purpose::Working)?;
        let (row, op) = operation(&self.bound, &next)?;
        let retiring = self.changes_routing(draft);
        let transfer = matches!(op, Change::Transfer { .. });
        let required = if retiring && row != 2 {
            wire::StructuralTest::Collapse
        } else {
            op.kind()
        };
        if !self
            .bound
            .draft
            .verified_structural_operations(catalog)
            .contains(&required)
        {
            ensure!(
                self.bound.draft.doc.splits().next().is_none(),
                "this QC edit requires matching serial and parallel structural trials"
            );
            self.bound.draft.check_retained(draft)?;
            anyhow::bail!("this QC operation requires a matching isolated structural trial");
        }
        let existing = self.delta(&self.bound, observed, None)?;
        ensure!(
            existing.steps.is_empty() && existing.review["can_apply"] == true,
            "resolve QC setting conflicts before changing the row"
        );
        let mut routes = vec![];
        if retiring {
            let Change::Remove { column, .. } = op else {
                anyhow::bail!("retire exactly one QC block")
            };
            routes = self.bound.retirement(
                &next,
                Slot::cell(row, column),
                observed.working_grid(),
                self.history.baseline.working_grid(),
            )?;
        } else if draft.doc.routed() {
            let bytes = observed.working_grid();
            ensure!(
                next.routes(bytes, Some(&self.bound))?.is_empty(),
                "QC routing cannot change in a structural edit"
            );
            // A move transports the exact mask within the same path.
            // A replacement's initial mask is unknown until readback.
            let omit = match op {
                Change::Remove { column, .. } | Change::Replace { column, .. } => {
                    Some(Slot::cell(row, column))
                }
                Change::Transfer { from, .. } => Some(Slot::cell(row, from)),
                Change::Move { .. } => None,
            };
            self.bound.check_surviving_branches(bytes, omit)?;
        }
        let max_settings = match op {
            Change::Transfer { from: column, .. }
            | Change::Replace { column, .. }
            | Change::Remove { column, .. } => {
                let prior = self.bound.requested(&self.history.defaults);
                ensure!(
                    prior
                        .iter()
                        .filter(|((c, _), _)| *c == Slot::cell(row, column))
                        .all(|(key, was)| existing.result.get(key) == Some(was)),
                    "adopt or resolve manual changes on {} before transferring, removing or replacing it",
                    binding::at(Slot::cell(row, column))
                );
                next.max_column_requests(|c| c == Slot::cell(row, column))
            }
            Change::Move { .. } => 0,
        };
        ensure!(max_settings <= 998, "too many replacement settings");
        // Retained cells must still have the same measured controls,
        // including when two cells happen to use the same model.
        for (&col, controls) in &self.bound.controls {
            let to = match op {
                Change::Move { from, to, .. } | Change::Transfer { from, to, .. }
                    if col == Slot::cell(row, from) =>
                {
                    Slot::cell(op.target_row(row), to)
                }
                Change::Replace { column, .. } | Change::Remove { column, .. }
                    if col == Slot::cell(row, column) =>
                {
                    continue;
                }
                _ => col,
            };
            ensure!(
                next.controls.get(&to) == Some(controls)
                    && next.coupled.scope.get(&to) == self.bound.coupled.scope.get(&col)
                    && next.microphones.menus.get(&to) == self.bound.microphones.menus.get(&col),
                "measured QC control scope changed"
            );
        }
        let step = Step::Structure {
            row,
            prior: routing::Layout::of(&self.bound),
            retiring,
            vacant: if self.bound.draft.doc.routed() && matches!(op, Change::Remove { .. }) {
                self.history.baseline.working_grid().to_vec()
            } else {
                vec![]
            },
            operation: op,
            before: observed.working_grid().to_owned(),
        };
        let route_actions = json!(routes);
        let mut steps = vec![step];
        steps.extend(
            routes
                .into_iter()
                .map(|a| Step::route(a, Some(&self.bound))),
        );
        for (i, step) in steps.iter().enumerate() {
            step.request(&next, u64::MAX, i)?;
        }
        let count = steps.len();
        let mut change = describe(row, op);
        if retiring {
            change["operation"] = json!(if row == 2 { "unlink" } else { "collapse" });
        }
        if transfer {
            change["across_branches"] = true.into();
        }
        let r = existing.review;
        let mut review = json!({
            "format":"rigzen.tone.catalog.structure","version":1,"mode":"qc_catalog","phase":"extension",
            "revision":r["revision"],"start_id":r["start_id"],"position":self.position(),"destination":self.position(),
            "previous_definition_id":r["previous_definition_id"],"definition_id":draft.id()?,
            "requested":draft.doc,"grid":next.grid(),"placement":[change],"insertions":0,"structural_change":change,
            "library_sha256":draft.library,"control_scope_sha256":next.control_scope()?,
            "working_sha256":r["working_sha256"],"working_changed_since_last_revision":r["working_changed_since_last_revision"],
            "can_apply":true,"conflicts":[],"changes":[],
            "manual_changes":r["manual_changes"],"pending_manual_changes":r["pending_manual_changes"]
        });
        let scope = json!({
            "selection_requests":0,"request_count":count,"placement_requests":count,
            "request_count_scope":"structural_edit_only","known_setting_requests":0,
            "min_request_count":count,"max_request_count":count+max_settings,"max_settings_requests":max_settings,
            "new_settings_require_readback":true,"requires_structure_approval":true,
            "requires_muted_monitoring":true,"rebuild":false,"saved":false,"includes_save":false,
            "working_only":true,"midi_writes":false,"reads_h90":false,"dsp_capacity_confirmed":false
        });
        let (Value::Object(fields), Value::Object(extra)) = (&mut review, scope) else {
            anyhow::bail!("invalid QC structural preview");
        };
        fields.extend(extra);
        if self.bound.draft.doc.routed() {
            draft.describe_route(&mut review)?;
            review["routing_changes"] = route_actions;
            review["requires_routing_approval"] = (retiring || transfer).into();
        }
        if retiring {
            review["request_count_scope"] = "remove_then_route".into();
            review["previous_routing"] = self.bound.draft.route().into();
            review["previous_parallel"] = json!(self.bound.draft.doc.parallel);
            review["previous_parallel_r1"] = json!(self.bound.draft.doc.parallel_r1);
            review["new_settings_require_readback"] = false.into();
        }
        review["preview_id"] = digest(&serde_json::to_vec(&review)?).into();
        Ok((review, next, steps))
    }
}
