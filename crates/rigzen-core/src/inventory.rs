//! Offline inventory. Only product discovery, revalidated trials and pinned H90
//! sessions can populate it. Neither a saved inventory nor a queue grants access.
use crate::{
    h90::{factory::Library, install::LiveSession},
    qc::Catalog,
};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

mod deployment;
mod h90;
mod native_scene;
pub mod profile;
mod qc;
mod qc_saved;
mod roadmap;
mod saved;
mod stages;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum State {
    Supported,
    Partial,
    Blocked,
    Unsupported,
    Unverified,
    NotApplicable,
}
use State::*;

#[derive(Clone, Copy, Serialize)]
struct Stages {
    discover: State,
    understand: State,
    author: State,
    live: State,
    scene: State,
    reverse: State,
    save: State,
    recall: State,
    #[serde(flatten)]
    recovery: Option<stages::Recovery>,
}

impl Default for Stages {
    fn default() -> Self {
        Self {
            discover: Supported,
            understand: Unverified,
            author: Unverified,
            live: Unverified,
            scene: Unverified,
            reverse: Unverified,
            save: Unverified,
            recall: Unverified,
            recovery: None,
        }
    }
}

#[derive(Serialize)]
struct Row {
    id: String,
    kind: &'static str,
    model: String,
    control: String,
    stages: Stages,
    reason: String,
    evidence: Value,
    #[serde(skip)]
    search: String,
}

impl Row {
    fn editable(&self) -> bool {
        matches!(self.stages.live, Supported | Partial)
    }

    fn new(
        id: String,
        kind: &'static str,
        model: &str,
        control: &str,
        stages: Stages,
        reason: &str,
        evidence: Value,
    ) -> Self {
        let search = format!("{id} {kind} {model} {control} {reason}").to_lowercase();
        Self {
            id,
            kind,
            model: model.to_owned(),
            control: control.to_owned(),
            stages,
            reason: reason.to_owned(),
            evidence,
            search,
        }
    }
}

#[derive(Default)]
pub struct Builder {
    deployment: Option<Value>,
    scopes: BTreeMap<String, String>,
    rows: Vec<Row>,
    qc: Option<Value>,
    qc_scope: Option<qc_saved::Scope>,
    direct: profile::qualification::Direct,
    h90: Option<Value>,
    library_id: Option<String>,
    selections: BTreeSet<String>,
    saves: BTreeSet<String>,
    native_scenes: BTreeSet<String>,
    shared: Vec<u32>,
    scenes: Vec<u32>,
}

#[derive(Serialize)]
pub struct Inventory {
    #[serde(skip)]
    has_layout: bool,
    #[serde(skip)]
    direct: profile::qualification::Direct,
    // Pseudonymous input bindings only. The original inventory format is unchanged.
    #[serde(skip)]
    scopes: BTreeMap<String, String>,
    header: Value,
    rows: Vec<Row>,
}

#[derive(Default)]
pub struct Query<'a> {
    pub kind: Option<&'a str>,
    pub search: Option<&'a str>,
    pub stage: Option<&'a str>,
    pub state: Option<&'a str>,
    pub offset: usize,
}

const LEGEND: [(&str, &str); 6] = [
    (
        "supported",
        "Available through the stated product path, within its guards. See evidence for observations.",
    ),
    (
        "partial",
        "Limited scope or one offline save probe. Check the row before use.",
    ),
    (
        "blocked",
        "A known restriction or missing prerequisite prevents this operation.",
    ),
    ("unsupported", "Outside the implemented path."),
    (
        "unverified",
        "No qualifying evidence for this stage in these inputs.",
    ),
    (
        "not_applicable",
        "This operation does not apply to this kind of row.",
    ),
];

impl Builder {
    /// A missing input is an unknown population. It must never produce a passing percentage.
    pub fn new(catalog: Option<&Catalog>) -> Result<Self> {
        let mut builder = Self::default();
        if let Some(catalog) = catalog {
            builder.catalog(catalog)?;
            builder.qc_scope = Some(qc_saved::Scope::new(catalog)?);
        }
        Ok(builder)
    }

    pub fn add_h90(&mut self, session: &LiveSession, library: &Library) -> Result<()> {
        self.add_h90_with_history(session, library, &[])
    }

    /// Join only fully replayed reversals on byte-identical examples. The primary
    /// selection alone determines current settings, measured points and editing.
    pub fn add_h90_with_history(
        &mut self,
        session: &LiveSession,
        library: &Library,
        history: &[LiveSession],
    ) -> Result<()> {
        ensure!(
            history.len() <= 32,
            "too many additional H90 exercise histories"
        );
        ensure!(self.selections.len() < 99, "use at most 99 H90 examples");
        let pair = session.inventory_pair()?;
        let key = session.inventory_id(library)?;
        ensure!(
            self.library_id.as_ref().is_none_or(|id| id == &key),
            "different H90 inventory library"
        );
        let mut report = session.controls_with_saving(library)?;
        let proof = session.inventory_reversals(history)?;
        // Only after the additional histories have passed the identity,
        // restoration and saved-program checks can they exclude a trial.
        for prior in history {
            prior.exclude_unconfirmed_inventory_trials(&mut report);
        }
        session.inventory_program(library, &mut report)?;
        self.example(&report, pair, &proof)?;
        self.scopes.insert(
            format!("h90/{:02}", self.selections.len()),
            profile::hash(&(
                &key,
                &report["selection_id"],
                session.inventory_revision(),
                history
                    .iter()
                    .map(|s| s.inventory_revision())
                    .collect::<Vec<_>>(),
            ))?,
        );
        if self.h90.is_none() {
            self.library(library)?;
            self.scopes
                .insert("h90/library".into(), profile::hash(&key)?);
            self.library_id = Some(key);
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<Inventory> {
        let has_layout = self.deployment.is_some();
        if has_layout {
            for row in &mut self.rows {
                row.stages.recovery.get_or_insert(stages::Recovery::NA);
            }
        }
        self.rows.sort_by(|a, b| a.id.cmp(&b.id));
        ensure!(
            self.rows.windows(2).all(|w| w[0].id != w[1].id),
            "ambiguous inventory row"
        );
        let mut counts = BTreeMap::<_, usize>::new();
        let mut totals = BTreeMap::<_, BTreeMap<&'static str, BTreeMap<State, usize>>>::new();
        let mut reasons = BTreeMap::<_, BTreeMap<&str, usize>>::new();
        for row in &self.rows {
            *counts.entry(row.kind).or_default() += 1;
            *reasons
                .entry(row.kind)
                .or_default()
                .entry(&row.reason)
                .or_default() += 1;
            let states = totals.entry(row.kind).or_default();
            for (name, read) in stages::stages(has_layout) {
                *states
                    .entry(name)
                    .or_default()
                    .entry(read(row.stages))
                    .or_default() += 1;
            }
        }
        let examples = self.selections.len();
        if let (Some(qc), Some(scope)) = (&mut self.qc, &self.qc_scope) {
            qc["saved_examples"] = json!(scope.count());
            let reopened = self
                .rows
                .iter()
                .filter(|row| row.kind == "qc_save")
                .filter_map(|row| row.evidence["reopened"]["verified_setting_requests"].as_u64());
            qc["reopened_examples"] = json!(reopened.clone().count());
            qc["reopened_edited_examples"] = json!(reopened.filter(|&n| n > 0).count());
        }
        let algorithms = self
            .rows
            .iter()
            .filter(|r| r.kind == "h90_side" && r.model != "Thru")
            .map(|r| &r.model)
            .collect::<BTreeSet<_>>()
            .len();
        if let Some(h90) = &mut self.h90 {
            let knobs = self.rows.iter().filter(|r| r.kind == "h90_knob");
            let editable = knobs.clone().filter(|r| r.editable());
            let mut methods = BTreeMap::new();
            for knob in knobs.clone() {
                if let Some(method) = knob.evidence["reversal_method"].as_str() {
                    *methods.entry(method).or_insert(0usize) += 1;
                }
            }
            let programs = self.rows.iter().filter(|r| r.kind == "h90_program");
            h90["independent_programs"] = json!(
                programs
                    .clone()
                    .filter(|r| r.stages.author == Supported)
                    .count()
            );
            h90["independent_controls"] = json!(
                programs
                    .filter_map(|r| r.evidence["file_controls"].as_u64())
                    .sum::<u64>()
            );
            h90["independent_revisions"] = json!(
                knobs
                    .clone()
                    .filter(|r| r.evidence["independent_revision"] == true)
                    .count()
            );
            h90["reversals_by_method"] = json!(methods);
            h90["editable_reversed"] = json!(
                editable
                    .clone()
                    .filter(|r| r.stages.reverse == Supported)
                    .count()
            );
            h90["editable_knobs"] = json!(editable.clone().count());
            h90["restricted_knobs"] = json!(
                editable
                    .clone()
                    .filter(|r| r.stages.live == Partial)
                    .count()
            );
            h90["save_probes_passed"] = json!(
                editable
                    .clone()
                    .filter(|r| r.reason == "native_roundtrip")
                    .count()
            );
            h90["inactive_editable"] = json!(
                editable
                    .clone()
                    .filter(|r| r.evidence["activation"]["active"] == false)
                    .count()
            );
            h90["unknown_activation"] = json!(
                editable
                    .filter(|r| r.evidence["activation"].is_object()
                        && r.evidence["activation"]["active"].is_null())
                    .count()
            );
            h90["exercise_only"] = json!(
                knobs
                    .filter(|r| r.evidence["exercise_only"] == true)
                    .count()
            );
            h90["examples"] = json!(examples);
            h90["saved_examples"] = json!(self.saves.len());
            h90["unverified_tapers"] = json!(
                self.rows
                    .iter()
                    .filter(|r| r.kind == "h90_knob"
                        && r.evidence["save_restriction"] == "unverified_taper")
                    .count()
            );
            h90["standalone_position_trials"] = json!(
                self.rows
                    .iter()
                    .filter(|r| r.kind == "h90_knob" && r.evidence["standalone_trial"] == true)
                    .count()
            );
            h90["position_trials"] = json!(
                self.rows
                    .iter()
                    .filter(|r| r.kind == "h90_knob" && r.evidence["position_trial"] == true)
                    .count()
            );
            h90["measured_points_only"] = json!(
                self.rows
                    .iter()
                    .filter(|r| r.kind == "h90_knob" && r.evidence["mode"] == "measured_position")
                    .count()
            );
            h90["algorithms_in_examples"] = json!(algorithms);
        }
        let mut header = json!({
            "format":"rigzen.inventory","version":1,"device_access":false,"device_write_allowed":false,
            "device_writes":0,"listening_verified":false,
            "qc":self.qc,"h90":self.h90,"rows":self.rows.len(),"kinds":counts,"totals":totals,"reasons":reasons,
            "stages":stages::names(has_layout),"legend":LEGEND.into_iter().collect::<BTreeMap<_,_>>(),
            "roadmap":roadmap::areas(&self.rows),
            "queue":{"h90":h90::gaps(&self.rows),
                "qc_shared_bypass":self.shared.chunks(16).collect::<Vec<_>>(),
                "qc_scene_bypass":self.scenes.chunks(16).collect::<Vec<_>>(),
                "review_required":true,"executable":false},
        });
        if let Some(info) = self.deployment {
            header["deployment"] = info;
        }
        Ok(Inventory {
            has_layout,
            scopes: self.scopes,
            direct: self.direct,
            header,
            rows: self.rows,
        })
    }
}

impl Inventory {
    pub fn summary(&self) -> &Value {
        &self.header
    }

    /// CLI and MCP use the same bounded, case-insensitive search on stable fields.
    pub fn query(&self, q: Query<'_>) -> Result<Value> {
        ensure!(
            q.kind.is_none_or(|s| self.header["kinds"].get(s).is_some()),
            "unknown inventory kind"
        );
        let filter = q.filter(self.has_layout)?;
        let mut page = vec![];
        let mut count = 0;
        for row in &self.rows {
            if q.kind.is_some_and(|k| row.kind != k) || !filter.matches(row, row.stages) {
                continue;
            }
            if count >= q.offset && page.len() < 40 {
                page.push(row);
            }
            count += 1;
        }
        ensure!(q.offset <= count, "offset past last result");
        let end = q.offset + page.len();
        Ok(
            json!({"matches":count,"offset":q.offset,"next":(end < count).then_some(end),"rows":page,"device_access":false,"device_writes":0}),
        )
    }
}
