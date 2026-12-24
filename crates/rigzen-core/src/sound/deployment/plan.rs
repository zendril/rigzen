//! Deterministic topological order. An action describes the desired change,
//! never permission to execute it. A single conflict holds the entire plan.
use super::*;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Action {
    Verify,
    Create,
    Skip,
    Update,
    Blocked,
}

#[derive(Serialize)]
pub(super) struct Step {
    pub id: String,
    pub action: Action,
    pub depends_on: Vec<String>,
    detail: Value,
    #[serde(skip)]
    pub task: Task,
}

pub(super) enum Task {
    Check,
    Placement,
    Relationships(String),
    Recall,
    Preservation,
}

pub(super) struct Plan {
    pub steps: Vec<Step>,
    pub positions: Vec<Position>,
    pub placements: BTreeMap<String, usize>,
    pub placement_ok: bool,
    pub blockers: BTreeSet<String>,
    pub review_sha256: String,
    pub review: Value,
}

#[derive(Default)]
struct Graph {
    nodes: Vec<Step>,
    ids: BTreeSet<String>,
}

impl Graph {
    fn add(
        &mut self,
        task: Task,
        id: &str,
        action: Action,
        after: Vec<String>,
        detail: Value,
    ) -> Result<()> {
        ensure!(
            after.iter().all(|p| self.ids.contains(p)) && self.ids.insert(id.into()),
            "duplicate or out-of-order deployment step"
        );
        self.nodes.push(Step {
            id: id.into(),
            action,
            depends_on: after,
            detail,
            task,
        });
        Ok(())
    }
}

pub(super) fn step(key: &str) -> String {
    format!("sound/{}", super::super::path_key(key))
}

fn resolution(state: Finding) -> &'static str {
    match state {
        Finding::Unresolved => "Resolve an independent definition and review its dependencies.",
        Finding::Unknown => "Supply a complete target inventory covering this destination.",
        Finding::Vacant => {
            "Check vacancy and protected records again before a separate creation review."
        }
        Finding::Matching => "Keep the existing settings. Verify recall separately.",
        Finding::RecalledUnchanged => {
            "Leave this position untouched. The later working grid matches the audited recall. Independent QC saved bytes remain unverified."
        }
        Finding::ModifiedManaged => {
            "Preserve the modified sound. Replacement requires verified support and separate approval."
        }
        Finding::Unrelated => "Preserve this sound and select a verified vacant destination.",
        Finding::OccupiedUnverified => {
            "Obtain independent saved evidence or choose a vacant position."
        }
        Finding::Corrupt | Finding::Unreadable => {
            "Preserve the original evidence and investigate before replanning."
        }
        Finding::Ambiguous => "Resolve conflicting identities before selecting a destination.",
        Finding::Protected => "Leave the protected position unchanged.",
    }
}

#[derive(Serialize)]
pub(super) struct Position {
    pub observed: Finding,
    pub state: Finding,
    pub action: Action,
}

pub(super) fn build(
    layout: &Layout,
    items: &[Member],
    scope: Scope,
    inventory: &Inventory<'_>,
    dependencies: &recovery::Assessment,
    layout_sha256: String,
) -> Result<Plan> {
    inventory.check_scope(items)?;
    let mut positions = Vec::with_capacity(items.len());
    let mut graph = Graph::default();
    let mut blockers = dependencies.blockers.clone();
    let mut addresses = BTreeMap::new();
    let mut conflicts = BTreeSet::new();
    let mut creates = BTreeSet::new();
    let mut skips = 0;
    let mut recalled = 0;
    let mut names = BTreeSet::new();
    let mut placements = Vec::new();
    let mut pairings = Vec::new();
    let mut cross_checks = Vec::new();
    for &device in &dependencies.devices {
        graph.add(
            Task::Check,
            &format!("profile/{device}"),
            Action::Verify,
            vec![],
            json!({"device":device,"checks":["firmware","runtime_profile","migration"]}),
        )?;
        graph.add(Task::Check,&format!("dependencies/{device}"),Action::Verify,vec![format!("profile/{device}")],
            json!({"device":device,"checks":if device=="qc" {json!(["models","plugins","licenses","assets","routing"])} else {json!(["algorithms","layouts","effect_references"])} }))?;
    }
    for (index, item) in items.iter().enumerate() {
        let key = &item.sound.logical_id.0;
        let target = match &item.place {
            Place::Qc { setlist, .. } => {
                if let Some(q) = &item.qc
                    && !names.insert((setlist, q.name.to_lowercase()))
                {
                    conflicts.insert(format!("{key}: duplicate QC title in the same setlist"));
                }
                "qc"
            }
            Place::H90 { .. } => "h90",
        };
        let observed = inventory.compare(item, &mut blockers)?;
        let state = if layout.protected(&item.place) {
            Finding::Protected
        } else {
            observed
        };
        if !item.verify_only && !matches!(state, Finding::Matching | Finding::RecalledUnchanged) {
            inventory.installation_blockers(item, layout, &mut blockers)?;
        }
        let action = match state {
            Finding::Vacant if !item.verify_only => {
                creates.insert(key.clone());
                Action::Create
            }
            Finding::Matching => {
                skips += 1;
                Action::Skip
            }
            Finding::RecalledUnchanged => {
                recalled += 1;
                Action::Skip
            }
            Finding::ModifiedManaged if !item.verify_only => {
                conflicts.insert(format!(
                    "{key}: replacement requires verified support and separate approval"
                ));
                Action::Update
            }
            _ => {
                conflicts.insert(if item.verify_only {
                    format!("{key}: verify the required H90 program outside the QC-only scope")
                } else {
                    format!("{key}: no safe placement ({state:?})")
                });
                Action::Blocked
            }
        };
        positions.push(Position {
            observed,
            state,
            action,
        });
        let mut after = vec![format!("dependencies/{target}")];
        after.extend(item.references.iter().map(|p| step(p)));
        let id = step(key);
        let users = layout
            .presets
            .iter()
            .filter_map(|(name, p)| p.references().contains(key.as_str()).then_some(name))
            .collect::<Vec<_>>();
        addresses.insert(id.clone(), index);
        graph.add(Task::Placement,&id,action,after,json!({
            "key":key,"destination":item.place,"name":item.sound.name,"source_revision":item.sound.revision,
            "desired_settings_sha256":item.settings,"state":state,"observed":observed,
            "verify_only":item.verify_only,"used_by":users,"links":item.links,
            "replacement_allowed":false,
            "next_check":if item.verify_only && state!=Finding::Matching {
                "Confirm this program independently before planning the QC-only change."
            } else {resolution(state)}
        }))?;
        placements.push(id.clone());
        if !item.links.is_empty() {
            let mut required = vec![id];
            required.extend(item.references.iter().map(|p| step(p)));
            pairings.push((key, required, &item.links));
        }
    }
    for (key, required, links) in pairings {
        let id = format!("relationships/{}", super::super::path_key(key));
        graph.add(
            Task::Relationships(key.clone()),
            &id,
            Action::Verify,
            required,
            json!({"preset":key,"roles":links}),
        )?;
        cross_checks.push(id);
    }
    cross_checks.extend(placements);
    graph.add(
        Task::Recall,
        "recall",
        Action::Verify,
        cross_checks,
        json!({"requires":"independent_saved_readback_and_recall","verified":false}),
    )?;
    graph.add(
        Task::Preservation,
        "preservation",
        Action::Verify,
        vec!["recall".into()],
        json!({"scope":"all_destinations_except_proposed_creations","verified":false}),
    )?;

    // Replaying addresses and hashes does not assert model availability.
    // Keep every recovery blocker even if placement is idempotent.
    let projection = if conflicts.is_empty() {
        inventory.rehearse(items, &creates)?
    } else {
        Value::Null
    };
    let placement_ok = conflicts.is_empty() && inventory.simulated();
    blockers.extend(conflicts);
    if dependencies.migration {
        blockers.insert("Review the proposed profile migration before deployment".into());
    }
    let mut result = json!({
        "format":"rigzen.deployment-plan","version":1,"scope":scope,"layout_sha256":layout_sha256,
        "inventory":inventory.describe(),"dependencies":dependencies.report,"steps":graph.nodes,
        "summary":{"selected":items.len(),"proposed_creates":creates.len(),"matching":skips,
            "configuration_changes_if_clear":blockers.is_empty().then_some(creates.len())},
        "blockers":blockers,"placement_projection":projection,
        "offline_only":true,"device_access":false,"device_writes":0,"device_write_allowed":false,
        "execution_allowed":false,"hardware_ready":false,"saved":false,"recall_verified":false,
        "requires_fresh_preflight":true,"automatic_retry":false
    });
    if recalled > 0 {
        result["summary"]["recalled_unchanged"] = json!(recalled);
        result["summary"]["independent_qc_saved_bytes_verified"] = json!(false);
    }
    result.sort_all_objects();
    let review_sha256 = fingerprint("deployment-review-v1", &result)?;
    result["review_sha256"] = json!(review_sha256);
    Ok(Plan {
        steps: graph.nodes,
        positions,
        placements: addresses,
        placement_ok,
        blockers,
        review_sha256,
        review: result,
    })
}
