//! Resolve names only against the same target and, for loaders, the same
//! private inventory. Never resolve library keys or raw addresses from YAML.
use super::*;

pub(super) struct Binding {
    pub draft: Draft,
    pub blocks: BTreeMap<u8, Trial>,
    pub controls: BTreeMap<u8, SessionControls>,
    pub library: Option<AssetLibrary>,
}

#[derive(Clone, Copy)]
pub(super) enum Purpose {
    Working,
    Rehearsal,
}

impl Binding {
    pub fn new(draft: &Draft, catalog: &Catalog, purpose: Purpose) -> Result<Self> {
        let checked = Draft::parse(&serde_json::to_vec(&draft.doc)?, catalog)?;
        ensure!(
            checked.id()? == draft.id()? && checked.library == draft.library,
            "catalog tone or local library binding changed. Check the definition again"
        );
        let mut blocks = BTreeMap::new();
        let mut controls = BTreeMap::new();
        let mut needs_library = false;
        for (col, (id, values, bypass, assets)) in draft.isolated_settings()? {
            let mut all = catalog.trial(id)?;
            let scope = catalog.session_controls(&all)?;
            ensure!(
                matches!(purpose, Purpose::Rehearsal) || !scope.requires_trial,
                "model {id} requires a completed --evidence model trial on this QC"
            );
            ensure!(
                bypass.is_none() || scope.bypass,
                "unsupported shared bypass for QC model {id}"
            );
            for key in values.keys() {
                ensure!(
                    scope.numeric.contains_key(key),
                    "unsupported catalog session control {id} {key}. Use a shared numeric key from tone models"
                );
            }
            let requested = catalog.requested_trial(id, &values, None)?;
            // Keep every eligible observed field for three-way comparison,
            // including settings not yet overridden by the definition.
            all.probes.retain(|p| scope.numeric.contains_key(&p.key));
            for p in &mut all.probes {
                p.measured_start = scope.numeric[&p.key].observed;
                if let Some(setting) = requested.probes.iter().find(|q| q.index == p.index) {
                    p.target = setting.target;
                    p.display = setting.display;
                }
            }
            all.bypass = bypass;
            needs_library |= catalog.bind_assets(&mut all, &assets)? > 0;
            for selection in &all.assets {
                // Check the real maximum selector ID size before selecting a
                // slot. Never truncate the display name to fit one report.
                sparse::asset(16383, 0, col, &selection.fields()[0])?;
            }
            blocks.insert(col, all);
            controls.insert(col, scope);
        }
        let library = if needs_library {
            Some(
                catalog
                    .library()
                    .context("missing local QC library")?
                    .clone(),
            )
        } else {
            None
        };
        Ok(Self {
            draft: checked,
            blocks,
            controls,
            library,
        })
    }

    pub fn continuation(&self, draft: &Draft, catalog: &Catalog, purpose: Purpose) -> Result<Self> {
        let next = Self::new(draft, catalog, purpose)?;
        ensure!(
            next.grid() == self.grid()
                && next.draft.doc.name == self.draft.doc.name
                && next.draft.doc.catalog_sha256 == self.draft.doc.catalog_sha256
                && self.controls == next.controls
                && self.library == next.library,
            "keep the same QC name, catalog, measured defaults, library and model positions"
        );
        Ok(next)
    }

    pub fn grid(&self) -> BTreeMap<String, u32> {
        self.blocks.iter().map(|(&c, t)| (at(c), t.id)).collect()
    }

    pub fn requested(&self, defaults: &Settings) -> Settings {
        let mut values = defaults.clone();
        for (&col, block) in &self.blocks {
            let doc = &self.draft.doc.blocks[&at(col)];
            for (channel, file) in block.assets.iter().enumerate() {
                values.insert((col, Key::File(channel)), Raw::File(Some(file.clone())));
            }
            if let Some(bypass) = block.bypass {
                values.insert((col, Key::Bypass), Raw::Bypass(bypass));
            }
            for p in &block.probes {
                if doc.controls.contains_key(&p.key) {
                    values.insert(
                        (col, Key::Numeric(p.key.clone())),
                        Raw::Number(p.target.to_bits()),
                    );
                }
            }
        }
        values
    }

    pub fn inspect(&self, bytes: &[u8], insertion: bool) -> Result<Settings> {
        let mut values = BTreeMap::new();
        for (&column, block) in &self.blocks {
            for (channel, selector) in block.assets.iter().enumerate() {
                let key = &selector.fields()[0];
                let (old, _) = compare::selector_at(bytes, 0, column, key, insertion)?;
                let file = if insertion {
                    for companion in selector.fields().iter().skip(1) {
                        compare::selector_at(bytes, 0, column, companion, true)?;
                    }
                    None
                } else {
                    let known = self
                        .library
                        .as_ref()
                        .context("missing QC library")?
                        .identify(block.id, channel, &old)?;
                    for field in known.fields() {
                        ensure!(
                            compare::selector_at(bytes, 0, column, &field, false)?.1 == bytes,
                            "mismatched QC file key and name"
                        );
                    }
                    Some(known)
                };
                values.insert((column, Key::File(channel)), Raw::File(file));
            }
            if self.controls[&column].bypass {
                let value = compare::bypass_at(bytes, 0, column, block.id)?.0;
                values.insert((column, Key::Bypass), Raw::Bypass(value));
            }
            for probe in &block.probes {
                let (raw, _) = compare::scalar_at(
                    bytes,
                    0,
                    column.into(),
                    block.id,
                    probe.index,
                    probe.target,
                )?;
                if insertion {
                    ensure!(
                        probe.measured_start.map_or_else(
                            || (raw - probe.expected).abs() <= 0.000002,
                            |value| raw.to_bits() == value.to_bits()
                        ),
                        "QC insertion differs at {} {} on model {}",
                        at(column),
                        probe.key,
                        block.id
                    );
                }
                values.insert(
                    (column, Key::Numeric(probe.key.clone())),
                    Raw::Number(raw.to_bits()),
                );
            }
        }
        Ok(values)
    }

    fn display(&self, (col, key): &Addressed, value: &Raw) -> Value {
        match (key, value) {
            (Key::Numeric(name), Raw::Number(bits)) => {
                json!(self.controls[col].numeric[name].display(f32::from_bits(*bits)))
            }
            (Key::Bypass, Raw::Bypass(value)) => json!(value),
            (Key::File(_), Raw::File(file)) => json!(file.as_ref().map(Selection::name)),
            _ => Value::Null,
        }
    }

    pub fn describe(&self, values: &Settings) -> Value {
        let mut result = json!({});
        for (&c, t) in &self.blocks {
            result[at(c)] =
                json!({"id":t.id,"controls":{},"assets":vec![Value::Null;t.assets.len()]});
        }
        for (address @ (column, key), value) in values {
            let block = &mut result[at(*column)];
            let display = self.display(address, value);
            match key {
                Key::Numeric(k) => block["controls"][k] = display,
                Key::Bypass => block["bypass"] = display,
                Key::File(i) => block["assets"][*i] = display,
            }
        }
        result
    }

    pub fn difference(
        &self,
        address @ (column, key): &Addressed,
        prior: &Raw,
        actual: &Raw,
        next: &Raw,
    ) -> Value {
        let mut row = json!({"at":at(*column),"model":self.blocks[column].id,
            "previous":self.display(address,prior),"before":self.display(address,actual),
            "after":self.display(address,next)});
        match key {
            Key::Numeric(name) => {
                row["control"] = json!(name);
                row["unit"] = json!(self.controls[column].numeric[name].unit);
            }
            Key::Bypass => row["control"] = "bypass".into(),
            Key::File(channel) => {
                row["control"] = "assets".into();
                row["channel"] = json!(channel + 1);
            }
        }
        row
    }

    pub fn adoption(
        &self,
        catalog: &Catalog,
        edited: &Settings,
        requested: &Settings,
    ) -> Result<String> {
        let mut doc = self.draft.doc.clone();
        for (address @ (column, key), raw) in edited {
            if raw == &requested[address] {
                continue;
            }
            let block = doc
                .blocks
                .get_mut(&at(*column))
                .context("missing manual QC model")?;
            let value = self.display(address, raw);
            ensure!(
                !value.is_null(),
                "manual control has no exact display representation"
            );
            match key {
                Key::Numeric(name) => {
                    block.controls.insert(name.clone(), value);
                }
                Key::Bypass => block.bypass = Some(value),
                Key::File(channel) => block.assets[*channel] = serde_json::from_value(value)?,
            }
        }
        let proposal = Draft::parse(&serde_json::to_vec(&doc)?, catalog)?;
        let next = self.continuation(&proposal, catalog, Purpose::Working)?;
        ensure!(
            next.requested(requested) == *edited,
            "manual QC settings would round differently"
        );
        proposal.yaml()
    }
}

pub(super) fn at(column: u8) -> String {
    format!("R1C{}", column + 1)
}
