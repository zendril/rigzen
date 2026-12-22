//! Optional, evidence-bound additions to an otherwise reviewed profile.
//! A report cannot be loaded as a permit. Rebuild the inventory in this
//! process and check the exact reviewed scope before opening a transport.
use super::*;
use std::sync::OnceLock;

pub(crate) mod measured;
mod object;
#[cfg(test)]
mod tests;

type Key = (u32, usize, bool);

#[derive(Default)]
pub(in crate::inventory) struct Direct {
    device: Option<String>,
    keys: BTreeSet<Key>,
}

impl Direct {
    pub(in crate::inventory) fn bind(&mut self, book: &Catalog) -> Result<()> {
        if let (Some(_), Some(device)) = book.inventory_scope()? {
            self.device = Some(device.into());
        }
        Ok(())
    }

    pub(in crate::inventory) fn observe(
        &mut self,
        book: &Catalog,
        row: &Row,
        model: u32,
        index: usize,
    ) {
        if self.device.is_none() || model == 16005 {
            return;
        }
        let Some(c) = crate::qc::models::control(model, index) else {
            return;
        };
        let Some(range) = c.range() else { return };
        if !c.build || c.condition.is_some() || !reversible(row, range) {
            return;
        }
        for scene in [false, true] {
            if !c.live(scene)
                && (!scene || (row.stages.scene == Supported && book.scene_trial(model, index)))
            {
                self.keys.insert((model, index, scene));
            }
        }
    }
}

fn reversible(row: &Row, range: crate::qc::catalog::Range) -> bool {
    let e = &row.evidence;
    row.kind == "qc_parameter"
        && row.stages.live == Supported
        && row.stages.reverse == Supported
        && e["working_trial"] == true
        && e["session_key"] == true
        && e["domain"] == "continuous"
        && e["type"] == "float"
        && e["label"] == range.name
        && e["unit"] == range.unit
        && e["min"].as_f64() == Some(range.min)
        && e["max"].as_f64() == Some(range.max)
        && e["sidechain"] == false
        && ["group", "requires", "requires_all", "requires_one_of"]
            .iter()
            .all(|&k| e[k].is_null())
        && [range.min, range.max]
            .into_iter()
            .all(|v| range.accepts(v, range.unit))
        && [0., 0.5, 1.].into_iter().all(|v| {
            range
                .display(v)
                .and_then(|n| range.normalize(n))
                .is_some_and(|x| (v - x).abs() < 1e-9)
        })
        && !range.accepts(f64::NAN, range.unit)
        && !range.accepts(range.min.next_down(), range.unit)
        && !range.accepts(range.max.next_up(), range.unit)
        && !range.accepts(range.min, "")
}

/// Request only operations for the specified device.
pub fn propose_for(inventory: &Inventory, device: &str) -> Result<DeviceProfile> {
    match device {
        "qc" => propose(inventory),
        "h90" => measured::propose(inventory),
        _ => anyhow::bail!("unknown device profile"),
    }
}

/// Produce a normal, offline-only QC profile. The file requests operations
/// by index. It contains no device ID, trial results or permission.
pub fn propose(inventory: &Inventory) -> Result<DeviceProfile> {
    device_profile::require_live()?;
    propose_qc(inventory, device_profile::current("qc")?)
}

fn propose_qc(inventory: &Inventory, mut profile: DeviceProfile) -> Result<DeviceProfile> {
    ensure!(
        !inventory.direct.keys.is_empty(),
        "no new verified QC copy edits in these inputs"
    );
    profile.revision = profile
        .revision
        .checked_add(1)
        .context("QC revision overflow")?;
    for model in profile.sections.get_mut("models").unwrap()["models"]
        .as_array_mut()
        .unwrap()
    {
        model
            .as_object_mut()
            .context("QC model")?
            .remove("direct_trials");
        let mut requests = Vec::new();
        for &(id, index, scene) in &inventory.direct.keys {
            if model["id"] == id {
                requests.push(json!({"index":index,"scene":scene}));
            }
        }
        if !requests.is_empty() {
            model["direct_trials"] = json!(requests);
        }
    }
    profile.validate()?;
    Ok(profile)
}

struct Approval {
    device: String,
    digest: String,
    count: usize,
    displays: BTreeSet<String>,
    direct: Direct,
}

static APPROVED: OnceLock<Approval> = OnceLock::new();

pub(crate) fn direct(device: &str, model: u32, index: usize, scene: bool) -> bool {
    APPROVED
        .get()
        .is_some_and(|a| a.direct.permits(device, (model, index, scene)))
}

impl Direct {
    fn permits(&self, device: &str, key: Key) -> bool {
        self.device.as_deref() == Some(device) && self.keys.contains(&key)
    }
}

pub(crate) fn receipt(device: &str) -> Option<Value> {
    let a = APPROVED.get().filter(|a| a.device == device)?;
    Some(json!({"review_sha256":a.digest,"operations":a.count,"hardware_authorized":false}))
}

fn qc(
    inventory: &Inventory,
    remaining: &mut DeviceProfile,
    cases: &mut Vec<Value>,
) -> Result<Direct> {
    let mut direct = Direct {
        device: inventory.direct.device.clone(),
        ..Default::default()
    };
    for m in remaining.sections.get_mut("models").unwrap()["models"]
        .as_array_mut()
        .unwrap()
    {
        let Some(requests) = m.as_object_mut().unwrap().remove("direct_trials") else {
            continue;
        };
        let id = u32::try_from(m["id"].as_u64().context("QC ID")?)?;
        for request in requests
            .as_array()
            .context("expected QC direct trial list")?
        {
            let index = usize::try_from(request["index"].as_u64().context("missing QC index")?)?;
            let scene = request["scene"].as_bool().context("missing scene scope")?;
            let key = (id, index, scene);
            let passed = inventory.direct.keys.contains(&key) && direct.device.is_some();
            if passed {
                direct.keys.insert(key);
            }
            cases.push(json!({"model":id,"index":index,"operation":if scene{"copy_active_scene"}else{"copy_shared"},
                "passed":passed, "reason":if passed{"matching_reversal_and_scale"}else{"needs_matching_unconditional_reversal"}}));
        }
    }
    Ok(direct)
}

fn evaluate(inventory: &Inventory, candidate: &DeviceProfile) -> Result<(Value, Approval)> {
    let device = candidate.device.as_str();
    candidate.require_current()?;
    candidate.validate()?;
    let base = device_profile::embedded(device)?;
    ensure!(
        inventory.header[device]["firmware"] == base.firmware,
        "missing matching firmware evidence"
    );
    let mut remaining = candidate.clone();
    let mut cases = Vec::new();
    let mut displays = BTreeSet::new();
    let direct = if device == "qc" {
        qc(inventory, &mut remaining, &mut cases)?
    } else {
        displays = measured::check(inventory, &base, &mut remaining, &mut cases)?;
        object::check(inventory, &base, &mut remaining, &mut cases)?;
        Direct::default()
    };
    let unchanged = remaining.reviewed_bindings(&base);
    let passed = cases.iter().filter(|c| c["passed"] == true).count();
    let ready = unchanged
        && !cases.is_empty()
        && passed == cases.len()
        && candidate.revision > base.revision;
    let prefix = format!("{device}/");
    let inputs: BTreeMap<_, _> = inventory
        .scopes
        .iter()
        .filter(|(k, _)| k.as_str() == device || k.starts_with(&prefix))
        .collect();
    let mut report = json!({"format":"rigzen.profile-qualification","version":1,"reference":stamp(&base),
        "candidate":stamp(candidate),"inputs_sha256":hash(&inputs)?,"operations":cases,
        "passed":passed,"requested":cases.len(),"other_bindings_reviewed":unchanged,
        "revision_increased":candidate.revision>base.revision,"qualified":ready,"device_access":false,
        "device_writes":0,"hardware_authorized":false,"saved":false,"recall_verified":false,"listening_verified":false});
    let digest = hash(&report)?;
    if ready {
        report["review_sha256"] = json!(digest);
    }
    Ok((
        report,
        Approval {
            device: device.into(),
            digest,
            count: passed,
            displays,
            direct,
        },
    ))
}

pub fn review(inventory: &Inventory, device: &str) -> Result<Value> {
    Ok(evaluate(inventory, &device_profile::current(device)?)?.0)
}

/// Activation is startup-only. Every reader sees the same pinned profile.
/// A mixed selection with a second unreviewed profile cannot pass require_live.
pub fn activate(inventory: &Inventory, device: &str, digest: &str) -> Result<()> {
    device_profile::require_only_pending(device)?;
    let (report, approval) = evaluate(inventory, &device_profile::current(device)?)?;
    ensure!(
        report["qualified"] == true && digest == approval.digest,
        "qualification failed or review changed"
    );
    ensure!(
        APPROVED.set(approval).is_ok(),
        "qualification already selected"
    );
    device_profile::require_live()
}
