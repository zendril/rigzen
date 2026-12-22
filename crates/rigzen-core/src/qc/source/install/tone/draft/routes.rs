//! Signal flow in catalog drafts. Both row pairs can split independently.
//! A split never connects to a different pair's mixer.
use super::*;

/// A cell source must feed the sink along the declared audio path. Across
/// rows of a split, only a common input or a common output qualifies.
fn upstream(doc: &Document, source: &str, sink: &str) -> Result<bool> {
    let (sr, sc) = grid_address(source)?;
    let (tr, tc) = grid_address(sink)?;
    if sr / 2 != tr / 2 {
        return Ok(sr < tr && doc.linked());
    }
    if sc >= tc || sr == tr {
        return Ok(sc < tc);
    }
    let span = doc
        .split_at(u8::try_from(sr.min(tr))?)
        .context("missing QC branch")?;
    Ok(if sr < tr {
        sc + 1 < usize::from(span.split)
    } else {
        tc >= usize::from(span.merge)
    })
}

pub(super) fn check_sidechains(doc: &Document, catalog: &Catalog) -> Result<()> {
    for (sink, block) in &doc.blocks {
        let Some(source) = &block.sidechain else {
            continue;
        };
        let labels = catalog
            .sidechain_sources(block.id)
            .with_context(|| format!("{sink} has no supported dynamic QC sidechain source menu"))?;
        ensure!(
            labels.contains(&source.as_str()),
            "unknown QC sidechain source for {sink}. Check declared_sources in tone models"
        );
        if matches!(source.as_bytes(), [b'R', b'0'..=b'9', ..]) {
            ensure!(
                doc.blocks.contains_key(source) && upstream(doc, source, sink)?,
                "sidechain source {source} must be an earlier block feeding {sink}"
            );
        }
    }
    Ok(())
}

pub(super) fn edit(doc: &mut Document, edit: &crate::source::Adjustment) -> Result<()> {
    ensure!(edit.scene.is_none(), "QC routing is shared across scenes");
    if edit.control == "sidechain" {
        let b = doc
            .blocks
            .get_mut(&edit.at)
            .context("choose an existing QC sidechain block")?;
        if edit.value == json!({"inherit":true}) {
            ensure!(b.sidechain.take().is_some(), "no explicit QC sidechain");
        } else {
            b.sidechain = Some(
                edit.value
                    .as_str()
                    .context("use a QC sidechain source name")?
                    .to_owned(),
            );
        }
        return Ok(());
    }
    let p = match edit.at.as_str() {
        "R1.parallel" => &mut doc.parallel_r1,
        "R3.parallel" => &mut doc.parallel,
        _ => anyhow::bail!("choose R1.parallel or R3.parallel"),
    }
    .as_mut()
    .context("add a parallel span and both branches in a complete QC definition first")?;
    let column =
        serde_json::from_value(edit.value.clone()).context("use a one-based QC column number")?;
    match edit.control.as_str() {
        "split" => p.split = column,
        "merge" => p.merge = column,
        _ => anyhow::bail!("choose split or merge for a QC parallel span"),
    }
    Ok(())
}

impl Draft {
    pub(super) fn describe_connections(&self, report: &mut Value) {
        let mut sidechains = vec![];
        let mut external = vec![];
        let mut jacks: BTreeMap<String, Vec<&str>> = BTreeMap::new();
        for ((at, block), model) in self.doc.blocks.iter().zip(&self.signal) {
            if let Some(source) = &block.sidechain {
                sidechains.push(json!({"at":at,"source":source,
                    "connected_revision_candidate":crate::tone::catalog_session::sidechain_candidate(self),
                    "connected_edit":false,"dynamic_menu_verified":false}));
            }
            if model["external_io_required"] != true {
                continue;
            }
            let mut item = json!({"at":at, "model":block.model, "wiring_verified":false});
            if let Some((sends, returns)) =
                Catalog::external_jacks(block.id, block.model.as_deref().unwrap_or_default())
            {
                for (group, ports) in [("sends", sends), ("returns", returns)] {
                    item[group] = json!(ports);
                    for port in ports {
                        jacks.entry(format!("{group}.{port}")).or_default().push(at);
                    }
                }
            }
            external.push(item);
        }
        if !sidechains.is_empty() {
            report["sidechains"] = json!(sidechains);
        }
        if !external.is_empty() {
            jacks.retain(|_, users| users.len() > 1);
            report["external_io"] = json!(external);
            report["shared_jacks"] = json!(jacks);
        }
    }

    pub(in crate::qc::source::install::tone) fn route(&self) -> &'static str {
        match (self.doc.parallel_r1, self.doc.parallel, self.doc.linked()) {
            (Some(_), Some(_), _) => "linked_dual_parallel",
            (Some(_), None, true) => "parallel_linked",
            (Some(_), None, false) => "parallel",
            (None, Some(_), _) => "linked_parallel",
            (None, None, true) => "linked_serial",
            (None, None, false) => "single_row",
        }
    }

    pub(in crate::qc::source::install::tone) fn changes_routing(&self, next: &Self) -> bool {
        self.doc.linked() != next.doc.linked() || !self.doc.splits().eq(next.doc.splits())
    }

    // A retirement changes exactly one occupied address and its own route.
    // A direct complete-definition revision follows the same rules as tone_chain.
    pub(in crate::qc::source::install::tone) fn check_retirement(&self, next: &Self) -> Result<()> {
        let at = self
            .doc
            .blocks
            .keys()
            .find(|k| !next.doc.blocks.contains_key(*k))
            .context("choose one final QC block to remove with its route")?;
        let mut expected = self.doc.clone();
        expected.retire(at, self.doc.linked() && !next.doc.linked())?;
        ensure!(
            expected == next.doc && self.library == next.library,
            "retire one QC route without changing other blocks or settings"
        );
        Ok(())
    }

    pub(in crate::qc::source::install::tone) fn check_route_revision(
        &self,
        next: &Self,
    ) -> Result<()> {
        self.check_retained(next)?;
        ensure!(
            (!self.doc.linked() || next.doc.linked())
                && self
                    .doc
                    .splits()
                    .all(|(r, _)| next.doc.splits().any(|(n, _)| n == r)),
            "keep the existing QC link and both branches of every split"
        );
        Ok(())
    }

    pub(in crate::qc::source::install::tone) fn describe_route(
        &self,
        report: &mut Value,
    ) -> Result<()> {
        report["routing"] = self.route().into();
        let dual = self.doc.parallel_r1.is_some() && self.doc.parallel.is_some();
        for (row, p) in self.doc.splits() {
            let field = if row == 0 { "parallel_r1" } else { "parallel" };
            report[field] = json!(p);
            let mut stage =
                json!({"common_input":[],"branch_a":[],"branch_b":[],"common_output":[]});
            let upper = usize::from(row);
            for at in self.doc.blocks.keys() {
                let (r, c) = grid_address(at)?;
                if dual && r / 2 != upper / 2 {
                    continue;
                }
                let key = if r == upper + 1 {
                    "branch_b"
                } else if r < upper || (r == upper && c + 1 < usize::from(p.split)) {
                    "common_input"
                } else if r == upper && c < usize::from(p.merge) {
                    "branch_a"
                } else {
                    "common_output"
                };
                stage[key]
                    .as_array_mut()
                    .context("missing QC signal path")?
                    .push(json!(at));
            }
            if dual {
                report["stages"][field] = stage;
            } else {
                for key in ["common_input", "branch_a", "branch_b", "common_output"] {
                    report[key] = stage[key].take();
                }
            }
        }
        Ok(())
    }
}

impl Document {
    pub(in crate::qc::source::install::tone) fn retire(
        &mut self,
        at: &str,
        unlink: bool,
    ) -> Result<()> {
        let (row, _) = grid_address(at)?;
        ensure!(
            self.blocks.contains_key(at) && self.blocks.len() > 1,
            "choose an existing final QC block and keep at least one other block"
        );
        let prefix = format!("R{}C", row + 1);
        ensure!(
            self.blocks
                .keys()
                .filter(|key| key.starts_with(&prefix))
                .count()
                == 1,
            "the retiring QC row must have exactly one model"
        );
        if unlink {
            ensure!(
                row == 2
                    && self.parallel.is_none()
                    && !self.blocks.keys().any(|k| k.starts_with("R4")),
                "unlink only the last R3 model after collapsing its split"
            );
            ensure!(
                !self
                    .lanes
                    .keys()
                    .any(|key| key.starts_with("R3.") || key.starts_with("R4.")),
                "keep the QC link while its lanes have explicit settings"
            );
        } else {
            ensure!(
                matches!(row, 1 | 3) && self.split_at((row - 1) as u8).is_some(),
                "collapse only the last lower model on an existing QC split"
            );
            ensure!(
                !self.lanes.contains_key(&format!("R{row}.mixer")),
                "keep the QC split while its mixer has explicit settings"
            );
            if row == 1 {
                self.parallel_r1 = None;
            } else {
                self.parallel = None;
            }
        }
        self.blocks.remove(at);
        Ok(())
    }
}
