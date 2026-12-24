//! Resolve names only against the same target and, for loaders, the same
//! private inventory. Never resolve library keys or raw addresses from YAML.
use super::*;

/// Use the row-major grid index for private map keys. This keeps the
/// original row-one journal fingerprints. Only a decoded address goes
/// into a request or a readback comparison.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(transparent)]
pub(super) struct Slot(u8);

impl Slot {
    pub const STEREO: Self = Self(u8::MAX - 3);
    pub const FIRST_MIXER: Self = Self(u8::MAX - 2);
    pub const MIXER: Self = Self(u8::MAX - 1);
    pub const GLOBAL: Self = Self(u8::MAX);

    pub fn mixer(row: u8) -> Self {
        match row {
            0 => Self::FIRST_MIXER,
            2 => Self::MIXER,
            _ => unreachable!("a mixer belongs to the upper row of a QC pair"),
        }
    }

    pub fn is_mixer(self) -> bool {
        matches!(self, Self::FIRST_MIXER | Self::MIXER)
    }

    pub fn cell(row: u8, column: u8) -> Self {
        Self(row * 8 + column)
    }

    pub fn row(self) -> u8 {
        match self {
            Self::FIRST_MIXER => 0,
            Self::MIXER => 2,
            _ => self.0 / 8,
        }
    }
    pub fn column(self) -> u8 {
        self.0 % 8
    }

    pub fn address(self) -> Address {
        if self.is_mixer() {
            Address::Mixer { row: self.row() }
        } else {
            Address::Cell {
                row: self.row(),
                column: self.column(),
            }
        }
    }
}

pub(super) struct Binding {
    pub draft: Draft,
    /// True only on a route reconstructed from a full verified recall.
    pub reopened: bool,
    pub blocks: BTreeMap<Slot, Trial>,
    pub controls: BTreeMap<Slot, SessionControls>,
    pub coupled: coupled::Groups,
    pub microphones: microphones::Microphones,
    mixer: Settings,
    pub library: Option<AssetLibrary>,
    pub assignments: Vec<scenes::Assignment>,
}

#[derive(Clone, Copy)]
pub(super) enum Purpose {
    Working,
    Rehearsal,
}

impl Binding {
    pub fn new(draft: &Draft, catalog: &Catalog, purpose: Purpose) -> Result<Self> {
        ensure!(
            draft.doc.protected_plugins.is_empty(),
            "protected QC plugins require their original adopted visit"
        );
        ensure!(
            draft.doc.blocks.values().all(|b| b.sidechain.is_none()),
            "place and verify the QC blocks first, without an explicit sidechain"
        );
        ensure!(
            draft
                .doc
                .lanes
                .get(stereo::AT)
                .is_none_or(|lane| lane[stereo::KEY] == "Normal"),
            "start a QC stereo session with the explicit shared Normal selector"
        );
        Self::checked(draft, catalog, purpose)
    }
    pub(super) fn checked(draft: &Draft, catalog: &Catalog, purpose: Purpose) -> Result<Self> {
        let checked = Draft::parse(&serde_json::to_vec(&draft.doc)?, catalog)?;
        ensure!(
            checked.id()? == draft.id()? && checked.library == draft.library,
            "catalog tone or local library binding changed. Check the definition again"
        );
        let mut blocks = BTreeMap::new();
        let mut controls = BTreeMap::new();
        let mut coupled = coupled::Groups::default();
        let mut microphones = microphones::Microphones::default();
        let mut needs_library = false;
        let mut assignments = vec![];
        let mixer = lanes::bind(draft, catalog, &mut assignments)?;
        for (name, block) in &draft.doc.blocks {
            let (r, c) = crate::qc::source::grid_address(name)?;
            let col = Slot::cell(r.try_into()?, c.try_into()?);
            let id = block.id;
            let mut values = block
                .controls
                .iter()
                .filter(|(_, v)| !v.is_object())
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            let bypass = block.bypass.as_ref().and_then(Value::as_bool);
            let mut all = catalog.trial(id)?;
            let mut scope = catalog.session_controls(&all)?;
            ensure!(
                matches!(purpose, Purpose::Rehearsal) || !scope.requires_trial,
                "model {id} requires a completed --evidence model trial on this QC"
            );
            ensure!(
                bypass.is_none() || scope.bypass,
                "unsupported shared bypass for QC model {id}"
            );
            coupled.bind(catalog, col, id, &mut values)?;
            catalog.bind_session_values(&mut all, &scope, &values)?;
            if draft.doc.protected_plugins.is_empty() {
                microphones.bind(draft, catalog, col, &all)?;
                assignments.extend(scenes::Assignment::bind(draft, catalog, col, &scope)?);
            } else {
                ensure!(
                    all.plugin == (draft.doc.protected_plugins.get(name) == Some(&id))
                        && (!all.plugin || values.is_empty())
                        && coupled.scope.is_empty()
                        && values.keys().all(|key| scope
                            .numeric
                            .get(key)
                            .is_some_and(|s| s.measured_numeric())),
                    "unverified or protected QC plugin setting at {name}"
                );
                // Withhold every other field from working, manual and
                // requested settings. The entire grid stays byte-pinned.
                all.probes.retain(|p| values.contains_key(&p.key));
                scope.numeric.retain(|key, _| values.contains_key(key));
                scope.bypass = false;
            }
            all.bypass = bypass;
            needs_library |= catalog.bind_assets(&mut all, &block.assets)? > 0;
            for selection in &all.assets {
                // Check the real maximum selector ID size before selecting a
                // slot. Never truncate the display name to fit one report.
                sparse::asset(16383, col.row(), col.column(), &selection.fields()[0])?;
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
            reopened: false,
            mixer,
            blocks,
            controls,
            coupled,
            microphones,
            library,
            assignments,
        })
    }

    pub fn continuation(&self, draft: &Draft, catalog: &Catalog, purpose: Purpose) -> Result<Self> {
        ensure!(
            self.draft.doc.protected_plugins == draft.doc.protected_plugins,
            "keep the original protected QC plugin identities"
        );
        self.draft.check_retained(draft)?;
        sidechain::continuation(&self.draft, draft, catalog, purpose)?;
        ensure!(
            !self.reopened
                || draft
                    .sidechain_selector
                    .is_none_or(|s| s.qualified_grid.is_none()),
            "qualified sidechain edits require a new vacant session"
        );
        let mut next = Self::checked(draft, catalog, purpose)?;
        next.reopened = self.reopened;
        ensure!(
            self.stereo() == next.stereo()
                && !self.draft.changes_routing(&next.draft)
                && next.grid() == self.grid()
                && next.draft.doc.name == self.draft.doc.name
                && next.draft.doc.catalog_sha256 == self.draft.doc.catalog_sha256
                && self.controls == next.controls
                && self.coupled.scope == next.coupled.scope
                && self.microphones.menus == next.microphones.menus
                && self.library == next.library,
            "keep the same QC name, catalog, measured defaults, microphone menus, library and model positions"
        );
        ensure!(
            self.assignments.iter().all(|a| next.assigned(&a.key(None))),
            "keep assigned QC controls in scene scope"
        );
        Ok(next)
    }

    pub fn grid(&self) -> BTreeMap<String, u32> {
        self.blocks.iter().map(|(&c, t)| (at(c), t.id)).collect()
    }

    pub fn requested(&self, defaults: &Settings) -> Settings {
        let mut values = defaults.clone();
        values.extend(self.microphones.requested.clone());
        values.extend(self.coupled.requested.clone());
        values.extend(self.mixer.clone());
        for (&col, block) in &self.blocks {
            let doc = &self.draft.doc.blocks[&at(col)];
            for (channel, file) in block.assets.iter().enumerate() {
                values.insert((col, Key::File(channel)), Raw::File(Some(file.clone())));
            }
            if let Some(bypass) = block.bypass {
                values.insert((col, Key::Bypass(None)), Raw::Bypass(bypass));
            }
            for p in &block.probes {
                if doc.controls.get(&p.key).is_some_and(|v| !v.is_object()) {
                    values.insert(
                        (col, Key::Numeric(p.key.clone(), None)),
                        Raw::Number(p.target.to_bits()),
                    );
                }
            }
        }
        for table in &self.assignments {
            table.expand(&mut values);
            for (&scene, value) in &table.values {
                values.insert(table.key(Some(scene)), value.clone());
            }
        }
        for (&scene, name) in &self.draft.doc.scenes {
            values.insert(scenes::label(scene), Raw::Label(name.clone()));
        }
        values
    }

    pub fn inspect(&self, bytes: &[u8], insertion: bool) -> Result<Settings> {
        let controls = sidechain::inspection(&self.draft, bytes)?;
        let mut values = self.inspect_columns(&controls, insertion, |_| true)?;
        self.inspect_stereo(bytes, insertion, &mut values)?;
        if !insertion {
            self.check_branches(bytes, false)?;
        }
        if self.draft.doc.protected_plugins.is_empty() {
            scenes::read_labels(bytes, &mut values, !self.draft.doc.scenes.is_empty())?;
        } else {
            // Preserve every label in the original grid, outside the editable scope.
            scenes::read_labels(bytes, &mut Settings::new(), true)?;
        }
        Ok(values)
    }

    pub(super) fn inspect_columns(
        &self,
        bytes: &[u8],
        insertion: bool,
        includes: impl Fn(Slot) -> bool,
    ) -> Result<Settings> {
        let mut values = BTreeMap::new();
        for (&column, block) in &self.blocks {
            if !includes(column) || block.plugin && !self.draft.doc.protected_plugins.is_empty() {
                continue;
            }
            let (row, c) = (usize::from(column.row()), column.column());
            block.check_looper(bytes, row, c.into(), insertion)?;
            block.check_room(bytes, row, c.into(), insertion)?;
            self.coupled
                .inspect(column, bytes, insertion, &mut values)?;
            self.microphones
                .read(column, bytes, insertion, &mut values)?;
            for (channel, selector) in block.assets.iter().enumerate() {
                let key = &selector.fields()[0];
                let (old, _) = compare::selector_at(bytes, row, c, key, insertion)?;
                let file = if insertion {
                    for companion in selector.fields().iter().skip(1) {
                        compare::selector_at(bytes, row, c, companion, true)?;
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
                            compare::selector_at(bytes, row, c, &field, false)?.1 == bytes,
                            "mismatched QC file key and name"
                        );
                    }
                    Some(known)
                };
                values.insert((column, Key::File(channel)), Raw::File(file));
            }
            if self.controls[&column].bypass
                && (insertion || !self.assigned(&(column, Key::Bypass(None))))
            {
                let value = compare::bypass_at(bytes, row, c, block.id)?.0;
                let scope = &self.controls[&column];
                if insertion && (scope.inserted_bypassed || scope.generated_scene_bypass.is_some())
                {
                    ensure!(
                        value == scope.inserted_bypassed,
                        "QC insertion bypass differs from the approved initial state"
                    );
                }
                values.insert((column, Key::Bypass(None)), Raw::Bypass(value));
            }
            for probe in &block.probes {
                let key = (column, Key::Numeric(probe.key.clone(), None));
                if !insertion && self.assigned(&key) {
                    continue;
                }
                let (raw, _) =
                    compare::scalar_at(bytes, row, c.into(), block.id, probe.index, probe.target)?;
                self.controls[&column].numeric[&probe.key].check_step(raw)?;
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
                values.insert(key, Raw::Number(raw.to_bits()));
            }
        }
        for (r, _) in self.draft.doc.splits() {
            let slot = Slot::mixer(r);
            if includes(slot) && self.draft.doc.protected_plugins.is_empty() {
                self.read_mixer(slot, bytes, insertion, &mut values)?;
            }
        }
        if !insertion {
            for table in self.assignments.iter().filter(|a| includes(a.column)) {
                table.read(self, bytes, &mut values)?;
            }
        }
        Ok(values)
    }

    fn display(&self, (col, key): &Addressed, value: &Raw) -> Value {
        match (key, value) {
            (Key::Numeric(name, _), Raw::Number(bits)) if col.is_mixer() => {
                lanes::display(name, *bits)
            }
            (Key::Numeric(name, _), Raw::Number(bits)) => {
                self.controls[col].numeric[name].value(f32::from_bits(*bits))
            }
            (Key::Bypass(_), Raw::Bypass(value)) => json!(value),
            (Key::Label(_), Raw::Label(name)) => json!(name),
            (Key::Stereo, Raw::Stereo(split)) => json!(stereo::label(*split)),
            (Key::File(_), Raw::File(file)) => json!(file.as_ref().map(Selection::name)),
            (Key::Mic(_), Raw::Mic(key)) => json!({"key":key}),
            (Key::Multivoicer, Raw::Multivoicer(active)) => {
                self.coupled.display(*col, active.as_deref())
            }
            _ => Value::Null,
        }
    }

    pub fn describe(&self, values: &Settings) -> Value {
        let mut result = json!({});
        for (&c, t) in &self.blocks {
            result[at(c)] =
                json!({"id":t.id,"controls":{},"assets":vec![Value::Null;t.assets.len()]});
        }
        for (r, _) in self.draft.doc.splits() {
            result[at(Slot::mixer(r))] = json!({"id":lanes::id(),"controls":{}});
        }
        for (address @ (column, key), value) in values {
            let display = self.display(address, value);
            if let Key::Label(scene) = key {
                if self.has_scenes() {
                    result["scenes"][scene.to_string()] = display;
                }
                continue;
            }
            let block = &mut result[at(*column)];
            match key {
                Key::Stereo => *block = json!({"id":stereo::ID,"controls":{(stereo::KEY):display}}),
                Key::Numeric(k, None) => block["controls"][k] = display,
                Key::Numeric(k, Some(s)) => block["controls"][k][s.to_string()] = display,
                Key::Bypass(None) => block["bypass"] = display,
                Key::Bypass(Some(s)) => block["bypass"][s.to_string()] = display,
                Key::File(i) => block["assets"][*i] = display,
                Key::Mic(i) => block["controls"][catalog_mic::key(*i)] = display,
                Key::Multivoicer => {
                    if let Some(fields) = display.as_object() {
                        for (key, value) in fields {
                            block["controls"][key] = value.clone();
                        }
                    }
                }
                Key::Label(_) => unreachable!(),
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
        if let Key::Label(scene) = key {
            return json!({"at":"scenes","control":"label","scene":scene,
                "inherits":!self.draft.doc.scenes.contains_key(scene),
                "previous":self.display(address,prior),"before":self.display(address,actual),
                "after":self.display(address,next)});
        }
        let mut row = json!({"at":at(*column),"model":self.model(*column),
            "previous":self.display(address,prior),"before":self.display(address,actual),
            "after":self.display(address,next)});
        match key {
            Key::Numeric(name, _) => {
                row["control"] = json!(name);
                row["unit"] = if column.is_mixer() {
                    json!(
                        lanes::index(name)
                            .ok()
                            .and_then(|i| crate::qc::catalog::range(lanes::id(), i))
                            .map(|r| r.unit)
                    )
                } else {
                    json!(self.controls[column].numeric[name].unit)
                };
            }
            Key::Stereo => row["control"] = stereo::KEY.into(),
            Key::Bypass(_) => row["control"] = "bypass".into(),
            Key::Mic(i) => row["control"] = catalog_mic::key(*i).into(),
            Key::Multivoicer => {
                row["control"] = "Multivoicer group".into();
                row["affected_settings"] = 5.into();
                if let Raw::Multivoicer(Some(key)) = actual
                    && let Raw::Multivoicer(None) = next
                {
                    row["restoration_requests"] =
                        self.coupled.scope[column][key].restore_writes.into();
                }
            }
            Key::File(channel) => {
                row["control"] = "assets".into();
                row["channel"] = json!(channel + 1);
            }
            Key::Label(_) => unreachable!(),
        }
        if let Some(scene) = key.active_scene() {
            row["scene"] = json!(scene);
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
            if let (Key::Label(scene), Raw::Label(label)) = (key, raw) {
                doc.scenes.insert(*scene, label.clone());
                continue;
            }
            if let (Key::Stereo, Raw::Stereo(split)) = (key, raw) {
                doc.lanes
                    .entry(stereo::AT.into())
                    .or_default()
                    .insert(stereo::KEY.into(), json!(stereo::label(*split)));
                continue;
            }
            if column.is_mixer()
                && let Key::Numeric(key, scene) = key
            {
                let value = self.display(address, raw);
                ensure!(
                    !value.is_null(),
                    "manual mixer control has no exact display value"
                );
                let controls = doc.lanes.entry(at(*column)).or_default();
                if let Some(scene) = scene {
                    controls
                        .get_mut(key)
                        .context("missing QC mixer scene table")?[scene.to_string()] = value;
                } else {
                    controls.insert(key.clone(), value);
                }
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
                Key::Numeric(name, None) => {
                    block.controls.insert(name.clone(), value);
                }
                Key::Bypass(None) => block.bypass = Some(value),
                Key::Numeric(name, Some(s)) => {
                    block.controls.get_mut(name).context("missing QC control")?[s.to_string()] =
                        value;
                }
                Key::Bypass(Some(s)) => {
                    block.bypass.as_mut().context("missing QC bypass")?[s.to_string()] = value;
                }
                Key::File(channel) => block.assets[*channel] = serde_json::from_value(value)?,
                Key::Mic(i) => {
                    block.controls.insert(catalog_mic::key(*i), value);
                }
                Key::Multivoicer => {
                    let Raw::Multivoicer(active) = raw else {
                        anyhow::bail!("invalid Multivoicer setting")
                    };
                    self.coupled
                        .adopt(*column, &mut block.controls, active.as_deref());
                }
                Key::Stereo | Key::Label(_) => anyhow::bail!("invalid manual QC lane or label"),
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

pub(super) fn at(slot: Slot) -> String {
    if slot == Slot::STEREO {
        return stereo::AT.into();
    }
    if slot.is_mixer() {
        return format!("R{}.mixer", slot.row() + 1);
    }
    format!("R{}C{}", slot.row() + 1, slot.column() + 1)
}
