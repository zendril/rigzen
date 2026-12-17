//! Small, typed changes to a validated standalone definition. A scene map
//! can expand a supported shared value, never flatten existing scene data.
use super::*;
use crate::qc::models;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Changes {
    name: Option<String>,
    #[serde(default)]
    scenes: BTreeMap<char, String>,
    #[serde(default)]
    blocks: BTreeMap<String, Block>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Block {
    id: u32,
    #[serde(default)]
    controls: BTreeMap<String, Value>,
    bypass: Option<Value>,
    latch: Option<char>,
}

// A partial table on a shared control starts with eight copies of the original
// setting. No scene can acquire a different value by omission.
fn revise<T: Clone>(
    current: &mut States<T>,
    update: Value,
    assignable: bool,
    parse: impl Fn(Value) -> Result<T>,
) -> Result<()> {
    if update.is_object() {
        let values: BTreeMap<char, Value> = serde_json::from_value(update)?;
        ensure!(
            !values.is_empty() && values.keys().all(|s| SCENES.contains(s)),
            "use one or more scene letters A through H"
        );
        if let States::Shared(original) = current {
            ensure!(assignable, "unsupported new scene assignment");
            *current = States::Scenes(SCENES.into_iter().map(|s| (s, original.clone())).collect());
        }
        let States::Scenes(table) = current else {
            unreachable!()
        };
        for (scene, value) in values {
            *table.get_mut(&scene).context("missing scene")? = parse(value)?;
        }
    } else {
        let States::Shared(old) = current else {
            anyhow::bail!("a scene-assigned control requires a scene map");
        };
        *old = parse(update)?;
    }
    Ok(())
}

fn revise_controls(
    owner: &str,
    model: &mut Model,
    changes: BTreeMap<String, Value>,
    switches: &BTreeSet<String>,
) -> Result<()> {
    let id = model.id;
    for (key, value) in changes {
        let p = model
            .parameters
            .iter_mut()
            .find(|p| author::setting_key(id, p.index) == key)
            .with_context(|| format!("unknown QC control {owner}.{key}"))?;
        let c = models::control(id, p.index).context("unregistered QC field")?;
        let switch = switches.contains(&format!("{owner}.param[{}]", p.index));
        ensure!(
            p.expression.is_none() && (c.range().is_some() || switch),
            "protected QC field {owner}.{key}"
        );
        let assign =
            c.build && c.condition.is_none() && (c.range().is_some() || c.switch_edit(true));
        revise(&mut p.values, value, assign, |v| {
            parameter_in(id, p.index, &v)?;
            Ok(v)
        })
        .with_context(|| format!("invalid QC control {owner}.{key}"))?;
    }
    Ok(())
}

impl Definition {
    fn latch(&mut self, r: usize, c: usize, letter: char) -> Result<()> {
        let switch = SCENES
            .iter()
            .position(|s| *s == letter)
            .context("use a footswitch A through H")? as u32;
        ensure!(
            self.midi.general.is_empty() && self.midi.general_v2.is_empty(),
            "cannot separate general MIDI from a stomp"
        );
        let (row, column) = (r as u32, c as u32);
        let s = &mut self.stomps;
        ensure!(
            !s.labels.contains_key(&switch)
                && !s.single_labels.contains_key(&switch)
                && !s.momentary.contains_key(&switch),
            "footswitch already configured"
        );
        let bound = s
            .assignments
            .iter()
            .filter(|a| a.stomp_index == switch || (a.row, a.column) == (row, column))
            .collect::<Vec<_>>();
        match bound.as_slice() {
            [] => s.assignments.push(Stomp {
                row,
                column,
                stomp_index: switch,
                kind: Some(0),
            }),
            [a] if (a.row, a.column, a.stomp_index, a.kind) == (row, column, switch, Some(0)) => {}
            _ => anyhow::bail!("footswitch or cell already in use"),
        }
        // An explicitly requested latch can also fill an omitted mode on
        // the very same single primary assignment. Never infer that mode.
        s.momentary.insert(switch, false);
        Ok(())
    }

    pub(crate) fn vary(&mut self, change: Changes) -> Result<()> {
        ensure!(
            change.name.is_some() || !change.scenes.is_empty() || !change.blocks.is_empty(),
            "empty QC variation"
        );
        if let Some(name) = change.name {
            ensure!(
                !name.trim().is_empty() && name.len() <= 32 && !name.chars().any(char::is_control),
                "invalid QC name"
            );
            self.name = name;
        }
        for (scene, label) in change.scenes {
            ensure!(
                label.len() <= 32 && !label.chars().any(char::is_control),
                "invalid QC scene label"
            );
            self.scenes
                .get_mut(&scene)
                .context("unknown QC scene")?
                .label = label;
        }
        let mut editable = BTreeSet::new();
        self.visit_states(|k, _, _, _, _| {
            editable.insert(k.to_owned());
            Ok(())
        })?;
        for (owner, block) in change.blocks {
            ensure!(
                !block.controls.is_empty() || block.bypass.is_some() || block.latch.is_some(),
                "empty QC block variation"
            );
            let [b'R', r @ b'1'..=b'4', b'C', c @ b'1'..=b'8'] = *owner.as_bytes() else {
                anyhow::bail!("expected a QC grid address such as R1C2");
            };
            let (r, c) = (usize::from(r - b'1'), usize::from(c - b'1'));
            let cell = self.rows[r].cells[c]
                .as_mut()
                .with_context(|| format!("empty QC cell {owner}"))?;
            let id = cell.model.id;
            ensure!(
                id == block.id
                    && models::model(id).is_some_and(|m| m.role == models::Role::Cell)
                    && models::fields(id)
                        .is_some_and(|fields| cell.model.parameters.len() == fields.len() + 1),
                "QC model or layout changed at {owner}"
            );
            revise_controls(&owner, &mut cell.model, block.controls, &editable)?;
            if let Some(v) = block.bypass {
                ensure!(
                    editable.contains(&format!("{owner}.bypass")),
                    "protected QC bypass {owner}"
                );
                revise(&mut cell.bypass, v, models::bypass(id).is_some(), |v| {
                    v.as_bool().context("expected a bypass boolean")
                })?;
            }
            if let Some(letter) = block.latch {
                ensure!(
                    cell.model.expression_bypass_info.is_empty()
                        && cell.model.bypass_expression.len() <= 1
                        && cell
                            .model
                            .bypass_expression
                            .iter()
                            .all(super::states::unassigned),
                    "expression assigned to bypass"
                );
                self.latch(r, c, letter)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_latch_only_fills_an_unassigned_or_matching_unambiguous_primary() -> Result<()> {
        let mut d = example_preset()?;
        let original = d.encode()?;
        assert!(d.latch(0, 1, 'C').is_err());
        assert!(d.latch(0, 1, 'B').is_err());
        assert!(d.latch(2, 2, 'C').is_err());
        assert_eq!(d.encode()?, original);
        d.stomps.labels.clear();
        d.stomps.momentary.clear();
        let missing = d.encode()?;
        let mut grouped = d.clone();
        grouped.stomps.assignments.push(Stomp {
            row: 2,
            column: 2,
            stomp_index: 2,
            kind: Some(1),
        });
        assert!(grouped.latch(0, 1, 'C').is_err());
        d.latch(0, 1, 'C')?;
        let reread = Definition::read(&d.encode()?)?;
        assert_eq!(reread.stomps.assignments.len(), 1);
        assert_eq!(reread.stomps.momentary.get(&2), Some(&false));
        d.latch(2, 2, 'H')?;
        let mut reread = Definition::read(&d.encode()?)?;
        assert_eq!(reread.stomps.assignments.len(), 2);
        assert_eq!(reread.stomps.momentary.remove(&7), Some(false));
        reread.stomps.assignments.pop();
        reread.stomps.momentary.clear();
        assert_eq!(reread.encode()?, missing);
        Ok(())
    }
}
