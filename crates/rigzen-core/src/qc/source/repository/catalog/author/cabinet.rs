//! A cabinet has two independent mic channels. The repeated "bypass"
//! fields never address block bypass. Resolve the symbolic dB curve only
//! on this layout, outside every historical numeric and switch sweep.
use super::super::{super::Parameter, domain::Curve};
use super::{extended::Extended, verification::Probe, *};

pub(super) mod room;

fn level() -> Option<Domain<'static>> {
    let r = &RULES.cabinet;
    Some(Domain::Continuous {
        min: models::constant(COROS, r.min_symbol)?,
        max: models::constant(COROS, r.max_symbol)?,
        unit: "dB",
        integer: false,
        steps: None,
        increment: None,
        curve: Curve::Power { skew: r.skew },
    })
}

fn level_key(i: usize) -> String {
    format!("LEVEL [{i}] (dB)")
}

pub(super) fn working_db(value: &Value) -> Result<()> {
    let [lo, hi] = RULES.cabinet.working_db.map(f64::from);
    ensure!(
        value.as_f64().is_some_and(|db| (lo..=hi).contains(&db)),
        "use a microphone level from {lo} through {hi} dB"
    );
    Ok(())
}

fn field<'a>(p: &'a Parameter, index: usize, key: String, domain: Domain<'a>) -> Field<'a> {
    Field {
        index,
        key,
        domain,
        catalog_default: p.default.as_deref(),
        shared: true,
        scenes: false,
        requires: None,
        requires_all: vec![],
        requires_one_of: None,
        draft_only: None,
    }
}

fn ir_size<'a>(p: &[&'a Parameter], id: u32) -> Result<Field<'a>> {
    let r = &RULES.cabinet.ir_size;
    ensure!(
        RULES.loader(id)?.kind == crate::qc::assets::Kind::Ir
            && p.len() == 24
            && [2, 10]
                .iter()
                .all(|&i| p[i].name == "IR PATH" && p[i].kind == "string")
            && [22, 23]
                .iter()
                .all(|&i| p[i].name == "IR NAME" && p[i].kind == "string"),
        "unrecognized IR loader layout"
    );
    let size = p[r.index];
    let domain = Domain::parse(size).context("IR room size must be visible")?;
    ensure!(
        size.name == r.name
            && size.kind == r.kind
            && size.replace.is_none()
            && size.fields.len() == 5
            && size.fields.get("stepNames").is_some_and(|v| v == r.labels)
            && size.fields.get("units").is_some_and(String::is_empty)
            && size.default.as_deref().and_then(|v| v.parse::<u8>().ok()) == Some(r.default)
            && matches!(domain, Domain::Choice { base: 0, .. }),
        "unrecognized IR room size"
    );
    Ok(field(size, r.index, r.name.into(), domain))
}

fn fields(index: &Index, id: u32) -> Result<Vec<Field<'_>>> {
    let model = index.models.get(&id).context("missing QC cabinet")?;
    let mut parents = vec![];
    let p = index.layout(id, &mut parents)?;
    let category = model.category;
    ensure!(
        model.metadata.is_empty() && id / 1000 == category,
        "unexpected QC cabinet role"
    );
    if category == 29 {
        return Ok(vec![ir_size(&p, id)?]);
    }
    let r = &RULES.cabinet;
    let room = r.room_switches.iter().find(|v| v.parameters == p.len());
    let plugin = !dependencies(index, id, &parents).is_empty();
    let registered = models::model(id).is_some();
    ensure!(
        matches!(category, 12 | 32)
            && ((!plugin && p.len() == 21) || (plugin && room.is_some()))
            && (!registered || models::factory_cabinet(id))
            && p[p.len() - 2..]
                .iter()
                .all(|v| v.name == "IR NAME" && v.kind == "string"),
        "unexpected QC cabinet layout for {id}"
    );
    let mut fields = Vec::new();
    for channel in 0..2 {
        let b = r.mic_bypass_indices[channel];
        let i = r.mic_level_indices[channel];
        let pan = if category == 12 { "PAN" } else { "BALANCE" };
        let name = mic_bypass::KEYS[channel];
        ensure!(
            mic_bypass::declared(p[b])
                && [
                    ("ir selector", "string"),
                    ("LEVEL", "float"),
                    (pan, "float"),
                    ("DISTANCE", "float"),
                    ("POSITION", "float"),
                    ("phi", "switch"),
                    ("GRID MODE", "switch")
                ]
                .iter()
                .zip(&p[b + 1..b + 8])
                .all(|(&(key, kind), v)| v.name == key && v.kind == kind)
                && (!registered
                    || (crate::qc::source::author::setting_key(id, b) == name
                        && models::control(id, b).is_some_and(|c| c.build
                            && c.switch_edit(false)
                            && c.condition.is_none()))),
            "unexpected QC microphone channel at {b}"
        );
        let v = p[i];
        let attr = |key: &str| v.fields.get(key).map(String::as_str);
        ensure!(
            v.replace.is_none()
                && v.default.as_deref() == Some("0.0")
                && v.fields.len() == if plugin { 5 } else { 6 }
                && attr("min") == Some(r.min_symbol)
                && attr("max") == Some(r.max_symbol)
                && attr("min_string") == (!plugin).then_some("OFF")
                && attr("skew").and_then(|v| v.parse::<f64>().ok()) == Some(r.skew)
                && attr("displayPos") == Some(if channel == 0 { "2" } else { "6" })
                && attr("units") == Some("dB"),
            "unexpected QC microphone level at {i}"
        );
        fields.push(field(p[b], b, name.into(), Domain::Switch));
        fields.push(field(
            v,
            i,
            level_key(i),
            level().context("missing QC mic level bounds")?,
        ));
    }
    if let Some(room) = room {
        for (i, key) in [(room.left, "ROOM LEFT"), (room.right, "ROOM RIGHT")] {
            let v = p[i];
            ensure!(
                v.name == key
                    && v.replace.is_none()
                    && v.default.as_deref() == Some("0")
                    && v.fields.len() == 5
                    && v.fields.get("stepNames").is_some_and(|s| s == "Off,On")
                    && v.fields.get("units").is_some_and(String::is_empty)
                    && matches!(Domain::parse(v), Some(Domain::Switch))
                    && (!registered
                        || models::control(id, i)
                            .is_some_and(|c| c.name == key && c.build && c.condition.is_none())),
                "unexpected QC room switch at {i}"
            );
            fields.push(field(v, i, key.into(), Domain::Switch));
        }
    }
    Ok(fields)
}

fn probe(id: u32, f: Field<'_>) -> Result<Probe> {
    let declared = f
        .catalog_default
        .context("missing cabinet default")?
        .parse::<f64>()?;
    let index = f.index;
    let key = f.key;
    let mut p = match &f.domain {
        Domain::Switch => Probe::choice(
            index,
            key,
            vec![json!(false), json!(true)],
            None,
            declared,
            0,
        ),
        Domain::Choice { choices, base } => Probe::choice(
            index,
            key,
            choices.iter().map(|c| json!(c)).collect(),
            None,
            declared,
            *base,
        ),
        Domain::Continuous { .. } => {
            // A small cut at one mic. Use the full transfer curve, never
            // renormalize the narrower permitted working interval.
            // A new cabinet uses a single-precision ratio and exponent.
            // Keep the declared scale for authoring and the exact insertion
            // position for readback and restoration. Some factory mixes have
            // two independent channel defaults despite the common label.
            let Domain::Continuous {
                min,
                max,
                curve: Curve::Power { skew },
                ..
            } = &f.domain
            else {
                anyhow::bail!("invalid microphone transfer curve")
            };
            let rule = &RULES.cabinet;
            let channel = rule
                .mic_level_indices
                .iter()
                .position(|&i| i == index)
                .context("unknown microphone level channel")?;
            let ratio = ((declared - min) / (max - min)) as f32;
            let initial = rule.level_defaults.get(&id).map_or_else(
                || f64::from(ratio).powf(f64::from(*skew as f32)) as f32,
                |levels| levels[channel],
            );
            let display = if rule.level_defaults.contains_key(&id) {
                -5.
            } else {
                -1.
            };
            let from = json!(declared);
            let to = json!(display);
            working_db(&to)?;
            let raw = |v: &Value| -> Result<f32> {
                Ok(f.domain.validate(v)?.context("missing QC dB scale")? as f32)
            };
            ensure!(raw(&to)? < initial, "expected a microphone level cut");
            Some(Probe {
                index,
                key,
                unit: "dB".into(),
                declared,
                display,
                expected: raw(&from)?,
                target: raw(&to)?,
                measured_start: Some(initial),
                gate: None,
                second_gate: None,
                extended: Some(Extended {
                    labels: vec![],
                    mode: None,
                    from,
                    to,
                }),
            })
        }
    }
    .context("invalid QC cabinet test")?;
    // Validate the entire set on the fresh grid before touching a mic.
    p.measured_start.get_or_insert(p.expected);
    Ok(p)
}

impl Catalog {
    /// A declared factory pair is a potential verification target only.
    /// An IR loader or a similarly named string is never a factory menu.
    pub(crate) fn factory_selector(&self, id: u32, index: usize) -> bool {
        RULES.cabinet.factory_selector.indices.contains(&index) && self.exchange_mics(id).is_ok()
    }

    // Resolve the speaker and keys from this firmware and cabinet only.
    // A layout match alone grants no session access.
    pub(in crate::qc) fn exchange_mics(
        &self,
        id: u32,
    ) -> Result<BTreeMap<usize, crate::qc::catalog_mic::Menu>> {
        let index = &self.0.definitions;
        fields(index, id)?;
        let p = index.layout(id, &mut vec![])?;
        let selector = &RULES.cabinet.factory_selector;
        ensure!(
            matches!(id / 1000, 12 | 32),
            "expected a factory QC cabinet"
        );
        let key = |i: usize| -> Result<&str> {
            let v = p[i];
            ensure!(
                v.name == selector.name
                    && v.kind == selector.kind
                    && v.replace.as_deref() == Some(&i.to_string())
                    && v.fields == selector.fields,
                "unexpected factory selector declaration at {i}"
            );
            v.default
                .as_deref()
                .context("missing factory microphone default")
        };
        let [first, second] = selector.indices;
        crate::qc::catalog_mic::exchange(id, p.len(), [key(first)?, key(second)?])
    }

    pub(in crate::qc) fn cabinet_trial(&self, id: u32) -> Result<Trial> {
        let mut trial = self.trial(id)?;
        trial.probes = fields(&self.0.definitions, id)?
            .into_iter()
            .map(|field| probe(id, field))
            .collect::<Result<_>>()?;
        trial.bypass_test = false;
        Ok(trial)
    }

    pub(in crate::qc) fn record_cabinet_trials(&mut self, trials: &[Trial]) {
        self.6.cabinets.extend(trials.iter().map(|t| t.id));
    }

    pub(in crate::qc) fn cabinet_verified(&self, id: u32) -> bool {
        self.6.cabinets.contains(&id)
    }

    pub(super) fn cabinet_fields(&self, id: u32) -> Result<Vec<Field<'_>>> {
        fields(&self.0.definitions, id)
    }

    pub(super) fn cabinet_domain(
        &self,
        id: u32,
        index: usize,
        key: &str,
    ) -> Option<Domain<'static>> {
        if !self.cabinet_verified(id) {
            return None;
        }
        if RULES.cabinet.mic_level_indices.contains(&index) && key == level_key(index) {
            return level();
        }
        RULES
            .cabinet
            .mic_bypass_indices
            .iter()
            .zip(mic_bypass::KEYS)
            .any(|(&i, name)| i == index && name == key)
            .then_some(Domain::Switch)
    }
}

impl Spec<'_> {
    // Separate the catalog's observed shared controls from the original
    // registry validator. It must still protect native keys and scene tables.
    pub(in crate::qc) fn take_cabinet_settings(
        &self,
        controls: &mut BTreeMap<String, Value>,
    ) -> Result<BTreeMap<String, Value>> {
        let mut bound = BTreeMap::new();
        for room in &self.room {
            if let Some(value) = controls.remove(&room.field.key) {
                room.accepts(&value)?;
                bound.insert(room.field.key.clone(), value);
            }
        }
        for field in &self.cabinet {
            if let Some(value) = controls.remove(&field.key) {
                let check = |v: &Value| -> Result<()> {
                    field.domain.validate(v)?;
                    if matches!(field.domain, Domain::Continuous { .. }) {
                        working_db(v)?;
                    }
                    Ok(())
                };
                if field.scenes
                    && let Some(table) = value.as_object()
                {
                    ensure!(!table.is_empty(), "empty QC cabinet scene table");
                    for (letter, setting) in table {
                        crate::qc::sweep::scene_index(letter.parse()?)?;
                        check(setting)?;
                    }
                } else {
                    check(&value)?;
                }
                bound.insert(field.key.clone(), value);
            }
        }
        Ok(bound)
    }

    pub(super) fn describe_cabinet(&self, row: &mut Value) -> Result<()> {
        if self.cabinet.is_empty() {
            return Ok(());
        }
        let mut editable = row["editable"]
            .as_u64()
            .context("missing QC control count")?;
        for field in &self.cabinet {
            if !self.generated() && mic_bypass::KEYS.contains(&field.key.as_str()) {
                if field.scenes
                    && let Some(controls) = row["controls"].as_array_mut()
                {
                    controls[field.index]["scenes"] = true.into();
                }
                continue;
            }
            editable += 1;
            if let Some(controls) = row["controls"].as_array_mut() {
                let mut entry = json!(field);
                entry["shared_write_observed"] = true.into();
                if matches!(field.domain, Domain::Continuous { .. }) {
                    let [min, max] = RULES.cabinet.working_db;
                    // Discovery and inventory must advertise the accepted
                    // display interval, preserving the full conversion separately.
                    entry["transfer_curve"] = entry["domain"].take();
                    entry["domain"] = json!({"kind":"continuous","min":min,"max":max,
                        "integer":false,"unit":"dB"});
                    entry["working_level"] = json!({"key":field.key,"unit":"dB","min":min,"max":max,
                        "shared":true,"scenes":field.scenes,"scope":"catalog_session","hardware_range_verified":false});
                }
                if self.generated() {
                    controls.push(entry);
                } else {
                    controls[field.index] = entry;
                }
            }
        }
        if self.generated()
            && let Some(controls) = row["controls"].as_array_mut()
        {
            controls.sort_by_key(|f| f["index"].as_u64());
        }
        row["editable"] = editable.into();
        Ok(())
    }
}
