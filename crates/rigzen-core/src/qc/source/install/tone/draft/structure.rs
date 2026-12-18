//! A diff between complete, validated offline definitions. These rows
//! describe musical edits and cannot be sent to a device.
use super::*;

pub(super) fn check_files(old: &Draft, next: &Draft) -> Result<()> {
    if next.library.is_none() {
        for (at, block) in &next.doc.blocks {
            if block.assets.is_empty() {
                continue;
            }
            let prior = &old.doc.blocks;
            let unchanged = match prior.get(at).filter(|b| b.id == block.id) {
                Some(b) => b.assets == block.assets,
                None => {
                    let matches = || prior.values().filter(|b| b.id == block.id);
                    matches().next().is_none() || matches().any(|b| b.assets == block.assets)
                }
            };
            ensure!(
                unchanged,
                "file changes require a compatible local QC library"
            );
        }
    }
    Ok(())
}

#[derive(serde::Serialize)]
#[serde(tag = "operation", rename_all = "snake_case")]
enum Change<'a> {
    Move {
        from: &'a str,
        to: &'a str,
        id: u32,
    },
    Replace {
        at: &'a str,
        before: u32,
        after: u32,
    },
    Remove {
        at: &'a str,
        id: u32,
    },
    Insert {
        at: &'a str,
        id: u32,
    },
}

fn changes<'a>(previous: Option<&'a Document>, next: &'a Draft) -> Vec<Change<'a>> {
    let mut removed = BTreeMap::new();
    let mut added = BTreeMap::new();
    if let Some(old) = previous {
        for (at, block) in &old.blocks {
            if next.doc.blocks.get(at).is_none_or(|b| b.id != block.id) {
                removed.insert(at, block.id);
            }
        }
    }
    for (at, block) in &next.doc.blocks {
        if previous
            .and_then(|old| old.blocks.get(at))
            .is_none_or(|b| b.id != block.id)
        {
            added.insert(at, block.id);
        }
    }
    // A move has a unique source and destination. When several copies
    // could have moved, report the actual cell differences instead.
    let mut changes = vec![];
    let mut moved = BTreeSet::new();
    for (&from, &id) in &removed {
        let mut candidates = added.iter().filter(|(_, n)| **n == id);
        if let Some((&to, _)) = candidates.next()
            && candidates.next().is_none()
            && removed.values().filter(|&&n| n == id).count() == 1
        {
            changes.push(Change::Move { from, to, id });
            moved.insert(from);
            added.remove(to);
        }
    }
    for (at, before) in removed {
        if moved.contains(at) {
            continue;
        }
        changes.push(match added.remove(at) {
            Some(after) => Change::Replace { at, before, after },
            None => Change::Remove { at, id: before },
        });
    }
    for (at, id) in added {
        changes.push(Change::Insert { at, id });
    }
    changes
}

impl Draft {
    /// Use the same interpretation as the offline proposal, including
    /// ambiguity when several copies of a model changed positions.
    pub(in crate::qc::source::install::tone) fn check_retained(&self, next: &Draft) -> Result<()> {
        for change in changes(Some(&self.doc), next) {
            let problem = match change {
                Change::Move { from, to, id } => format!("move model {id} from {from} to {to}"),
                Change::Replace { at, before, after } => {
                    format!("replace model {before} at {at} with model {after}")
                }
                Change::Remove { at, id } => format!("remove model {id} at {at}"),
                Change::Insert { .. } => continue,
            };
            anyhow::bail!(
                "A connected QC session cannot {problem}. Keep existing models in place. Use tone chain (CLI) or tone_chain (MCP) on the accepted definition for an offline proposal."
            );
        }
        Ok(())
    }
}

pub(super) fn review(report: &mut Value, previous: Option<&Document>, next: &Draft) {
    let changes = changes(previous, next);
    let added: BTreeSet<_> = changes
        .iter()
        .filter_map(|change| match change {
            Change::Insert { at, .. } => Some(*at),
            _ => None,
        })
        .collect();
    report["placement"] = json!(
        next.signal
            .iter()
            .filter(|b| b["at"].as_str().is_some_and(|at| added.contains(at)))
            .collect::<Vec<_>>()
    );
    report["insertions"] = added.len().into();
    report["structural_changes"] = json!(changes);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::qc::source::repository::tests::{loader_catalog, verification_catalog};

    fn draft(cat: &Catalog, blocks: Value) -> Result<Draft> {
        Draft::parse(
            &serde_json::to_vec(&json!({
                "format":"rigzen.tone","version":1,"name":"Row","blocks":blocks
            }))?,
            cat,
        )
    }

    #[test]
    fn preview_and_apply_complete_row_edits_without_device_access() -> Result<()> {
        let cat = Catalog::from_target(&verification_catalog())?;
        let mut grid = DraftGrid::default();
        grid.apply(
            &draft(&cat, json!({"R1C1":{"id":37},"R1C3":{"id":38}}))?,
            None,
        )?;
        let before = grid.snapshot()?;
        let moved = draft(&cat, json!({"R1C2":{"id":37},"R1C3":{"id":38}}))?;
        let review = grid.preview(&moved)?;
        assert_eq!(
            review["structural_changes"],
            json!([{"operation":"move","from":"R1C1","to":"R1C2","id":37}])
        );
        assert_eq!(review["insertions"], 0);
        assert_eq!(review["device_access"], false);
        assert_eq!(grid.snapshot()?, before);
        let id = review["preview_id"].as_str();
        grid.apply(&moved, id)?;
        let replaced = draft(&cat, json!({"R1C2":{"id":38},"R1C3":{"id":38}}))?;
        assert!(grid.apply(&replaced, id).is_err());
        let report = grid.apply(&replaced, None)?;
        assert_eq!(
            report["structural_changes"],
            json!([{"operation":"replace","at":"R1C2","before":37,"after":38}])
        );
        let reduced = draft(&cat, json!({"R1C3":{"id":38}}))?;
        let report = grid.apply(&reduced, None)?;
        assert_eq!(
            report["structural_changes"],
            json!([{"operation":"remove","at":"R1C2","id":38}])
        );
        let mut restored = DraftGrid::restore(&grid.snapshot()?, &cat)?;
        let repeat = restored.apply(&reduced, None)?;
        assert_eq!(repeat["revision"], 4);
        assert_eq!(repeat["request_count"], 0);
        assert_eq!(repeat["structural_changes"], json!([]));
        assert_eq!(restored.save(&reduced, &cat)?["saved_on_device"], false);
        Ok(())
    }

    #[test]
    fn duplicates_are_not_guessed_and_moves_cannot_swap_unbound_files() -> Result<()> {
        let cat = Catalog::from_target(&verification_catalog())?;
        let mut grid = DraftGrid::default();
        grid.apply(
            &draft(&cat, json!({"R1C1":{"id":37},"R1C2":{"id":37}}))?,
            None,
        )?;
        let moved = draft(&cat, json!({"R1C3":{"id":37},"R1C4":{"id":37}}))?;
        let review = grid.preview(&moved)?;
        assert_eq!(review["insertions"], 2);
        assert_eq!(review["structural_changes"].as_array().unwrap().len(), 4);
        assert_eq!(review["structural_changes"][0]["operation"], "remove");
        let cat = Catalog::from_target(&loader_catalog())?;
        let mut grid = DraftGrid::default();
        grid.apply(
            &draft(&cat, json!({"R1C1":{"id":14000,"assets":["First"]}}))?,
            None,
        )?;
        let changed = draft(&cat, json!({"R1C2":{"id":14000,"assets":["Second"]}}))?;
        assert!(grid.preview(&changed).is_err());
        let moved = draft(&cat, json!({"R1C2":{"id":14000,"assets":["First"]}}))?;
        assert_eq!(
            grid.preview(&moved)?["structural_changes"][0]["operation"],
            "move"
        );
        Ok(())
    }
}
