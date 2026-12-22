//! A dynamic source menu is a property of a placed grid. Resolve it
//! independently of the catalog menu and require the complete readback.
//! No sidechain choices during creation, expansion or rehearsal.
use super::*;
use crate::qc::{
    edit::{fields, float_span, messages, number},
    models::{self, Role},
    preset::{Param, Preset},
};
use prost::{Message, encoding::WireType};
use std::{borrow::Cow, ops::Range};

pub(super) mod qualification;
#[cfg(test)]
mod tests;
const MODEL: u32 = 5018;
const FIXED: [&str; 14] = [
    "Off",
    "Follow Input",
    "Input 1",
    "Input 2",
    "Input 1/2",
    "Return 1",
    "Return 2",
    "Return 1/2",
    "USB input 5",
    "USB input 6",
    "USB input 7",
    "USB input 8",
    "USB input 5/6",
    "USB input 7/8",
];

// The measured selector has exactly one dynamic entry. Its value does
// not depend on the source model or the number of vacant cells. Admit
// only a known insertable effect whose own catalog has no sidechain.
fn source_model(id: u32) -> bool {
    models::model(id).is_some_and(|model| {
        model.role == Role::Cell
            && model.readback.as_ref().is_some_and(|r| r.insert)
            && !matches!(id,13000..=13008|14000|14001|27000|29001..=29008)
    })
}
fn source_allowed(catalog: &Catalog, id: u32) -> bool {
    source_model(id)
        && catalog.sidechain_control(id).is_none()
        && catalog
            .trial(id)
            .is_ok_and(|trial| !trial.plugin && trial.assets.is_empty())
}

// Derived from the matching firmware declaration. It is never accepted
// from YAML, a command line, an approval, or a serialized status report.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::qc::source::install::tone) struct Selector {
    model: u32,
    index: usize,
    fields: usize,
    pub(super) qualified_grid: Option<[u8; 32]>,
}

impl Selector {
    pub(in crate::qc::source::install::tone) fn declared(
        catalog: &Catalog,
        model: u32,
    ) -> Option<Self> {
        if let Some(contract) = qualification::Contract::of(model) {
            let mut selector = contract.link(model, catalog).ok()?.selector;
            selector.qualified_grid = Some(catalog.sidechain_grid(model)?);
            return Some(selector);
        }
        let index = catalog.matching_source_selector(model, MODEL)?;
        let fields = catalog.native_parameter_count(model).ok()?;
        let trial = catalog.trial(model).ok()?;
        (matches!((index, fields), (1, 3) | (6, 9) | (10, 12))
            && !trial.plugin
            && trial.assets.is_empty())
        .then_some(Self {
            model,
            index,
            fields,
            qualified_grid: None,
        })
    }
}

pub(in crate::qc) fn scope(catalog: &Catalog, id: u32) -> Option<Value> {
    let selector = Selector::declared(catalog, id)?;
    if selector.qualified_grid.is_some() {
        return qualification::connected_scope(catalog, id);
    }
    let labels = catalog.sidechain_sources(id)?;
    let cells = (1..=7)
        .map(|n| format!("R1C{n}"))
        .filter(|at| labels.contains(&at.as_str()))
        .collect::<Vec<_>>();
    let models = models::all()
        .map(|m| m.id)
        .filter(|&id| source_allowed(catalog, id))
        .collect::<Vec<_>>();
    if cells.is_empty() || models.is_empty() {
        return None;
    }
    let mut scope = json!({
        "block_count":2,"existing_session_only":true,"source_models":models,"source_cells":cells,
        "sink":format!("model {id} in a later column of row 1"),
        "selector_index":selector.index,"native_fields":selector.fields,
        "requires_unit_model_trial":true,"separate_save_review":true,"retains_source_on_reopen":true,
        "choices":["sole upstream cell","Off"],"requires_matched_dynamic_menu":true,
        "separate_revision":true,"standalone_trial":false
    });
    // Keep the existing verified example in the discovery response.
    if id == MODEL && models.contains(&10) && labels.contains(&"R1C1") {
        scope["source_model"] = 10.into();
        scope["source"] = "R1C1".into();
        scope["at"] = "R1C3".into();
    }
    Some(scope)
}

pub(in crate::qc::source::install::tone) fn candidate(draft: &Draft) -> bool {
    Link::resolve(draft).is_ok_and(|link| link.is_some())
}

pub(super) fn require_no_sidechain(draft: &Draft) -> Result<()> {
    ensure!(
        !explicit(draft),
        "before changing the layout, apply sidechain Off and then remove the sidechain field in a separate verified revision"
    );
    Ok(())
}

pub(super) fn explicit(draft: &Draft) -> bool {
    draft.doc.blocks.values().any(|b| b.sidechain.is_some())
}

#[derive(Clone, Copy)]
pub(super) struct Link {
    source: u8,
    source_model: u32,
    sink: u8,
    selector: Selector,
    enabled: bool,
}

impl Link {
    fn resolve(draft: &Draft) -> Result<Option<Self>> {
        if !explicit(draft) {
            return Ok(None);
        }
        let mut cells = draft.doc.blocks.iter();
        let (from, source) = cells.next().context("missing QC sidechain source")?;
        let (to, sink) = cells.next().context("missing QC sidechain sink")?;
        let selector = draft
            .sidechain_selector
            .context("missing matched QC SOURCE declaration")?;
        if selector.qualified_grid.is_some() {
            qualification::check_placement(draft, selector.model)?;
        }
        let target = sink
            .sidechain
            .as_deref()
            .context("choose a source on the receiving QC block")?;
        let (sr, sc) = crate::qc::source::grid_address(from)?;
        let (tr, tc) = crate::qc::source::grid_address(to)?;
        ensure!(
            cells.next().is_none()
                && !draft.doc.routed()
                && sr == 0
                && tr == 0
                && sc < tc
                && source_model(source.id)
                && source.assets.is_empty()
                && source.sidechain.is_none()
                && selector.model == sink.id
                && sink.assets.is_empty()
                && (target == from || target == "Off"),
            "connected QC sidechain requires two row 1 blocks. Choose the earlier supported model or Off on a supported receiving block"
        );
        Ok(Some(Self {
            source: sc.try_into()?,
            source_model: source.id,
            sink: tc.try_into()?,
            selector,
            enabled: target == from,
        }))
    }

    fn source_address(self) -> String {
        binding::at(Slot::cell(0, self.source))
    }
    fn sink_address(self) -> String {
        binding::at(Slot::cell(0, self.sink))
    }

    fn describe(self, active: bool) -> String {
        if active {
            self.source_address()
        } else {
            "Off".into()
        }
    }

    pub(super) fn request(self, id: u64) -> Result<(u16, Vec<u8>)> {
        Ok((
            wire::GRID,
            sparse::catalog_scalar(id, 0, self.sink, self.selector.index, value(self.enabled))?,
        ))
    }

    fn inspect(self, data: &[u8]) -> Result<Observation> {
        let grid = Preset::decode(data)?;
        ensure!(
            grid.chains.len() == 4 && grid.side_chain_follow_exists == Some(true),
            "different QC sidechain follow layout"
        );
        for (i, row) in grid.chains.iter().enumerate() {
            let ports = if i == 0 { (1, 19) } else { (0, 0) };
            ensure!(
                row.models.len() == 8
                    && if i == 0 || i == 2 {
                        matches!(row.split_control_points.as_slice(),[p] if p.split==-1 && p.mix==-1)
                    } else {
                        row.split_control_points.is_empty()
                    }
                    && (row.in_portid, row.out_portid) == ports
                    && matches!(row.input_control.as_slice(),[input] if input.sidechain_source_flag==Some(false))
                    && row
                        .input_control
                        .iter()
                        .chain(&row.output_control)
                        .chain(&row.mixer)
                        .chain(&row.splitter)
                        .chain(&row.combined_splitter)
                        .all(|b| b.sidechain_sink_flag != Some(true)
                            && b.sidechain_source_flag != Some(true)),
                "unknown QC sidechain lane or input flags"
            );
        }
        let r = &grid.chains[0];
        let sink = &r.models[usize::from(self.sink)];
        ensure!(
            sink.params.len() == self.selector.fields,
            "unexpected QC sidechain field count"
        );
        let enabled = menu(
            &sink.params[self.selector.index],
            &self.source_address(),
            self.source_model,
        )?;
        for (i, row) in grid.chains.iter().enumerate() {
            for (j, b) in row.models.iter().enumerate() {
                let source = i == 0 && j == usize::from(self.source);
                let sink = i == 0 && j == usize::from(self.sink);
                let expected = if source {
                    self.source_model
                } else if sink {
                    self.selector.model
                } else {
                    0
                };
                ensure!(
                    b.hash == expected
                        && b.sidechain_source_flag == Some(source && enabled)
                        && b.sidechain_sink_flag == Some(sink && enabled),
                    "QC sidechain flags disagree with the selector or signal path"
                );
            }
        }
        let root = fields(data, 0..data.len())?;
        let lane = messages(&root, 11)?
            .into_iter()
            .next()
            .context("empty QC grid")?;
        let cells = messages(&fields(data, lane)?, 5)?;
        let source = fields(data, cells[usize::from(self.source)].clone())?;
        let target = fields(data, cells[usize::from(self.sink)].clone())?;
        ensure!(
            number(data, &source, 1)? == u64::from(self.source_model)
                && number(data, &target, 1)? == u64::from(self.selector.model)
                && number(data, &source, 7)? == 0
                && number(data, &target, 8)? == 0,
            "ambiguous QC source or sink"
        );
        let flags = [
            flag(data, &source, 8, enabled)?,
            flag(data, &target, 7, enabled)?,
        ];
        let parameters = messages(&target, 2)?;
        if let Some(contract) = qualification::Contract::of(self.selector.model) {
            contract.check_native(data, &parameters, sink)?;
        }
        let selector = parameters
            .get(self.selector.index)
            .context("missing QC sidechain selector")?
            .clone();
        let leaves = shared_selector(data, selector)?;
        let state = Observation {
            enabled,
            flags,
            leaves,
        };
        if let Some(expected) = self.selector.qualified_grid {
            ensure!(
                qualification::signature(&state.set(data, false)) == expected,
                "QC grid differs from the exact sidechain trial. Keep the original settings"
            );
        }
        Ok(state)
    }

    fn change(self, state: &Observation) -> Option<Step> {
        (state.enabled != self.enabled).then_some(Step::Sidechain(self))
    }

    pub(super) fn project(self, data: &[u8]) -> Result<Vec<u8>> {
        let state = self.inspect(data)?;
        ensure!(
            state.enabled != self.enabled,
            "redundant QC sidechain request"
        );
        let changed = state.set(data, self.enabled);
        ensure!(
            self.inspect(&changed)?.enabled == self.enabled,
            "invalid QC sidechain projection"
        );
        Ok(changed)
    }
}

// The only eligible grid source must be the single last entry of the
// freshly observed menu. Its catalog ordinal cannot be sent to the QC.
fn value(active: bool) -> f32 {
    if active { 1.0 } else { 0.0 }
}

fn shared_selector(data: &[u8], selector: Range<usize>) -> Result<Vec<Range<usize>>> {
    let raw = fields(data, selector)?;
    ensure!(
        raw.iter().all(|f| matches!(f.tag,1..=5|8..=10)) && number(data, &raw, 1)? == 0,
        "unverified QC dynamic field"
    );
    // A missing scene-mode tag also decodes to false. Require the explicit
    // shared flag before treating all eight values as one control.
    flag(data, &raw, 4, false)?;
    let leaves = messages(&raw, 5)?
        .into_iter()
        .map(|span| float_span(data, span))
        .collect::<Result<Vec<_>>>()?;
    ensure!(leaves.len() == 8, "incomplete QC dynamic selector");
    Ok(leaves)
}

fn menu(p: &Param, address: &str, model: u32) -> Result<bool> {
    ensure!(
        !p.scene_mode
            && p.expression == Some(0)
            && p.expression_min == Some(0.0)
            && p.expression_max == Some(1.0)
            && p.dynamic_steps.len() == 15
            && p.dynamic_steps[..14] == FIXED
            && models::model(model).is_some_and(|m| p.dynamic_steps[14] == m.name)
            && p.dynamic_icons.len() == 15
            && p.dynamic_icons.iter().all(|name| !name.is_empty())
            && p.dynamic_metadata.len() == 15
            && p.dynamic_metadata[..14].iter().all(String::is_empty)
            && p.dynamic_metadata[14] == address.replace('C', " C")
            && p.param_values.len() == 8,
        "unsupported QC sidechain menu for {address}"
    );
    let selected = p.param_values[0].normalized()?.to_bits();
    let enabled = selected == 1f32.to_bits();
    ensure!(
        (enabled || selected == 0)
            && p.param_values
                .iter()
                .all(|v| v.normalized().is_ok_and(|f| f.to_bits() == selected)),
        "QC sidechain selector must be Off or the one verified source in all scenes"
    );
    Ok(enabled)
}

struct Observation {
    enabled: bool,
    flags: [usize; 2],
    leaves: Vec<Range<usize>>,
}
impl Observation {
    fn set(&self, bytes: &[u8], enabled: bool) -> Vec<u8> {
        let mut out = bytes.to_vec();
        for i in self.flags {
            out[i] = u8::from(enabled);
        }
        for span in &self.leaves {
            out[span.clone()].copy_from_slice(&value(enabled).to_le_bytes());
        }
        out
    }
}

fn flag(data: &[u8], block: &[crate::qc::edit::Field], tag: u32, active: bool) -> Result<usize> {
    let f = block
        .iter()
        .find(|f| f.tag == tag)
        .context("missing QC sidechain marker")?;
    ensure!(
        number(data, block, tag)? == u64::from(active)
            && f.wire == WireType::Varint
            && f.body.len() == 1,
        "invalid QC sidechain marker"
    );
    Ok(f.body.start)
}

pub(super) fn continuation(
    before: &Draft,
    next: &Draft,
    catalog: &Catalog,
    purpose: Purpose,
) -> Result<()> {
    if !explicit(next) && Link::resolve(before)?.is_none_or(|link| !link.enabled) {
        return Ok(());
    }
    let link =
        Link::resolve(next)?.context("select Off explicitly before removing a QC sidechain")?;
    let labels = catalog
        .sidechain_sources(link.selector.model)
        .context("missing or incompatible QC sidechain declaration")?;
    ensure!(
        matches!(purpose, Purpose::Working)
            && Selector::declared(catalog, link.selector.model) == Some(link.selector)
            && source_allowed(catalog, link.source_model)
            && labels.contains(&link.source_address().as_str()),
        "sidechain requires the matching declared source and an existing connected QC session"
    );
    Ok(())
}

/// Only after validation of the exact active graph may the ordinary
/// unchanged controls be inspected in the original unassigned layout.
/// This projection is local and never sent to the device.
pub(super) fn inspection<'a>(draft: &Draft, bytes: &'a [u8]) -> Result<Cow<'a, [u8]>> {
    let Some(link) = Link::resolve(draft)? else {
        return Ok(Cow::Borrowed(bytes));
    };
    let state = link.inspect(bytes)?;
    ensure!(
        state.enabled == link.enabled,
        "QC sidechain differs from its approved source"
    );
    if state.enabled {
        Ok(Cow::Owned(state.set(bytes, false)))
    } else {
        Ok(Cow::Borrowed(bytes))
    }
}

/// Validate the complete active sidechain and locally mask just its two
/// flags and selector while running the ordinary shared control check.
/// Reapply the exact original link to the projected grid before comparing
/// readback. The only wire request is the approved control value.
pub(super) fn scalar(
    draft: &Draft,
    grid: &[u8],
    slot: Slot,
    model: u32,
    index: usize,
    value: f32,
) -> Result<Vec<u8>> {
    let project = |data: &[u8]| {
        compare::scalar_at(
            data,
            slot.row().into(),
            slot.column().into(),
            model,
            index,
            value,
        )
        .map(|(_, bytes)| bytes)
    };
    let Some(link) = Link::resolve(draft)?.filter(|link| link.enabled) else {
        return project(grid);
    };
    let state = link.inspect(grid)?;
    ensure!(
        state.enabled
            && slot.row() == 0
            && ((slot.column() == link.source && model == link.source_model)
                || (slot.column() == link.sink
                    && model == link.selector.model
                    && index != link.selector.index)),
        "unsupported QC control on an active sidechain"
    );
    let edited = project(&state.set(grid, false))?;
    let result = state.set(&edited, true);
    let after = link.inspect(&result)?;
    ensure!(
        after.enabled && after.set(&result, false) == edited,
        "QC control would change the active sidechain"
    );
    Ok(result)
}

pub(super) fn saved_route(draft: &Draft, bytes: &[u8]) -> Result<Option<Value>> {
    let Some(link) = Link::resolve(draft)? else {
        return Ok(None);
    };
    ensure!(
        link.selector.qualified_grid.is_none(),
        "a working-only QC sidechain qualification cannot authorize saving"
    );
    ensure!(
        link.inspect(bytes)?.enabled == link.enabled,
        "QC sidechain differs from the saved source"
    );
    Ok(Some(json!({
        "at":link.sink_address(),"model":link.selector.model,"control":"sidechain",
        "value":link.describe(link.enabled),"upstream_cell":link.source_address(),
        "upstream_model":link.source_model,"selector_index":link.selector.index,"dynamic_menu_verified":true,
        "source_and_sink_checked":true,"matched_scenes":8
    })))
}

pub(super) fn status(draft: &Draft, bytes: &[u8], result: &mut Value) -> Result<()> {
    if let Some(link) = Link::resolve(draft)? {
        let checked = link.inspect(bytes)?;
        ensure!(
            checked.enabled == link.enabled,
            "reported QC sidechain source changed"
        );
        result["working"][link.sink_address()]["sidechain"] = link.describe(checked.enabled).into();
    }
    Ok(())
}

pub(super) fn plan(
    next: &Draft,
    current: &[u8],
    steps: &mut Vec<Step>,
    changes: &mut Vec<Value>,
) -> Result<Option<Value>> {
    let Some(link) = Link::resolve(next)? else {
        return Ok(None);
    };
    let state = link.inspect(current)?;
    ensure!(
        steps.is_empty()
            || (!state.enabled && !link.enabled)
            || (state.enabled
                && link.enabled
                && steps.iter().all(|step| matches!(
                    step,
                    Step::Edit((_, Key::Numeric(_, None)), Raw::Number(_))
                ))),
        "review the QC sidechain separately. Only shared numeric edits can keep the active source"
    );
    ensure!(
        link.selector.qualified_grid.is_none() || steps.is_empty(),
        "a qualified QC sidechain can only change the exact selector"
    );
    let step = link.change(&state);
    let changed = step.is_some();
    if let Some(step) = step {
        steps.push(step);
        changes.push(
            json!({"at":link.sink_address(),"model":link.selector.model,"control":"sidechain",
            "before":link.describe(state.enabled),"after":link.describe(link.enabled)}),
        );
    }
    Ok(Some(
        json!({"at":link.sink_address(),"model":link.selector.model,"source":link.describe(link.enabled),
        "changes_source":changed,"dynamic_menu_verified":true,"menu_entries":15,"source_and_sink_checked":true}),
    ))
}
