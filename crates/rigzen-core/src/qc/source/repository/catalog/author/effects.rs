//! Hidden delay dynamics and reverb controls. Only an exact v19 trial
//! authorizes its two measured positions. No menu, scale or edit permission
//! follows from an insertion alone.
use super::{extended::Extended, verification::Probe, *};

impl Catalog {
    pub(super) fn effect_probes(&self, id: u32) -> Result<Vec<Probe>> {
        let rules = &RULES.effects;
        let layout = rules
            .models
            .get(&id)
            .context("no hidden effect profile for this block")?;
        let index = &self.0.definitions;
        let entry = index
            .models
            .get(&id)
            .context("missing QC delay or reverb")?;
        let mut parents = vec![];
        let fields = index.layout(id, &mut parents)?;
        ensure!(
            matches!(id / 1000, 6 | 8)
                && entry.category == id / 1000
                && entry.metadata.is_empty()
                && models::model(id).is_none()
                && fields.len() == layout.count
                && parents == layout.parent.as_slice()
                && entry.plugin.zip(entry.sku).map(|(a, b)| [a, b]) == layout.package
                && parents
                    .iter()
                    .all(|parent| index.models[parent].plugin.is_none()
                        && parent / 1000 == entry.category),
            "unreviewed QC effect layout or plugin"
        );
        let linked = linked_scene_fields(&fields)?;
        // Reverse edges can be declared on another control, including
        // a hidden one that the session never exposes.
        for field in &fields {
            for attr in ["toggleOn", "toggleOff"] {
                if let Some(list) = field.fields.get(attr) {
                    for raw in list.split(',') {
                        let i = raw.parse::<usize>()?;
                        ensure!(
                            i < fields.len()
                                && raw == i.to_string()
                                && !layout.controls.contains_key(&i),
                            "dependent QC effect setting"
                        );
                    }
                }
            }
        }
        let mut probes = vec![];
        let mut keys = BTreeSet::new();
        for (&i, &(rule, default)) in &layout.controls {
            let shape = rules
                .shapes
                .get(rule)
                .context("missing effect control profile")?;
            let p = *fields.get(i).context("missing hidden QC control")?;
            let mut attrs = p.fields.clone();
            let position = attrs.remove("displayPos");
            ensure!(
                p.name == shape.name
                    && p.kind == shape.kind
                    && !linked.contains(&i)
                    && position
                        .is_none_or(|s| s.parse::<usize>().is_ok_and(|n| n.to_string() == s))
                    && attrs.remove("hidden").as_deref() == Some("true")
                    && attrs == shape.fields,
                "hidden effect declaration changed on model {id} at {i}"
            );
            let declared = p
                .default
                .as_deref()
                .context("missing effect default")?
                .trim()
                .parse::<f64>()?;
            let number = |key: &str| -> Result<f64> {
                Ok(attrs.get(key).context("missing effect bound")?.parse()?)
            };
            let min = number("min")?;
            let max = number("max")?;
            let display = shape.test;
            ensure!(
                declared == default
                    && (min..=max).contains(&declared)
                    && (min..=max).contains(&display)
                    && declared != display
                    && (!attrs.contains_key("max_string") || (display < max && declared < max)),
                "unsafe or unchanged QC effect test on {id} at {i}"
            );
            let mut probe = if p.kind == "float" {
                let unit = attrs.get("units").context("missing effect units")?;
                let skew = match attrs.get("skew").map(String::as_str) {
                    None | Some("LIN_SKEW") => 1.,
                    Some(v) => v.parse::<f64>()?,
                };
                // Factory insertions compute a single-precision ratio.
                // The profile records which exponent precision was observed.
                let exponent = if shape.decimal_skew {
                    skew
                } else {
                    f64::from(skew as f32)
                };
                let initial = (declared as f32 - min as f32) / (max as f32 - min as f32);
                let expected = f64::from(initial).powf(exponent) as f32;
                let target = ((display - min) / (max - min)).powf(skew) as f32;
                ensure!(
                    (0.0..=1.0).contains(&expected)
                        && (0.0..=1.0).contains(&target)
                        && expected != target,
                    "invalid QC effect pair"
                );
                Probe {
                    index: i,
                    key: format!("{} ({unit})", p.name),
                    unit: unit.clone(),
                    declared,
                    display,
                    expected,
                    target,
                    measured_start: Some(expected),
                    gate: None,
                    second_gate: None,
                    extended: Some(Extended {
                        labels: vec![],
                        mode: None,
                        from: json!(declared),
                        to: json!(display),
                    }),
                }
            } else {
                let labels = attrs
                    .get("stepNames")
                    .context("missing hidden QC effect choices")?;
                let mode = Probe::choice(
                    i,
                    p.name.clone(),
                    labels.split(',').map(|s| json!(s)).collect(),
                    None,
                    declared,
                    0,
                )
                .context("invalid hidden QC mode")?;
                ensure!(mode.display == display, "unsupported QC mode pair");
                mode
            };
            probe.measured_start = Some(probe.expected);
            ensure!(
                keys.insert(probe.key.clone()),
                "ambiguous hidden QC effect control"
            );
            probes.push(probe);
        }
        ensure!(!probes.is_empty(), "empty hidden effect trial");
        Ok(probes)
    }

    pub(in crate::qc) fn effects_trial(&self, id: u32) -> Result<Trial> {
        let mut trial = self.trial(id)?;
        trial.probes = self.effect_probes(id)?;
        trial.bypass_test = false;
        Ok(trial)
    }

    pub(in crate::qc) fn record_effects(&mut self, trials: &[Trial]) {
        self.6.effects.extend(trials.iter().map(|t| t.id));
    }
    pub(super) fn effects_verified(&self, id: u32) -> bool {
        self.6.effects.contains(&id)
    }
}

impl Probe {
    pub(super) fn effect_default(&self, value: &Value) -> Result<bool> {
        let extra = self
            .extended
            .as_ref()
            .context("missing QC effect endpoints")?;
        let same = |v: &Value| v == value || v.as_f64().is_some_and(|n| value.as_f64() == Some(n));
        ensure!(
            same(&extra.from) || same(&extra.to),
            "use either measured shared setting {} or {} for {}",
            extra.from,
            extra.to,
            self.key
        );
        Ok(same(&extra.from))
    }
}

impl Spec<'_> {
    pub(super) fn describe_effects(&self, row: &mut Value) -> Result<()> {
        if self.effects.is_empty() {
            return Ok(());
        }
        row["editable"] = (row["editable"]
            .as_u64()
            .context("missing QC editable count")?
            + self.effects.len() as u64)
            .into();
        row["hidden_effects"] =
            json!({"scope":"shared","measured_values_only":true,"audio_verified":false});
        if let Some(controls) = row["controls"].as_array_mut() {
            for p in &self.effects {
                let extra = p.extended.as_ref().context("missing hidden QC test")?;
                controls.push(json!({"index":p.index,"key":p.key,"shared":true,"scenes":false,"hidden":true,
                    "shared_write_observed":true,"catalog_default":extra.from,"audio_verified":false,
                    "domain":{"kind":"choice","unit":p.unit,"choices":[extra.from,extra.to]}}));
            }
            controls.sort_by_key(|f| f["index"].as_u64());
        }
        Ok(())
    }
}
