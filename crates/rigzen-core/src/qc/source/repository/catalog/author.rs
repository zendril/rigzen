//! Compile a firmware-scoped view from resolved declarations. The reviewed
//! registry always wins, including its protected controls and non-cell roles.
use super::{Catalog, Index, dependencies, domain::Domain};
use crate::{
    firmware::COROS,
    qc::models::{self, Role},
};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
mod extended;
mod regression;
mod verification;
pub(crate) use verification::Trial;
mod session;
pub(in crate::qc) use session::SessionControls;

#[derive(Serialize)]
struct Field<'a> {
    key: String,
    index: usize,
    domain: Domain<'a>,
    catalog_default: Option<&'a str>,
    shared: bool,
    scenes: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    requires: Option<Requirement>,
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
    pub(crate) category: u32,
}

#[derive(Serialize)]
pub(crate) struct Assets {
    kind: &'static str,
    pub(crate) count: usize,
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
    let mut spec = Spec {
        name: &m.name,
        role: Role::Cell,
        plugins: dependencies(index, id, &parents),
        assets: None,
        fields: None,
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
        0..=9 | 12 | 13 | 16 | 18 | 21 | 24 | 26 | 27 | 30 | 32 | 33 => (),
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
        let Some(domain) = Domain::parse(p) else {
            continue;
        };
        // Looper transport switches are actions, not tone settings.
        if category == 27 && !matches!(domain, Domain::Continuous { .. }) {
            continue;
        }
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
                requires: None,
            },
        );
    }
    // Resolve only a single unconditional binary selector. Never infer the
    // active mode from a default, or choose between conflicting requests.
    let mut fields = Vec::new();
    for (&i, f) in &controls {
        let p = &params[i].fields;
        let (source, on) = match (p.get("toggleOn"), p.get("toggleOff")) {
            (None, None) => continue,
            (Some(s), None) => (s, true),
            (None, Some(s)) => (s, false),
            _ => continue,
        };
        let Ok(j) = source.parse::<usize>() else {
            continue;
        };
        let Some(gate) = controls.get(&j) else {
            continue;
        };
        if source != &j.to_string()
            || params[j].kind != "switch"
            || ["toggleOn", "toggleOff"]
                .iter()
                .any(|&k| params[j].fields.contains_key(k))
        {
            continue;
        }
        if let Some(value) = gate.domain.gate(on) {
            fields.push((
                f.index,
                Requirement {
                    control: gate.key.clone(),
                    value,
                },
            ));
        }
    }
    for (i, r) in fields {
        controls.get_mut(&i).unwrap().requires = Some(r);
    }
    spec.fields = Some(
        controls
            .into_values()
            .filter(|f| {
                let p = &params[f.index].fields;
                f.requires.is_some() || !(p.contains_key("toggleOn") || p.contains_key("toggleOff"))
            })
            .collect(),
    );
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
            Some([]) => "placement_only",
            Some(_) => "catalog",
            None if self.role == Role::Cell => "reviewed",
            None => "lane",
        }
    }

    /// Called only for generated fields. Reviewed keys still go through
    /// the same registered control validator as a standard tone.
    pub(crate) fn bind(&self, at: &str, controls: &mut BTreeMap<String, Value>) -> Result<Value> {
        let fields = self.fields.as_ref().context("expected catalog controls")?;
        for f in fields {
            if controls.contains_key(&f.key)
                && let Some(r) = &f.requires
            {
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
        let mut positions = json!({});
        for (key, v) in controls {
            let field = fields.iter().find(|f| f.key == *key).with_context(|| {
                format!(
                    "unknown or protected {at} control {key:?}. Check tone models with --catalog"
                )
            })?;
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
        Ok(positions)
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
        row["authoring"] = self.scope().into();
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
        for (&index, menu) in channels {
            let key = crate::qc::source::author::setting_key(id, index);
            let Some(field) = row["controls"].get_mut(index) else {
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
            keys.push(key);
        }
        if let Some(scope) = row.get_mut("catalog_session") {
            scope["mic_keys"] = json!(keys);
        }
    }

    pub(crate) fn draft_sha(&self) -> &str {
        &self.0.sha256
    }

    fn classify(&self, id: u32) -> std::result::Result<Spec<'_>, &'static str> {
        if self.0.firmware != COROS {
            return Err("unsupported_firmware");
        }
        fields(&self.0.definitions, id)
    }

    pub(crate) fn spec(&self, id: u32) -> Result<Spec<'_>> {
        self.classify(id).map_err(|reason| {
            anyhow::anyhow!("QC catalog model {id} unavailable for authoring: {reason}")
        })
    }

    pub(super) fn availability(&self, id: u32) -> Value {
        match self.classify(id) {
            Ok(s) => {
                json!({"scope":s.scope(),"editable":s.fields.as_ref().map(Vec::len),"required_assets":s.assets})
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
                row["catalog_session"] = self.session_summary(key, id.is_some())?;
            } else if spec.role == Role::Mixer && self.check_linked_declarations(true).is_ok() {
                row["catalog_session"] = crate::tone::catalog_session::mixer_scope();
            }
            self.annotate(&mut row, key, id.is_some());
            Ok(row)
        };
        let rows = if let Some(id) = id {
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
            "authoring":{"format":"rigzen.tone","version":1,"blocks":"R1C1..R1C8, optionally linked R3 and parallel R4",
                "catalog":"Only the listed shared settings. Use exact choice labels. Required switches appear in normalized YAML.",
                "assets":"If required_assets is present, provide that many private names in the block's assets list. No paths. Availability is unverified.",
                "defaults":"Unspecified settings remain inherited. Catalog defaults are declarations only.",
                "reviewed":"Use registered settings and scene scopes. Catalog drafts exclude latches.",
                "microphones":"Use a shared {label: ...} or {key: ...} only for catalog_session.mic_keys. Inspect the selector choices for that cabinet and channel. A label must be unique. Omit the selector to inherit the insertion value."},
            "device_access":false,"device_write_allowed":false,"licenses_confirmed":false,"installed_assets_verified":false});
        report["routing"] = json!({"single_row":true,
            "linked_serial":self.check_linked_declarations(false).is_ok(),
            "linked_parallel":self.check_linked_declarations(true).is_ok(),
            "scope":"matching connected route declarations only"});
        report["authoring"]["parallel"] = json!({"example":{"split":2,"merge":6},
            "columns":"one-based inclusive, 2 <= split < merge <= 8",
            "a":"row 3 within the split","b":"row 4 within the same span",
            "common":"row 1 and the rest of row 3",
            "requires":"an active block in each branch in every scene",
            "mixer":{"at":"R3.mixer","id":models::lane(Role::Mixer)},
            "connected":"Add a link or split with new cells. Keep existing split points. Attached MCP requires --allow-routing and --allow-inserts to change the route."});
        self.observed_coverage(&mut report);
        report["verified_structural_operations"] = json!(self.verified_structural_operations());
        if let Some(library) = self.library() {
            report["library"] = library.summary();
            report["authoring"]["assets"]="Use exact names in channel order. Search the private library with tone_catalog assets=true and the loader ID. Current availability is rechecked before isolated trials.".into();
        }
        Ok(report)
    }
}
