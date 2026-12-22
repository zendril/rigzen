//! Edit the same dirty grid. First check every change against the
//! existing cells. Only the QC can supply the new insertion defaults,
//! so settings form a separate, bounded phase after verified placement.
use super::*;
mod evidence;
mod restructure;

pub struct Extension {
    previous: Session,
    phase: Phase,
}

impl Binding {
    pub(super) fn extension(
        &self,
        draft: &Draft,
        catalog: &Catalog,
        purpose: Purpose,
    ) -> Result<(Self, Self)> {
        stereo::require_fixed_route(&self.draft, draft)?;
        self.draft.check_route_revision(draft)?;
        let mut retained = draft.doc.clone();
        let original = &self.draft.doc.blocks;
        ensure!(
            retained.blocks.len() > original.len() || self.draft.changes_routing(draft),
            "add at least one model to an empty QC cell or revise a split for this operation"
        );
        let expanded = Self::new(draft, catalog, purpose)?;
        // Project the revision onto the old cells for the same catalog,
        // inventory, measured-control and three-way checks as a normal edit.
        retained.blocks.retain(|at, _| original.contains_key(at));
        retained.parallel = self.draft.doc.parallel;
        retained.parallel_r1 = self.draft.doc.parallel_r1;
        for row in [0, 2] {
            if retained.split_at(row).is_none() {
                retained.lanes.remove(&binding::at(Slot::mixer(row)));
            }
        }
        let retained = Draft::parse(&serde_json::to_vec(&retained)?, catalog)?;
        let existing = self.continuation(&retained, catalog, purpose)?;
        Ok((existing, expanded))
    }

    fn contains(&self, c: Slot) -> bool {
        self.blocks.contains_key(&c) || (c.is_mixer() && self.draft.doc.split_at(c.row()).is_some())
    }

    pub(super) fn added_defaults(&self, previous: &Self, bytes: &[u8]) -> Result<Settings> {
        self.inspect_columns(bytes, true, |col| !previous.contains(col))
    }
}

impl Session {
    pub fn changes_routing(&self, draft: &Draft) -> bool {
        self.bound.draft.changes_routing(draft)
    }

    pub fn changes_existing_block(&self, draft: &Draft) -> bool {
        self.bound.draft.doc.blocks.iter().any(|(at, block)| {
            draft
                .doc
                .blocks
                .get(at)
                .is_none_or(|next| next.id != block.id)
        })
    }

    /// Route structural differences through a separate placement review,
    /// including attempted deletions or overwrites.
    pub fn needs_extension(&self, draft: &Draft) -> bool {
        let prior = &self.bound.draft.doc.blocks;
        prior.len() != draft.doc.blocks.len()
            || self.changes_existing_block(draft)
            || self.changes_routing(draft)
    }

    pub(super) fn plan_extension(
        &self,
        draft: &Draft,
        catalog: &Catalog,
        observed: &VacantGrid,
    ) -> Result<(Value, Binding, Vec<Step>)> {
        ensure!(
            self.history.revision > 0,
            "verify initial catalog tone settings first"
        );
        catalog.check_trial_device(self.current.device())?;
        stereo::require_fixed_route(&self.bound.draft, draft)?;
        require_no_sidechain(&self.bound.draft)?;
        require_no_sidechain(draft)?;
        if self.changes_existing_block(draft) {
            return self.plan_restructure(draft, catalog, observed);
        }
        let (retained, expanded) = self.bound.extension(draft, catalog, Purpose::Working)?;
        let existing = self.delta(&retained, observed, None)?;
        let routes = expanded.routes(observed.working_grid(), Some(&self.bound))?;
        if existing.review["can_apply"] == true {
            expanded.check_branches(&existing.projected, true)?;
        }
        let route_actions = json!(routes);
        let mut steps = routes
            .into_iter()
            .map(|a| Step::route(a, Some(&self.bound)))
            .collect::<Vec<_>>();
        let mut placement = vec![];
        for column in expanded.insertions(Some(&self.bound)) {
            let step = Step::Insert(column);
            step.request(&expanded, u64::MAX, steps.len())?;
            steps.push(step);
            placement.push(json!({"at":binding::at(column),"id":expanded.blocks[&column].id}));
        }
        // A new scene assignment may require visiting B even if an
        // unchanged existing assignment already uses B. Count the new
        // visits separately from the checked edits to the retained row.
        let max_settings =
            existing.steps.len() + expanded.max_column_requests(|col| !self.bound.contains(col));
        ensure!(
            max_settings <= 998,
            "catalog tone exceeds QC journal capacity"
        );
        let r = existing.review;
        let allowed = r["can_apply"] == true;
        let placement_requests = if allowed { steps.len() } else { 0 };
        let mut review = json!({
            "format":"rigzen.tone.catalog.extension","version":1,"mode":"qc_catalog","phase":"extension",
            "revision":r["revision"],"start_id":r["start_id"],"position":self.position(),"destination":self.position(),
            "previous_definition_id":r["previous_definition_id"],"definition_id":draft.id()?,
            "requested":draft.doc,"grid":expanded.grid(),"placement":placement,"insertions":placement.len(),
            "library_sha256":draft.library,"control_scope_sha256":expanded.control_scope()?,
            "working_sha256":r["working_sha256"],"working_changed_since_last_revision":r["working_changed_since_last_revision"],
            "can_apply":allowed,"conflicts":r["conflicts"],"changes":r["changes"],
            "manual_changes":r["manual_changes"],"pending_manual_changes":r["pending_manual_changes"],
            "selection_requests":0,"request_count":placement_requests,"placement_requests":placement_requests,
            "request_count_scope":"insertions_only","known_setting_requests":existing.steps.len(),
            "min_request_count":if allowed { placement_requests + existing.steps.len() } else { 0 },
            "max_request_count":if allowed { placement_requests + max_settings } else { 0 },
            "max_settings_requests":if allowed { max_settings } else { 0 },
            "new_settings_require_readback":true,"requires_insertion_approval":true,
            "requires_muted_monitoring":true,"rebuild":false,
            "saved":false,"includes_save":false,"working_only":true,"midi_writes":false,
            "reads_h90":false,"dsp_capacity_confirmed":false
        });
        if draft.doc.routed() {
            draft.describe_route(&mut review)?;
            if self.changes_routing(draft) {
                review["request_count_scope"] = if placement.is_empty() {
                    "routing_only"
                } else {
                    "routing_and_insertions"
                }
                .into();
                review["routing_changes"] = route_actions;
                review["requires_routing_approval"] = true.into();
                if self
                    .bound
                    .draft
                    .doc
                    .splits()
                    .any(|(row, p)| draft.doc.split_at(row) != Some(p))
                {
                    review["previous_parallel"] = json!(self.bound.draft.doc.parallel);
                    review["previous_parallel_r1"] = json!(self.bound.draft.doc.parallel_r1);
                }
                if placement.is_empty() {
                    review["new_settings_require_readback"] = false.into();
                    review["requires_insertion_approval"] = false.into();
                }
            }
        }
        if expanded.has_scenes() {
            let visits = expanded
                .assignments
                .iter()
                .filter(|a| !self.bound.contains(a.column))
                .flat_map(|a| a.values.keys().copied())
                .filter(|s| *s != 'A')
                .collect::<std::collections::BTreeSet<_>>();
            review["retained_scene_selections"] = r["scene_selections"].clone();
            review["possible_new_scene_visits"] = json!(visits);
            review["final_scene"] = "A".into();
        }
        review["preview_id"] = digest(&serde_json::to_vec(&review)?).into();
        Ok((review, expanded, steps))
    }

    pub fn extend(
        self,
        draft: &Draft,
        catalog: &Catalog,
        observed: VacantGrid,
    ) -> Result<Extension> {
        successor(&self.current, &observed, self.position(), true)?;
        let (review, bound, steps) = self.plan_extension(draft, catalog, &observed)?;
        Ok(Extension {
            previous: self,
            phase: Phase::new(review, bound, observed, steps)?,
        })
    }
}

impl Extension {
    pub fn review(&self) -> &Value {
        &self.phase.review
    }

    pub fn observed(&self) -> &VacantGrid {
        &self.phase.current
    }

    pub fn authorize(self, preview_id: &str) -> Result<Permit> {
        ensure!(
            self.review()["preview_id"] == preview_id,
            "stale QC placement preview. Check the current grid again"
        );
        let build = self.review()["build_id"]
            .as_str()
            .context("missing QC build ID")?
            .to_owned();
        self.phase.authorize(&build)
    }

    pub fn verify(
        self,
        catalog: &Catalog,
        record: &[u8],
        receipt: &[u8],
        read: impl FnMut(usize) -> Result<VacantGrid>,
        independent: VacantGrid,
    ) -> Result<Update> {
        let mut previous = self.previous;
        let mut actual = Delta::observed(
            &previous.bound,
            &previous.actual,
            previous.current.working_grid(),
            self.phase.current.working_grid(),
        )?;
        let phase = self
            .phase
            .verified(Some((record, receipt)), read, independent)?;
        let current = phase.current.working_grid();
        let mut old = previous.bound.requested(&previous.history.defaults);
        previous.history.last_structure = None;
        let additions = if phase.review.get("structural_change").is_some() {
            let operation = restructure::operation(&previous.bound, &phase.bound)?;
            use wire::catalog_structure::Change;
            let action = phase.review["structural_change"]["operation"].as_str();
            previous.history.last_structure = match (operation.1, action) {
                (Change::Transfer { .. }, Some("move"))
                    if phase.review["structural_change"]["across_branches"] == true =>
                {
                    Some("transfer")
                }
                (Change::Remove { .. }, Some("unlink")) => Some("unlink"),
                (Change::Remove { .. }, Some("collapse")) => Some("collapse"),
                _ => None,
            };
            restructure::remap(operation, &mut actual)?;
            restructure::remap(operation, &mut old)?;
            restructure::remap(operation, &mut previous.history.defaults)?;
            for values in [&mut actual, &mut old, &mut previous.history.defaults] {
                values.retain(|(slot, _), _| !slot.is_mixer() || phase.bound.contains(*slot));
            }
            match operation {
                (row, wire::catalog_structure::Change::Replace { column, .. }) => phase
                    .bound
                    .inspect_columns(current, true, |col| col == Slot::cell(row, column))?,
                _ => Settings::new(),
            }
        } else {
            phase.bound.added_defaults(&previous.bound, current)?
        };
        old.extend(additions.clone());
        actual.extend(additions.clone());
        previous.history.defaults.extend(additions);
        let defaults = &previous.history.defaults;
        let delta = Delta::new(
            &old,
            &actual,
            defaults,
            &phase.bound,
            current,
            Some(catalog),
        )?;
        ensure!(
            delta.review["can_apply"] == true
                && delta.steps.len()
                    <= serde_json::from_value::<usize>(
                        phase.review["max_settings_requests"].clone()
                    )?
                && restructure::manual_matches(&phase.review, &delta.review["manual_changes"]),
            "QC settings changed outside the reviewed placement plan"
        );
        let delta = previous.review_delta(delta, &phase.current)?;
        Update::new(previous.history, phase.bound, phase.current, delta)
    }
}
