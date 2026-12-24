//! Compile a firmware-scoped view from resolved declarations. The reviewed
//! registry always wins, including its protected controls and non-cell roles.
use super::{Catalog, Index, dependencies, domain::Domain};
use crate::{
    firmware::COROS,
    qc::{
        models::{self, Role},
        profile::RULES,
    },
};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
mod cabinet;
mod coupled;
mod effects;
mod eq;
mod extended;
mod looper;
mod mic_bypass;
mod regression;
mod routing;
mod two_switch;
mod verification;
pub(crate) use verification::Trial;
mod session;
pub(in crate::qc) use session::SessionControls;

// A scene link may be declared only by the other parameter, even one
// hidden from the authoring surface. Neither endpoint is independent.
fn linked_scene_fields(params: &[&super::super::Parameter]) -> Result<BTreeSet<usize>> {
    let mut linked = BTreeSet::new();
    for (i, param) in params.iter().enumerate() {
        if let Some(list) = param.fields.get("linkedSceneMode") {
            linked.insert(i);
            for token in list.split(',') {
                let index = token.parse::<usize>().context("invalid QC scene link")?;
                ensure!(
                    index < params.len() && token == index.to_string(),
                    "ambiguous QC scene link"
                );
                linked.insert(index);
            }
        }
    }
    Ok(linked)
}

#[derive(Serialize)]
struct Field<'a> {
    key: String,
    index: usize,
    domain: Domain<'a>,
    catalog_default: Option<&'a str>,
    shared: bool,
    scenes: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    scene_choices: Option<[Value; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    requires: Option<Requirement>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    requires_all: Vec<Requirement>,
    #[serde(skip_serializing_if = "Option::is_none")]
    requires_one_of: Option<coupled::Choice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    draft_only: Option<&'static str>,
}
#[derive(Serialize)]
struct Requirement {
    control: String,
    value: Value,
}

pub(crate) struct Spec<'a> {
    pub(crate) name: &'a str,
    pub(crate) role: Role,
    pub(crate) plugins: BTreeSet<(u32, u32)>,
    pub(crate) assets: Option<Assets>,
    fields: Option<Vec<Field<'a>>>,
    cabinet: Vec<Field<'a>>,
    room: Vec<cabinet::room::Setting<'a>>,
    coupled: Vec<coupled::Group<'a>>,
    effects: Vec<verification::Probe>,
    hidden_scenes: bool,
    pub(crate) category: u32,
}

#[derive(Serialize)]
pub(crate) struct Assets {
    kind: &'static str,
    pub(crate) count: usize,
}

// Use the same domain checks for each explicit scene as for a shared
// setting. Permission to use a scene table is checked separately.
fn validate_setting(
    value: &Value,
    scenes: bool,
    check: impl Fn(&Value) -> Result<()>,
) -> Result<()> {
    if let Some(table) = value.as_object() {
        ensure!(
            scenes && !table.is_empty(),
            "unsupported or empty QC scene table"
        );
        for (letter, setting) in table {
            crate::qc::sweep::scene_index(letter.parse()?)?;
            check(setting)?;
        }
        Ok(())
    } else {
        check(value)
    }
}

fn visible(value: Option<&str>) -> bool {
    matches!(value, None | Some("false"))
}

fn fields(index: &Index, id: u32) -> std::result::Result<Spec<'_>, &'static str> {
    let m = index.models.get(&id).ok_or("missing")?;
    let mut parents = vec![];
    let params = index
        .layout(id, &mut parents)
        .map_err(|_| "unresolved_inheritance")?;
    let category = m.category;
    if (id == 27000) != (category == 27) {
        return Err("unknown_looper_layout");
    }
    let mut spec = Spec {
        name: &m.name,
        role: Role::Cell,
        plugins: dependencies(index, id, &parents),
        assets: None,
        fields: None,
        cabinet: vec![],
        room: vec![],
        coupled: vec![],
        effects: vec![],
        hidden_scenes: false,
        category,
    };
    if let Some(registered) = models::model(id) {
        if index.view(id, true, true)["status"] != "checked_declarations" {
            return Err("registry_conflict");
        }
        if matches!(registered.role, Role::Splitter | Role::CombinedSplitter) {
            return Err("routing");
        }
        spec.role = registered.role;
    }
    if spec.role != Role::Cell {
        return Ok(spec);
    }
    if !visible(index.categories[&category].hidden.as_deref())
        || ["hidden", "internal"]
            .iter()
            .any(|&k| !visible(m.metadata.get(k).map(String::as_str)))
    {
        return Err("hidden_or_internal");
    }
    // The output equalizer is never a grid block, even if a declaration
    // drops its visibility flag or supplies literal numeric limits.
    if let Some(reason) = RULES.excluded(id) {
        return Err(reason);
    }
    match category {
        14 if params
            .iter()
            .any(|p| p.kind == "string" && p.name == "file_name") =>
        {
            spec.assets = Some(Assets {
                kind: "neural_capture",
                count: 1,
            });
        }
        29 => {
            // A single loader can also contain a second, hidden IR path.
            // Cross-check its visible channel count before accepting names.
            let count = params
                .iter()
                .filter(|p| {
                    p.name == "LEVEL"
                        && p.kind == "float"
                        && visible(p.fields.get("hidden").map(String::as_str))
                })
                .count();
            if !matches!(
                (m.name.split_whitespace().next(), count),
                (Some("Single"), 1) | (Some("Dual"), 2)
            ) || params
                .iter()
                .filter(|p| p.name == "IR PATH" && p.kind == "string")
                .count()
                < count
            {
                return Err("unknown_asset_layout");
            }
            spec.assets = Some(Assets {
                kind: "impulse_response",
                count,
            });
        }
        // Visible 4.1.0 grid categories only. No inferred role for a new category.
        13 | 27 => (),
        _ if RULES.ordinary_categories.contains(&category) => (),
        _ => return Err("unsupported_category"),
    }
    if models::model(id).is_some() {
        return Ok(spec);
    }
    if params.is_empty() {
        return Err("empty_layout");
    }
    let mut counts = BTreeMap::new();
    for p in &params {
        *counts.entry(p.name.as_str()).or_insert(0usize) += 1;
    }
    let mut keys = BTreeSet::new();
    let mut controls = BTreeMap::new();
    for (i, p) in params.iter().enumerate() {
        // A sidechain source is a routing dependency, including when a
        // conflicting declaration accidentally drops the dynamic flag.
        if m.metadata
            .get("sidechain")
            .and_then(|s| s.parse::<usize>().ok())
            == Some(i)
        {
            continue;
        }
        if coupled::member(id, i) {
            continue;
        }
        let domain = if eq::band_gain(id, i) {
            // These addresses are only defined on the original 4.1.0
            // layouts. Do not guess from an inherited key or similar name.
            if !eq::layout(id, &spec, params.len()) || !parents.is_empty() {
                continue;
            }
            eq::numeric_domain(id, i, p)
        } else {
            coupled::domain(category, i, p)
        };
        let Some(domain) = domain else {
            continue;
        };
        let looper_menu = category == 27 && !matches!(domain, Domain::Continuous { .. });
        let mut key = p.name.clone();
        if counts[&p.name.as_str()] > 1 {
            key.push_str(&format!(" [{i}]"));
        }
        if let Domain::Continuous { unit, .. } = &domain
            && !unit.is_empty()
        {
            key.push_str(&format!(" ({unit})"));
        }
        if !keys.insert(key.clone()) {
            return Err("ambiguous_key");
        }
        controls.insert(
            i,
            Field {
                index: i,
                key,
                domain,
                catalog_default: p.default.as_deref(),
                shared: true,
                scenes: false,
                scene_choices: None,
                requires: None,
                requires_all: vec![],
                requires_one_of: None,
                draft_only: looper_menu.then_some("looper_configuration"),
            },
        );
    }
    coupled::resolve_switches(id, &params, &mut controls);
    spec.coupled = coupled::groups(id, category, &params, &controls);
    spec.fields = Some(controls.into_values().collect());
    Ok(spec)
}

impl Spec<'_> {
    pub(crate) fn generated(&self) -> bool {
        self.fields.is_some()
    }

    fn scope(&self) -> &'static str {
        if self.assets.is_some() {
            return "requires_asset";
        }
        match self.fields.as_deref() {
            Some([]) if self.effects.is_empty() => "placement_only",
            Some(_) => "catalog",
            None if self.role == Role::Cell => "reviewed",
            None => "lane",
        }
    }

    /// Called only for generated fields. Reviewed keys still go through
    /// the same registered control validator as a standard tone.
    pub(crate) fn bind(
        &self,
        at: &str,
        controls: &mut BTreeMap<String, Value>,
        row: &mut Value,
    ) -> Result<()> {
        let fields = self.fields.as_ref().context("expected catalog controls")?;
        // Check the player's explicit mode before another dependent setting
        // can supply one implicitly. Declaration order must not decide it.
        for f in fields {
            if let Some(choice) = &f.requires_one_of
                && controls.contains_key(&f.key)
            {
                choice.check(at, &f.key, controls)?;
            }
        }
        for f in fields {
            if !controls.contains_key(&f.key) {
                continue;
            }
            for r in f.requires.iter().chain(&f.requires_all) {
                let actual = controls
                    .entry(r.control.clone())
                    .or_insert_with(|| r.value.clone());
                ensure!(
                    actual == &r.value,
                    "{at}.{} requires {} = {}",
                    f.key,
                    r.control,
                    r.value
                );
            }
        }
        for group in &self.coupled {
            group.check(at, controls, row)?;
        }
        let mut positions = json!({});
        for (key, v) in controls {
            if let Some(setting) = self.effects.iter().find(|p| p.key == *key) {
                validate_setting(v, self.hidden_scenes, |value| {
                    setting.effect_default(value).map(|_| ())
                })?;
                continue;
            }
            if self.coupled.iter().any(|group| group.member(key)) {
                continue;
            }
            let field = fields.iter().find(|f| f.key == *key).with_context(|| {
                format!(
                    "unknown or protected {at} control {key:?}. Check tone models with --catalog"
                )
            })?;
            if let Some(reason) = field.draft_only {
                row["draft_only"][key] = reason.into();
            }
            if field.scenes
                && let Some(table) = v.as_object()
            {
                ensure!(!table.is_empty(), "empty scene table for {at}.{key}");
                for (letter, setting) in table {
                    crate::qc::sweep::scene_index(letter.parse()?)?;
                    if let Some(choices) = &field.scene_choices {
                        ensure!(
                            choices.contains(setting),
                            "scene {at}.{key} requires a tested choice from {choices:?}"
                        );
                    }
                    let normalized = match field.domain.validate(setting)? {
                        Some(position) => position,
                        None if matches!(field.domain, Domain::Switch) => {
                            if setting.as_bool().context("expected a scene switch")? {
                                1.
                            } else {
                                0.
                            }
                        }
                        None if matches!(field.domain, Domain::Choice { .. }) => {
                            let Domain::Choice { choices, .. } = &field.domain else {
                                anyhow::bail!("unsupported dependent QC scene setting")
                            };
                            let ordinal = choices
                                .iter()
                                .position(|&label| Some(label) == setting.as_str())
                                .context("expected exact QC scene choice")?;
                            f64::from(ordinal as f32 / (choices.len() - 1) as f32)
                        }
                        None => anyhow::bail!("unsupported scene setting"),
                    };
                    positions[key][letter] = json!(normalized);
                }
                continue;
            }
            let position = field.domain.validate(v).with_context(|| {
                format!(
                    "invalid shared {at} control {key:?}, expected {}",
                    json!(field.domain)
                )
            })?;
            if let Some(pos) = position {
                positions[key] = json!(pos);
            }
        }
        row["estimated_positions"] = positions;
        Ok(())
    }

    fn row(&self, id: u32, detail: Option<&Index>) -> Result<Value> {
        let mut row = if let Some(fields) = &self.fields {
            let mut row = json!({"id":id,"role":"cell","model":self.name,"editable":fields.len(),
                "bypass":{"shared":true,"scenes":false,"primary_latch":false}});
            if detail.is_some() {
                row["controls"] = json!(fields);
            }
            row
        } else {
            let mut row = crate::tone::discover(Some(id), None)?["models"][0].take();
            if let Some(index) = detail {
                let params = index.layout(id, &mut vec![])?;
                for (i, p) in params.iter().enumerate() {
                    row["controls"][i]["catalog_default"] = json!(p.default);
                }
            } else {
                row.as_object_mut().unwrap().remove("controls");
            }
            if self.role == Role::Cell {
                row["bypass"]["primary_latch"] = false.into();
            }
            row
        };
        self.describe_cabinet(&mut row)?;
        self.describe_room(&mut row)?;
        row["authoring"] = self.scope().into();
        self.describe_effects(&mut row)?;
        row["category_id"] = self.category.into();
        row["plugin_dependencies"] = json!(self.plugins);
        if let Some(assets) = &self.assets {
            row["required_assets"] = json!(assets);
        }
        if self.category == 13 {
            row["external_io_required"] = true.into();
        }
        Ok(row)
    }
}

impl Catalog {
    /// A factory selector is shared, scoped to one cabinet and channel,
    /// and available only after independent replay of its private trial.
    pub(super) fn describe_mics(&self, row: &mut Value, id: u32, detail: bool) {
        let Some(channels) = self.5.get(&id) else {
            return;
        };
        row["verified_mic_channels"] = channels.len().into();
        if let Some(count) = row["editable"].as_u64() {
            row["editable"] = (count + channels.len() as u64).into();
        }
        if !detail || !row["controls"].is_array() {
            return;
        }
        let mut keys = Vec::new();
        let measured = self.6.measured_mic == Some(id);
        let declared = if measured {
            self.exchange_mics(id).ok()
        } else {
            None
        };
        // A generated authoring view lists only supported controls. Its
        // vector positions are unrelated to the native parameter indices.
        let sparse = row.get("catalog_session").is_some() && !models::factory_cabinet(id);
        let Some(controls) = row["controls"].as_array_mut() else {
            return;
        };
        for (&index, menu) in channels {
            let key = crate::qc::catalog_mic::key(index);
            let field = if sparse {
                controls.push(json!({"index":index,"catalog_default":menu.default_key}));
                controls.last_mut()
            } else {
                controls.get_mut(index)
            };
            let Some(field) = field else {
                continue;
            };
            field["key"] = json!(key);
            field["shared"] = true.into();
            field["scenes"] = false.into();
            field["shared_write_observed"] = true.into();
            if let Some(access) = field.get_mut("access") {
                access["author"] = "factory_selector".into();
                access["tone_session"] = "requires_session_checks".into();
            }
            field["selector"] = json!({
                "status":"factory_menu", "evidence":"private_qc_trial",
                "scope":"shared","scenes":false, "default_key":menu.default_key,
                "initial":{"key":menu.default_key,"label":menu.choices[&menu.default_key]},
                "choices":menu.choices.iter().map(|(key,label)|json!({"key":key,"label":label})).collect::<Vec<_>>(),
                "by":"exact key or unique label within this cabinet and selector",
                "requires_fresh_insertion":true,"device_write_allowed":false
            });
            if let Some(original) = &declared {
                field["catalog_default"] = json!(original[&index].default_key);
                field["selector"]["measured_pair_only"] = true.into();
                field["selector"]["matches_declaration"] =
                    (original[&index].default_key == menu.default_key).into();
            } else if menu.exchange_only() {
                field["selector"]["declared_pair_only"] = true.into();
            }
            keys.push(key);
        }
        if sparse {
            controls.sort_by_key(|f| f["index"].as_u64());
        }
        if let Some(scope) = row.get_mut("catalog_session") {
            scope["mic_keys"] = json!(keys);
        }
    }

    pub(crate) fn draft_sha(&self) -> &str {
        &self.0.sha256
    }

    // Offline comparison only. Do not import scene trials, menus, device
    // evidence or session permissions from either firmware.
    pub(in crate::qc) fn migration_spec(&self, id: u32) -> Result<Spec<'_>> {
        fields(&self.0.definitions, id).map_err(|reason| {
            anyhow::anyhow!("QC catalog model {id} unavailable for migration: {reason}")
        })
    }

    pub(crate) fn migration_model(&self, id: u32) -> Result<Value> {
        let index = &self.0.definitions;
        let mut row = self.migration_spec(id)?.row(id, Some(index))?;
        let model = &index.models[&id];
        let mut parents = Vec::new();
        row["parameters"] = json!(index.layout(id, &mut parents)?);
        row["parents"] = json!(parents);
        row["metadata"] = json!(model.metadata);
        row["category"] = json!(index.categories[&model.category]);
        Ok(row)
    }

    fn classify(&self, id: u32) -> std::result::Result<Spec<'_>, &'static str> {
        if self.0.firmware != COROS {
            return Err("unsupported_firmware");
        }
        let mut spec = fields(&self.0.definitions, id)?;
        if self.cabinet_verified(id) {
            let mut verified = self.cabinet_fields(id).map_err(|_| "invalid_cabinet")?;
            // A visible IR size or room switch can already be a generated
            // draft field with separate scene evidence. Keep that contract.
            if let Some(fields) = &spec.fields {
                verified.retain(|f| {
                    !fields
                        .iter()
                        .any(|old| old.index == f.index && old.key == f.key)
                });
                if verified.iter().any(|f| {
                    fields
                        .iter()
                        .any(|old| old.index == f.index || old.key == f.key)
                }) {
                    return Err("ambiguous_cabinet_key");
                }
            }
            for field in &mut verified {
                field.scenes = self.scene_trial(id, field.index);
            }
            spec.cabinet = verified;
        }
        spec.hidden_scenes = self.6.hidden.get(&id).is_some_and(|p| p.scenes);
        if self.room_verified(id) {
            spec.room = self.room_fields(id).map_err(|_| "invalid_hidden_room")?;
            for r in &mut spec.room {
                r.field.scenes = spec.hidden_scenes;
                if spec
                    .fields
                    .iter()
                    .flatten()
                    .chain(&spec.cabinet)
                    .any(|f| f.index == r.field.index || f.key == r.field.key)
                {
                    return Err("ambiguous_room_control");
                }
            }
        }
        if self.effects_verified(id) {
            spec.effects = self
                .effect_probes(id)
                .map_err(|_| "invalid_hidden_effects")?;
            if !spec.cabinet.is_empty()
                || !spec.room.is_empty()
                || spec.effects.iter().any(|p| {
                    spec.fields
                        .iter()
                        .flatten()
                        .any(|f| p.index == f.index || p.key == f.key)
                })
            {
                return Err("ambiguous_hidden_effects");
            }
        }
        for group in &mut spec.coupled {
            group.reversal = self.multivoicer_restore_writes(group.selector);
        }
        if let Some(fields) = &mut spec.fields {
            for field in fields {
                if field.draft_only == Some("multiple_switches")
                    && self.two_switch_verified(id, field.index)
                {
                    field.draft_only = None;
                }
                field.scenes = field.draft_only.is_none()
                    && Self::coupled_settings(id, field.index).is_none()
                    && self.scene_trial(id, field.index);
                field.scene_choices = self.scene_choices(id, field.index);
                if field.draft_only == Some("looper_configuration")
                    && self.looper_menu_verified(&field.key)
                {
                    field.draft_only = None;
                }
            }
        }
        Ok(spec)
    }

    pub(crate) fn spec(&self, id: u32) -> Result<Spec<'_>> {
        self.classify(id).map_err(|reason| {
            anyhow::anyhow!("QC catalog model {id} unavailable for authoring: {reason}")
        })
    }

    pub(super) fn availability(&self, id: u32) -> Value {
        match self.classify(id) {
            Ok(s) => {
                json!({"scope":s.scope(),"editable":s.fields.as_ref().map(|v|v.len()+s.effects.len()),
                    "required_assets":s.assets,"scene_bypass":self.scene_bypass_index(id).is_some()})
            }
            Err(reason) => json!({"scope":"excluded","reason":reason}),
        }
    }

    pub(super) fn draft_coverage(&self) -> Value {
        let mut scopes = BTreeMap::new();
        let mut excluded = BTreeMap::new();
        let mut controls = 0;
        for &id in self.0.definitions.models.keys() {
            match self.classify(id) {
                Ok(s) => {
                    *scopes.entry(s.scope()).or_insert(0usize) += 1;
                    controls += s.fields.as_ref().map_or(0, Vec::len);
                }
                Err(reason) => *excluded.entry(reason).or_insert(0usize) += 1,
            }
        }
        let cells: usize = scopes
            .iter()
            .filter(|(k, _)| **k != "lane")
            .map(|(_, v)| v)
            .sum();
        json!({"cells":cells,"scopes":scopes,"catalog_controls":controls,"excluded":excluded})
    }

    pub(in crate::qc) fn check_linked_declarations(&self, parallel: bool) -> Result<()> {
        for role in [
            Role::Input,
            Role::Output,
            Role::Splitter,
            Role::CombinedSplitter,
            Role::Mixer,
        ] {
            if !parallel && !matches!(role, Role::Input | Role::Output) {
                continue;
            }
            let id = models::lane(role);
            ensure!(
                self.0.definitions.models.contains_key(&id)
                    && self.0.definitions.view(id, true, true)["status"] == "checked_declarations",
                "missing or conflicting QC routing declaration for {id}"
            );
        }
        Ok(())
    }

    /// Intentionally distinct from the registry and target-backed discovery.
    pub fn tone_models(&self, id: Option<u32>) -> Result<Value> {
        let row = |key: u32, spec: Spec<'_>| -> Result<Value> {
            let mut row = spec.row(key, id.map(|_| &self.0.definitions))?;
            if spec.role == Role::Cell {
                row["bypass"]["scenes"] = self.scene_bypass_index(key).is_some().into();
                row["catalog_session"] = self.session_summary(key, id.is_some())?;
            } else if spec.role == Role::Mixer && self.check_linked_declarations(true).is_ok() {
                row["catalog_session"] = crate::tone::catalog_session::mixer_scope();
            }
            if !spec.generated()
                && let Some(controls) = row["controls"].as_array_mut()
            {
                for field in controls {
                    if field["index"]
                        .as_u64()
                        .is_some_and(|i| self.scene_trial(key, i as usize))
                    {
                        field["scenes"] = true.into();
                        field["scene_write_observed"] = true.into();
                    }
                }
            }
            self.annotate(&mut row, key, id.is_some());
            Ok(row)
        };
        let combined = models::lane(Role::CombinedSplitter);
        let stereo = || crate::tone::catalog_session::stereo_scope(self.stereo_verified());
        let rows = if id == Some(combined) {
            // Keep the splitter out of generic model and cell permissions.
            self.check_linked_declarations(true)?;
            vec![
                json!({"id":combined,"scope":"lane","name":self.0.definitions.models[&combined].name,
                "catalog_session":stereo()}),
            ]
        } else if let Some(id) = id {
            vec![row(id, self.spec(id)?)?]
        } else {
            self.0
                .definitions
                .models
                .keys()
                .filter_map(|&id| self.classify(id).ok().map(|s| row(id, s)))
                .collect::<Result<Vec<_>>>()?
        };
        let mut report = json!({"format":"rigzen.tone.models","version":1,"mode":"catalog_draft",
            "firmware":self.0.firmware,"catalog_sha256":self.draft_sha(),"models":rows,
            "authoring":{"format":"rigzen.tone","version":1,"blocks":"R1C1..R1C8, optionally linked R3. R2 and R4 require parallel_r1 and parallel respectively.",
                "catalog":"Use listed shared settings and exact choice labels. Required switches appear in normalized YAML.",
                "bypass":"Use a boolean, or a map of A through H to booleans when bypass.scenes is true. For working edits check catalog_session.shared_bypass and catalog_session.scene_bypass.",
                "assets":"If required_assets is present, provide that many private names in the block's assets list. No paths. Availability is unverified.",
                "defaults":"Unspecified settings remain inherited. Catalog defaults are declarations only.",
                "reviewed":"Use registered settings and scene scopes. Catalog drafts exclude latches.",
                "microphones":"Use a shared {label: ...} or {key: ...} only for catalog_session.mic_keys. Inspect the selector choices for that cabinet and channel. A label must be unique. Omit the selector to inherit the insertion value."},
            "device_access":false,"device_write_allowed":false,"licenses_confirmed":false,"installed_assets_verified":false});
        let parallel = self.check_linked_declarations(true).is_ok();
        report["routing"] = json!({"single_row":true,
            "linked_serial":self.check_linked_declarations(false).is_ok(),
            "linked_parallel":parallel,"parallel":parallel,"parallel_linked":parallel,"linked_dual_parallel":parallel,
            "scope":"matching connected route declarations only"});
        if parallel {
            report["routing"]["stereo"] = stereo();
        }
        report["authoring"]["parallel"] = json!({"example":{"split":2,"merge":6},
            "columns":"one-based inclusive, 2 <= split < merge <= 8",
            "a":"row 3 within the split","b":"row 4 within the same span",
            "common":"the output of row 1 and the rest of row 3",
            "requires":"an active block in each branch in every scene",
            "mixer":{"at":"R3.mixer","id":models::lane(Role::Mixer)},
            "connected":"Add a link or split with new cells, or revise split and merge columns. Keep all existing blocks. Attached MCP requires --allow-routing and --allow-inserts to change the route."});
        report["authoring"]["parallel_r1"] = json!({"example":{"split":2,"merge":5},
            "columns":"one-based inclusive, 2 <= split < merge <= 8",
            "a":"row 1 within the split","b":"row 2 within the same span",
            "requires":"an active block in each branch in every scene",
            "mixer":{"at":"R1.mixer","id":models::lane(Role::Mixer)},
            "combine":"Use with parallel to split and mix twice in series. Use tone_adjust at R1.parallel or R3.parallel with split or merge to revise a shared endpoint."});
        report["authoring"]["sidechain"] = "Set sidechain to a declared source or an earlier block on its signal path. Connected edits require connected_scope and a matching observed menu. Other choices are offline only.".into();
        report["authoring"]["external_io"] = "Use the catalog send, return or FX Loop block ID. Review external_io and shared_jacks before connecting external devices.".into();
        self.observed_coverage(&mut report);
        report["verified_structural_operations"] = json!(self.verified_structural_operations());
        report["verified_parallel_structural_operations"] =
            json!(self.verified_parallel_structural_operations());
        report["authoring"]["structure"] = json!({
            "linked_serial":"Check verified_structural_operations.",
            "parallel":"For any split grid, check verified_parallel_structural_operations. A transfer across branches, removal or replacement must leave another active block on the original branch in every scene.",
            "scope":"Change one unassigned block. Move within one branch or common section. Moving between branches of a split needs transfer evidence. Collapse removes the last lower block and neutralizes its split. Unlink removes the last R3 block after a split is cleared. Retiring lanes must otherwise be untouched.",
            "connected":"Check permits_structure and verified_structural_operations in attached tone_status before requesting a fresh preview. Transfer, collapse and unlink also require permits_routing."
        });
        if let Some(library) = self.library() {
            report["library"] = library.summary();
            report["authoring"]["assets"]="Use exact names in channel order. Search the private library with tone_catalog assets=true and the loader ID. Current availability is rechecked before isolated trials.".into();
        }
        Ok(report)
    }
}
