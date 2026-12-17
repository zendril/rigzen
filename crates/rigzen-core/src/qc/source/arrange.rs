//! An arrangement can reuse a checked cell, never its preset-wide links.
//! Layout codes are an expected result of QC placement. Never calculate,
//! transfer to the device, or silently retain them for a different layout.
use super::*;
use crate::qc::models;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Change {
    copy: Option<CopyFrom>,
    replace: Option<u32>,
    remove: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CopyFrom {
    preset: String,
    cell: String,
    id: u32,
}

fn free_block(d: &Definition, r: usize, c: usize) -> Result<()> {
    ensure!(
        !d.stomps
            .assignments
            .iter()
            .any(|a| a.row as usize == r && a.column as usize == c),
        "stomp-bound cell"
    );
    if let Some(cell) = &d.rows[r].cells[c] {
        let m = &cell.model;
        ensure!(
            m.sidechain_sink != Some(true) && m.sidechain_source != Some(true),
            "sidechain connection"
        );
        ensure!(
            m.parameters.iter().all(|p| p.expression.is_none())
                && m.expression_bypass_info.is_empty()
                && m.bypass_expression.len() <= 1
                && m.bypass_expression.iter().all(states::unassigned),
            "expression or bypass binding"
        );
    }
    Ok(())
}

fn profile(d: &Definition) -> bool {
    let f = &d.firmware;
    [&f.created, &f.modified, &f.oldest_compatible]
        .iter()
        .all(|s| s.as_str() == crate::firmware::COROS)
        && d.installation_layout_gaps().is_empty()
}

fn signature(d: &Definition) -> Result<String> {
    let model = |m: &Model| {
        (
            m.id,
            m.parameters.len(),
            m.sidechain_source,
            m.sidechain_sink,
        )
    };
    let rows = d
        .rows
        .iter()
        .map(|r| {
            let grid = r
                .cells
                .iter()
                .map(|b| b.as_ref().map(|b| model(&b.model)))
                .collect::<Vec<_>>();
            (
                r.input_port,
                r.output_port,
                &r.split_points,
                &r.split_bypass,
                &r.mix_bypass,
                model(&r.input),
                model(&r.output),
                r.splitter.as_ref().map(model),
                r.combined_splitter.as_ref().map(model),
                r.mixer.as_ref().map(model),
                grid,
            )
        })
        .collect::<Vec<_>>();
    Ok(crate::digest(&serde_json::to_vec(&(
        "rigzen.qc-placement.v1",
        &d.firmware,
        d.recompile_codes,
        d.side_chain_follow_exists,
        d.migration_flag,
        model(&d.tempo_program),
        rows,
    ))?))
}

impl Definition {
    pub(crate) fn arrange(
        &self,
        library: &BTreeMap<String, Definition>,
        name: String,
        blocks: BTreeMap<String, Change>,
    ) -> Result<(Option<Definition>, Value)> {
        ensure!(
            profile(self) && install::trace(self)["status"] == "traced",
            "arrangement needs a recognized QC routing and firmware layout"
        );
        ensure!(
            !name.trim().is_empty()
                && name.len() <= 32
                && !name.chars().any(char::is_control)
                && !library
                    .values()
                    .any(|q| q.name.trim().to_lowercase() == name.trim().to_lowercase()),
            "choose a new, distinct QC name of at most 32 bytes"
        );
        ensure!(
            (1..=32).contains(&blocks.len()),
            "expected one to 32 grid changes"
        );
        let mut target = self.clone();
        target.name = name;
        let mut changes = BTreeMap::new();
        for (at, edit) in blocks {
            let (r, c) = grid_address(&at)?;
            free_block(self, r, c).with_context(|| format!("cannot change {at}"))?;
            let destination = &mut target.rows[r].cells[c];
            let existing = destination.as_ref().map(|v| v.model.id);
            match (edit.copy, edit.replace, edit.remove) {
                (None, None, Some(id)) if existing == Some(id) => {
                    *destination = None;
                    changes.insert(at, json!({"removed":id}));
                }
                (Some(part), expected, None) if existing == expected => {
                    let donor = library.get(&part.preset).context("unknown source preset")?;
                    ensure!(
                        profile(donor),
                        "source block needs a compatible QC firmware layout"
                    );
                    let (rr, cc) = grid_address(&part.cell)?;
                    free_block(donor, rr, cc).with_context(|| {
                        format!("cannot take {} from {}", part.cell, part.preset)
                    })?;
                    let incoming = donor.rows[rr].cells[cc]
                        .as_ref()
                        .context("empty source cell")?;
                    ensure!(
                        incoming.model.id == part.id
                            && models::model(part.id).is_some_and(|m| m.role == models::Role::Cell),
                        "unexpected source model for {at}"
                    );
                    ensure!(
                        serde_json::to_value(&destination)? != serde_json::to_value(incoming)?,
                        "identical source block at {at}"
                    );
                    *destination = Some(incoming.clone());
                    changes.insert(at,json!({"replaced":existing,"model":part.id,"preset":part.preset,"cell":part.cell}));
                }
                _ => bail!(
                    "use copy for a vacant {at}, replace with the current model for an occupied cell, or remove the exact model"
                ),
            }
        }
        ensure!(
            target
                .rows
                .iter()
                .flat_map(|r| r.cells.iter())
                .any(Option::is_some),
            "arrangement would empty the whole grid"
        );
        let route = install::trace(&target);
        let grid = signature(&target)?;
        let mut matches = BTreeMap::new();
        for (key, d) in library {
            if profile(d) && signature(d)? == grid {
                matches.insert(key, d.layout_codes);
            }
        }
        let expectations = matches.values().copied().collect::<BTreeSet<_>>();
        let mut blockers = vec![];
        if route["status"] != "traced" {
            blockers.push("unresolved_routing");
        }
        match expectations.len() {
            0 => blockers.push("unobserved_qc_layout"),
            1 => target.layout_codes = *expectations.first().unwrap(),
            _ => blockers.push("ambiguous_qc_layout"),
        };
        let report = json!({"changes":changes,"placement_sha256":grid,
            "matching_layout_presets":matches.keys().collect::<Vec<_>>(),"distinct_layout_codes":expectations.len(),
            "routing":route["profile"],"routing_issues":route["issues"],"layout_blockers":blockers,
            "can_compile":blockers.is_empty(),"layout_verified_on_device":false,
            "device_must_supply_layout":true});
        Ok((blockers.is_empty().then_some(target), report))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn changes(data: Value) -> Result<BTreeMap<String, Change>> {
        Ok(serde_json::from_value(data)?)
    }
    #[test]
    fn placement_requires_agreement_on_codes_and_positions_and_preserves_other_fields() -> Result<()>
    {
        let base = example_preset()?;
        let mut reference = base.clone();
        reference.rows[0].cells[3] = base.rows[2].cells[2].clone();
        reference.layout_codes = [77, 11];
        // This is only a layout reference. Its controls must not replace
        // the original block settings.
        reference.rows[0].cells[3].as_mut().unwrap().bypass = States::Shared(true);
        let mut library = BTreeMap::from([("base".to_string(), base.clone())]);
        let add = || changes(json!({"R1C4":{"copy":{"preset":"base","cell":"R3C3","id":1181}}}));
        let (none, review) = base.arrange(&library, "New".into(), add()?)?;
        assert!(none.is_none());
        assert_eq!(review["layout_blockers"], json!(["unobserved_qc_layout"]));
        library.insert("matches".into(), reference.clone());
        let (bound, receipt) = base.arrange(&library, "New".into(), add()?)?;
        let mut expected = base.clone();
        expected.name = "New".into();
        expected.rows[0].cells[3] = base.rows[2].cells[2].clone();
        expected.layout_codes = [77, 11];
        assert_eq!(bound.unwrap().encode()?, expected.encode()?);
        assert_eq!(receipt["matching_layout_presets"], json!(["matches"]));
        let remove = changes(json!({"R1C4":{"remove":1181}}))?;
        let (back, _) = expected.arrange(&library, "Another".into(), remove)?;
        let mut back = back.unwrap();
        back.name.clone_from(&base.name);
        assert_eq!(back.encode()?, base.encode()?);
        let mut second = reference.clone();
        second.layout_codes = [78, 11];
        library.insert("other".into(), second);
        let (none, review) = base.arrange(&library, "New".into(), add()?)?;
        assert!(none.is_none());
        assert_eq!(review["layout_blockers"], json!(["ambiguous_qc_layout"]));
        for patch in [
            json!({"R1C4":{"copy":{"preset":"base","cell":"R1C2","id":46}}}),
            json!({"R1C2":{"remove":46}}),
            json!({"R1C4":{"copy":{"preset":"missing","cell":"R3C3","id":1181}}}),
            json!({"R1C4":{"copy":{"preset":"base","cell":"R3C3","id":1183}}}),
            json!({"R4C4":{"copy":{"preset":"base","cell":"R3C3","id":1181}}}),
            json!({"R4C4":{"remove":1181}}),
            json!({"R1C4":{"replace":46,"copy":{"preset":"base","cell":"R3C3","id":1181}}}),
        ] {
            assert!(
                base.arrange(&library, "New".into(), changes(patch)?)
                    .is_err()
            );
        }
        let mut alternate = base.clone();
        alternate.rows[2].cells[2]
            .as_mut()
            .unwrap()
            .model
            .sidechain_sink = Some(true);
        library.insert("base".into(), alternate);
        assert!(base.arrange(&library, "New".into(), add()?).is_err());
        alternate = base.clone();
        alternate.rows[2].cells[2]
            .as_mut()
            .unwrap()
            .model
            .parameters[0]
            .expression = Some(Expression {
            expression: Some(1),
            ..plain_expression()
        });
        library.insert("base".into(), alternate);
        assert!(base.arrange(&library, "New".into(), add()?).is_err());
        alternate = base.clone();
        alternate.firmware.created = "0.0.1".into();
        library.insert("base".into(), alternate);
        assert!(base.arrange(&library, "New".into(), add()?).is_err());
        Ok(())
    }
}
