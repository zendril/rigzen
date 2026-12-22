//! Five hidden room settings on reviewed factory plugin cabinets and
//! Lite IR loaders. An exact v17 exchange is evidence for two settings
//! per control on this unit. It does not test any audible room response.
use super::*;
use crate::qc::{
    preset::{Block, ParamValue},
    wire::catalog_compare,
};

pub(in super::super) struct Setting<'a> {
    pub field: Field<'a>,
    pub probe: Probe,
}

impl Setting<'_> {
    pub fn accepts(&self, value: &Value) -> Result<()> {
        self.field.domain.validate(value)?;
        let e = self
            .probe
            .extended
            .as_ref()
            .context("missing QC room endpoints")?;
        ensure!(
            value == &e.from
                || value == &e.to
                || value
                    .as_f64()
                    .is_some_and(|n| Some(n) == e.from.as_f64() || Some(n) == e.to.as_f64()),
            "use a verified QC hidden room setting, {} or {}",
            e.from,
            e.to
        );
        Ok(())
    }
}

fn declared(
    p: &Parameter,
    name: &str,
    kind: &str,
    default: u32,
    replaces: Option<usize>,
    attrs: &[(&str, String)],
) -> Result<()> {
    ensure!(
        p.name == name
            && p.kind == kind
            && p.default.as_deref() == Some(default.to_string().as_str())
            && p.replace == replaces.map(|i| i.to_string())
            && p.fields.len() == attrs.len()
            && attrs.iter().all(|(k, v)| p.fields.get(*k) == Some(v)),
        "unexpected hidden room declaration for {name}"
    );
    Ok(())
}

impl Catalog {
    pub(in super::super) fn room_fields(&self, id: u32) -> Result<Vec<Setting<'_>>> {
        let rules = &RULES.cabinet.hidden_room;
        let index = &self.0.definitions;
        let entry = index.models.get(&id).context("unknown QC room model")?;
        let mut parents = Vec::new();
        let p = index.layout(id, &mut parents)?;
        ensure!(
            entry.metadata.is_empty() && entry.category == id / 1000,
            "unexpected QC room model"
        );
        let loader = rules.lite_loaders.contains(&id);
        let (start, mix, size, overridden) = if loader {
            ensure!(
                entry.category == 29
                    && p.len() == 24
                    && parents.is_empty()
                    && entry.plugin.is_none()
                    && entry.sku.is_none()
                    && RULES.loader(id)?.kind == crate::qc::assets::Kind::Ir
                    && [
                        (2, "IR PATH"),
                        (10, "IR PATH"),
                        (22, "IR NAME"),
                        (23, "IR NAME")
                    ]
                    .into_iter()
                    .all(|(i, name)| p[i].name == name
                        && p[i].kind == "string"
                        && p[i].default.as_deref() == Some("")),
                "unexpected Lite IR loader layout"
            );
            (rules.loader_start, 0, &RULES.cabinet.ir_size, false)
        } else {
            fields(index, id)?;
            let parent = rules
                .parents
                .iter()
                .find(|r| parents == [r.id] && r.id / 1000 == entry.category)
                .context("unexpected QC room parent")?;
            let root = &index.models[&parent.id];
            let pkg = rules
                .plugins
                .iter()
                .find(|pkg| pkg.ids.contains(&id))
                .context("unknown QC room plugin")?;
            let mode = &rules.mode;
            ensure!(
                p.len() == 31
                    && root.category == entry.category
                    && root.parent.is_none()
                    && root.metadata.len() == 1
                    && root.metadata.get("hidden").is_some_and(|s| s == "true")
                    && root.plugin == Some(parent.plugin)
                    && root.sku == Some(parent.sku)
                    && entry.plugin == Some(pkg.plugin)
                    && entry.sku == Some(pkg.sku)
                    && p[mode.index].name == mode.name
                    && p[mode.index].kind == mode.kind
                    && p[mode.index].default.as_deref() == Some(mode.default)
                    && p[mode.index].replace.is_none()
                    && p[mode.index].fields == mode.fields,
                "unexpected QC room plugin, dependency or mode"
            );
            let size = if pkg.room_size {
                &rules.size_override
            } else {
                &rules.size
            };
            (rules.cabinet_start, parent.mix, size, pkg.room_size)
        };
        ensure!(
            start + rules.numeric.len() == size.index,
            "invalid QC room span"
        );
        // Hidden fields have no dependency attributes. Check reverse edges
        // from the rest of the layout as well before treating them as shared.
        for v in &p {
            for name in ["toggleOn", "toggleOff", "linkedSceneMode"] {
                if let Some(list) = v.fields.get(name) {
                    for token in list.split(',') {
                        let address = token.parse::<usize>().context("invalid room dependency")?;
                        ensure!(
                            address < p.len()
                                && token == address.to_string()
                                && !(start..=size.index).contains(&address),
                            "linked QC room control"
                        );
                    }
                }
            }
        }
        let mut settings = Vec::new();
        for (offset, r) in rules.numeric.iter().enumerate() {
            let i = start + offset;
            let default = match offset {
                0 => mix,
                3 if loader => rules.loader_low_pass,
                _ => r.default,
            };
            let mut attrs = vec![
                ("hidden", "true".into()),
                ("min", r.min.to_string()),
                ("max", r.max.to_string()),
                ("steps", r.steps.to_string()),
                ("units", r.unit.into()),
            ];
            if let Some(skew) = r.skew {
                attrs.push(("skew", skew.to_string()));
            }
            declared(p[i], r.name, "float", default, None, &attrs)?;
            // The QC encodes the profile exponent in single precision.
            // Pin all five exact insertion floats before any change.
            let domain = Domain::Continuous {
                min: r.min.into(),
                max: r.max.into(),
                unit: r.unit,
                integer: true,
                steps: Some(r.steps),
                increment: None,
                curve: Curve::Power {
                    skew: f64::from(r.skew.unwrap_or(1.)),
                },
            };
            let key = format!("{} ({})", r.name, r.unit);
            let from = json!(default);
            let to = json!(r.test);
            let expected = domain.validate(&from)?.context("missing room default")? as f32;
            let target = domain.validate(&to)?.context("missing room test")? as f32;
            ensure!(expected != target, "unchanged QC room trial");
            let probe = Probe {
                index: i,
                key: key.clone(),
                unit: r.unit.into(),
                declared: default.into(),
                display: r.test.into(),
                expected,
                target,
                measured_start: Some(expected),
                gate: None,
                second_gate: None,
                extended: Some(Extended {
                    labels: vec![],
                    mode: None,
                    from,
                    to,
                }),
            };
            settings.push(Setting {
                field: field(p[i], i, key, domain),
                probe,
            });
        }
        let i = size.index;
        declared(
            p[i],
            size.name,
            size.kind,
            size.default.into(),
            overridden.then_some(i),
            &[
                ("hidden", "true".into()),
                ("min", "0".into()),
                ("max", "2".into()),
                ("steps", "3".into()),
                ("stepNames", size.labels.into()),
                ("units", String::new()),
            ],
        )?;
        let choices: Vec<_> = size.labels.split(',').collect();
        let mut probe = Probe::choice(
            i,
            size.name.into(),
            choices.iter().map(|c| json!(c)).collect(),
            None,
            size.default.into(),
            0,
        )
        .context("invalid QC room size")?;
        probe.measured_start = Some(probe.expected);
        settings.push(Setting {
            field: field(
                p[i],
                i,
                size.name.into(),
                Domain::Choice { choices, base: 0 },
            ),
            probe,
        });
        Ok(settings)
    }

    pub(in crate::qc) fn room_trial(&self, id: u32) -> Result<Trial> {
        let mut trial = self.trial(id)?;
        trial.probes = self.room_fields(id)?.into_iter().map(|v| v.probe).collect();
        trial.bypass_test = false;
        trial.hidden_room = true;
        Ok(trial)
    }
    pub(in crate::qc) fn record_room_trials(&mut self, trials: &[Trial]) {
        self.6.hidden_rooms.extend(trials.iter().map(|t| t.id));
    }
    pub(in super::super) fn room_verified(&self, id: u32) -> bool {
        self.6.hidden_rooms.contains(&id)
    }
}

impl Trial {
    pub(in crate::qc) fn synthetic_room(&self, block: &mut Block) {
        if !self.hidden_room {
            return;
        }
        let rules = &RULES.cabinet.hidden_room;
        if rules.lite_loaders.contains(&self.id) {
            for i in [2, 10, 22, 23] {
                block.params[i]
                    .param_values
                    .fill(ParamValue::from_text(String::new()));
            }
        } else {
            block.params[rules.mode.index]
                .param_values
                .fill(ParamValue::from_float(0.));
        }
    }

    pub(in crate::qc) fn check_room(
        &self,
        data: &[u8],
        row: usize,
        column: usize,
        insertion: bool,
    ) -> Result<()> {
        if !self.hidden_room {
            return Ok(());
        }
        let rules = &RULES.cabinet.hidden_room;
        if rules.lite_loaders.contains(&self.id) {
            if insertion {
                for i in [2, 10, 22, 23] {
                    let (_, same) = catalog_compare::project_selector(
                        data,
                        row,
                        column.try_into()?,
                        self.id,
                        i,
                        ParamValue::from_text(String::new()),
                        true,
                    )?;
                    ensure!(same == data, "expected an empty Lite IR loader");
                }
            }
        } else {
            let mode = catalog_compare::numeric_table(
                data,
                row,
                column,
                self.id,
                rules.mode.index,
                false,
            )?;
            mode.require_shared(data)?;
            ensure!(mode.values[0].to_bits() == 0, "QC room plugin mode changed");
        }
        Ok(())
    }
}

impl Spec<'_> {
    pub(in super::super) fn describe_room(&self, row: &mut Value) -> Result<()> {
        if self.room.is_empty() {
            return Ok(());
        }
        row["editable"] = (row["editable"]
            .as_u64()
            .context("missing QC control count")?
            + self.room.len() as u64)
            .into();
        row["hidden_room"] =
            json!({"scope":"shared","measured_values_only":true,"audio_verified":false});
        if let Some(controls) = row["controls"].as_array_mut() {
            for setting in &self.room {
                let field = &setting.field;
                let mut item = json!(field);
                let e = setting
                    .probe
                    .extended
                    .as_ref()
                    .context("missing room endpoints")?;
                item["hidden"] = true.into();
                item["shared_write_observed"] = true.into();
                item["audio_verified"] = false.into();
                item["declaration"] = item["domain"].take();
                item["domain"] =
                    json!({"kind":"choice","choices":[e.from,e.to],"unit":setting.probe.unit});
                if self.generated() {
                    controls.push(item);
                } else {
                    controls[field.index] = item;
                }
            }
            if self.generated() {
                controls.sort_by_key(|f| f["index"].as_u64());
            }
        }
        Ok(())
    }
}
