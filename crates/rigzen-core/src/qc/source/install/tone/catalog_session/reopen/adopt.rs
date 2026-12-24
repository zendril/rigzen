//! Open an independent named selection. Two matching clean reads pin the
//! entire native grid. The definition covers only measured editable fields
//! and cannot stand in for the opaque parts of that grid or a SAVE receipt.
use super::*;
use crate::qc::preset::{Param, Preset, Split};

fn table(assigned: bool, values: Vec<Value>) -> Result<Value> {
    ensure!(
        values.len() == SCENES.len() && values.iter().all(|v| !v.is_null()),
        "incomplete QC scene table or unavailable exact display value"
    );
    if !assigned {
        ensure!(
            values.iter().all(|v| *v == values[0]),
            "inconsistent shared QC control"
        );
        return Ok(values[0].clone());
    }
    Ok(Value::Object(
        SCENES
            .into_iter()
            .map(|s| s.to_string())
            .zip(values)
            .collect(),
    ))
}

fn control(params: &[Param], index: usize, display: impl Fn(f32) -> Value) -> Result<Value> {
    let p = params.get(index).context("missing QC parameter")?;
    table(
        p.scene_mode,
        p.param_values
            .iter()
            .map(|v| Ok(display(v.normalized()?)))
            .collect::<Result<_>>()?,
    )
}

fn layout(grid: &Preset, catalog: &Catalog) -> Result<Binding> {
    ensure!(
        !grid.name.is_empty()
            && grid.default_scene == Some(0)
            && grid.legacy_stomp_mode_stomp_data.is_empty()
            && grid.midi_messages.len() == 12
            && grid.midi_messages_general.len() == 10
            && grid.midi_messages_general_v2.len() == 120
            && routing::no_active_sidechains(grid),
        "QC adoption requires a named scene A preset with complete MIDI tables and no legacy stomps or active sidechains"
    );
    let mut raw = json!({"format":"rigzen.tone","version":1,"name":grid.name,"blocks":{}});
    for (row, lane) in grid.chains.iter().enumerate() {
        match (row, lane.split_control_points.as_slice()) {
            (1 | 3, []) | (0 | 2, [Split { split: -1, mix: -1 }]) => {}
            (0 | 2, [p]) if (1..p.mix).contains(&p.split) && p.mix < 8 => {
                raw[if row == 0 { "parallel_r1" } else { "parallel" }] =
                    json!({"split":p.split+1,"merge":p.mix+1});
            }
            _ => anyhow::bail!("unsupported existing QC split or merge"),
        }
        // Input and output lanes carry private bypass behavior even with
        // no assignment. They are opaque, pinned by the full native grid
        // and never exposed to this editor.
        let editable = lane.models.iter().chain(&lane.mixer);
        ensure!(
            editable
                .clone()
                .all(|b| b.expression_bypass_info.is_empty()),
            "cannot adopt QC bypass behavior on editable blocks"
        );
        for b in editable
            .chain(&lane.input_control)
            .chain(&lane.output_control)
            .chain(&lane.splitter)
            .chain(&lane.combined_splitter)
        {
            ensure!(
                b.bypass_expression
                    .iter()
                    .all(|e| matches!(e.expression, None | Some(0)))
                    && b.params
                        .iter()
                        .all(|p| matches!(p.expression, None | Some(0))),
                "cannot adopt QC expression mappings"
            );
        }
        for (column, block) in lane.models.iter().enumerate() {
            let id = block.hash;
            if id == 0 {
                continue;
            }
            let at = format!("R{}C{}", row + 1, column + 1);
            ensure!(
                block.params.len() == catalog.native_parameter_count(id)?,
                "unrecognized native QC parameter count at {at}"
            );
            let mut cell = json!({"id":id});
            if catalog.spec(id)?.assets.is_some() {
                let library = catalog
                    .library()
                    .context("adopting QC file selectors requires --library from this unit")?;
                cell["assets"] = json!(library.names_on(block)?);
            }
            raw["blocks"][at] = cell;
        }
    }
    let draft = Draft::parse(&serde_json::to_vec(&raw)?, catalog)?;
    let base = Binding::new(&draft, catalog, Purpose::Working)?;
    ensure!(
        base.coupled.scope.is_empty(),
        "QC adoption requires blocks without coupled controls"
    );
    Ok(base)
}

fn definition(grid: &mut Preset, bytes: &[u8], catalog: &Catalog) -> Result<Binding> {
    if !grid.stomp_mode_assignments.is_empty() {
        // The strict native decoder also checks duplicate map keys, unknown
        // fields and exact assignment encoding. Only preserve known primary
        // one-cell latches. No footswitch edit or execution is authorized.
        let native = crate::qc::source::Definition::read(bytes)
            .context("QC stomp preservation needs a fully understood native preset")?;
        ensure!(
            crate::qc::source::install::stomp::supported(&native),
            "QC adoption supports only primary one-cell latches with explicit modes and no custom switch labels"
        );
    }
    let base = layout(grid, catalog)?;
    ensure!(
        base.routes(bytes, Some(&base))?.is_empty(),
        "unsupported existing QC route"
    );
    if base.blocks.values().any(|b| b.plugin) {
        let protected = plugins::protect(&base, grid, bytes, catalog)?;
        for (row, _) in base.draft.doc.splits() {
            routing::centered(grid, usize::from(row))?;
        }
        return Ok(protected);
    }
    let mut doc = base.draft.doc.clone();
    for (&slot, trial) in &base.blocks {
        let (r, c) = (usize::from(slot.row()), usize::from(slot.column()));
        let source = &grid.chains[r].models[c];
        let at = binding::at(slot);
        let scope = &base.controls[&slot];
        let block = doc.blocks.get_mut(&at).context("missing QC model")?;
        for p in &trial.probes {
            let scale = &scope.numeric[&p.key];
            let value = control(&source.params, p.index, |v| scale.value(v))
                .with_context(|| format!("adopting {at} {}", p.key))?;
            block.controls.insert(p.key.clone(), value);
        }
        if let Some(menus) = base.microphones.menus.get(&slot) {
            for (&index, menu) in menus {
                let (key, _) = menu.project(bytes, slot.row(), slot.column(), &menu.default_key)?;
                block
                    .controls
                    .insert(setting_key(trial.id, index), json!({"key":key}));
            }
        }
        if scope.bypass {
            let bypass = &grid.bypass[r].columns[c];
            block.bypass = Some(table(
                bypass.scene_mode.context("missing QC bypass mode")?,
                bypass.scenes.iter().map(|f| json!(f.bypass)).collect(),
            )?);
        }
    }
    for (row, _) in base.draft.doc.splits() {
        let r = usize::from(row);
        let [mixer] = grid.chains[r].mixer.as_slice() else {
            anyhow::bail!("missing or duplicate QC mixer")
        };
        let at = binding::at(Slot::mixer(row));
        let controls = doc.lanes.entry(at.clone()).or_default();
        for (i, key) in lanes::controls() {
            let value = control(&mixer.params, i, |v| lanes::display(&key, v.to_bits()))
                .with_context(|| format!("adopting {at} {key}"))?;
            controls.insert(key, value);
        }
        routing::centered(grid, r)?;
    }
    doc.scenes
        .extend(SCENES.into_iter().zip(grid.scene_labels.iter().cloned()));
    let draft = Draft::parse(&serde_json::to_vec(&doc)?, catalog)?;
    Binding::new(&draft, catalog, Purpose::Working)
}

impl Reopened {
    /// Inspect complete target archives without creating any session, native
    /// readback or evidence that could authorize a save.
    pub fn inspect_targets(
        catalog: &Catalog,
        position: u8,
        targets: [(&crate::capture::Qc, &[u8]); 2],
    ) -> Result<Value> {
        Self::inspect_target_pair(catalog, position, targets, None)
    }

    pub fn inspect_target_pair(
        catalog: &Catalog,
        position: u8,
        targets: [(&crate::capture::Qc, &[u8]); 2],
        h90: Option<crate::h90::install::Playlist>,
    ) -> Result<Value> {
        let [first, second] =
            targets.map(|(sample, repo)| CreatedGrid::adoption_target(position, sample, repo));
        let session = Self::adopt(catalog, position, first?, second?)?;
        let mut result = session.status()?;
        if let Some(target) = h90 {
            result["paired_h90"] = session.inspect_paired_load(target)?;
        }
        result["archived_targets_only"] = true.into();
        result["device_access"] = false.into();
        result["requires_live_check"] = true.into();
        Ok(result)
    }

    /// Bind a clean, already-selected existing preset to a protected editing
    /// session. Neither sample is evidence of independent persistence.
    pub fn adopt(
        catalog: &Catalog,
        position: u8,
        first: CreatedGrid,
        second: CreatedGrid,
    ) -> Result<Self> {
        let mut grid = routing::grid(first.working_grid())?;
        first.adoption_source(position, &grid.name)?;
        second.adoption_source(position, &grid.name)?;
        first.confirm_reopened(&second, &grid.name)?;
        catalog.check_trial_device(first.device())?;
        ensure!(
            Catalog::from_target(first.target_data().1)?.target_sha()? == catalog.target_sha()?
                && Catalog::from_target(second.target_data().1)?.target_sha()?
                    == catalog.target_sha()?,
            "adopt the QC preset with its original device catalog"
        );
        let mut bound = definition(&mut grid, first.working_grid(), catalog)?;
        bound.reopened = true;
        let actual = bound.inspect(first.working_grid(), false)?;
        ensure!(
            actual.keys().any(|(_, k)| matches!(
                k,
                Key::Numeric(..) | Key::Bypass(_) | Key::File(_) | Key::Mic(_)
            )) && bound.requested(&Settings::new()) == actual,
            "existing QC controls cannot be represented exactly"
        );
        let start_id = digest(&serde_json::to_vec(&(
            "qc-adopt-v1",
            bound.draft.id()?,
            bound.control_scope()?,
            pin(&first)?,
            pin(&second)?,
        ))?);
        let session = Self {
            original_receipt: None,
            verified_edits: 0,
            baseline: Baseline::Adopted,
            bound,
            source: first,
            current: second,
            defaults: actual.clone(),
            actual,
            pending: json!([]),
            proposal: None,
            revision: 0,
            start_id,
        };
        let preview = session.preview_cached(session.draft(), catalog)?;
        ensure!(
            preview["can_apply"] == true
                && preview["request_count"] == 0
                && preview["pending_manual_changes"] == json!([]),
            "QC adoption would change the current sound"
        );
        Ok(session)
    }
}
