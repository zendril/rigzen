//! Durable recovery rehearsal. The only delivery is exclusive publication
//! into a simulated receiver. No live transport, permit or saved receipt.
use super::*;
use journal::{Header, Journal, Phase};
use plan::Action;
use receiver::Observation;

mod journal;
mod receiver;
mod run;
#[cfg(test)]
mod tests;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Area {
    Journal,
    Qc,
    H90,
}

/// An implementation must lock each area for the whole operation, publish
/// creates durably without replacement and replace only the checkpoint cache.
pub trait Storage {
    fn binding(&self, area: Area) -> Result<String>;
    fn names(&self, area: Area) -> Result<BTreeSet<String>>;
    fn read(&self, area: Area, name: &str) -> Result<Vec<u8>>;
    fn create(&mut self, area: Area, name: &str, bytes: &[u8]) -> Result<()>;
    fn checkpoint(&mut self, bytes: &[u8]) -> Result<()>;
}

pub fn new_binding(area: Area) -> Result<Vec<u8>> {
    let mut nonce = [0; 32];
    getrandom::fill(&mut nonce)
        .map_err(|_| anyhow::anyhow!("cannot generate simulation identity"))?;
    Ok(serde_json::to_vec(
        &json!({"format":"rigzen.simulation-binding","version":1,"area":area,"id":digest(&nonce)}),
    )?)
}

pub fn binding_id(area: Area, bytes: &[u8]) -> Result<String> {
    let info = crate::device_profile::strict_json(bytes)?;
    ensure!(
        info["format"] == "rigzen.simulation-binding"
            && info["version"] == 1
            && info["area"] == json!(area)
            && info["id"].as_str().is_some_and(checksum)
            && info.as_object().is_some_and(|m| m.len() == 4),
        "invalid simulated receiver or journal binding"
    );
    Ok(digest(bytes))
}

fn checksum(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Start,
    Resume,
    Inspect,
    Audit,
}

/// Test hooks only. No stop point ever authorizes retrying a recorded
/// intent. AfterSave is the lost acknowledgement window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Boundary {
    Preflight,
    Intent,
    AfterSave,
    Delivery,
    Readback,
    Persistence,
    Complete,
}

pub struct Stop<'a> {
    pub key: &'a str,
    pub after: Boundary,
}

type Slots = BTreeMap<String, String>;
type Bindings = BTreeMap<Area, String>;

#[derive(Deserialize)]
struct Step {
    id: String,
    action: Action,
    depends_on: Vec<String>,
}

struct Graph {
    steps: Vec<Step>,
    review: Value,
    placements: BTreeMap<String, usize>,
}

pub struct Job {
    layout: Layout,
    scope: Scope,
    layout_sha256: String,
    members: Vec<Member>,
    dependencies: Value,
}

impl Job {
    pub fn prepare(
        bytes: &[u8],
        scope: Scope,
        review: &recovery::Review<'_>,
        read: impl FnMut(&str) -> Result<Vec<u8>>,
    ) -> Result<Self> {
        let (layout, members, dependencies) = resolve(bytes, &scope, review, read)?;
        for m in &members {
            ensure!(
                m.settings.is_some(),
                "resolve the complete source for {} before rehearsal",
                m.key()
            );
        }
        Ok(Self {
            layout,
            scope,
            layout_sha256: digest(bytes),
            members,
            dependencies,
        })
    }

    pub fn areas(&self) -> BTreeSet<Area> {
        self.members
            .iter()
            .map(Member::area)
            .chain([Area::Journal])
            .collect()
    }

    fn bindings(&self, store: &impl Storage) -> Result<Bindings> {
        self.areas()
            .into_iter()
            .map(|area| Ok((area, store.binding(area)?)))
            .collect()
    }

    // Preserve the original graph on resume. Only a successfully decoded
    // and compared slot qualified as a match in the initial inventory.
    fn graph(&self, baseline: &Slots, unreadable: &BTreeSet<String>) -> Result<Graph> {
        let mut rows = Vec::new();
        let mut placements = BTreeMap::new();
        for (i, m) in self.members.iter().enumerate() {
            placements.insert(plan::step(m.key()), i);
            let address = m.address();
            let observation = if unreadable.contains(m.key()) {
                json!({"state":"unreadable"})
            } else if baseline.contains_key(&address) {
                json!({"state":"occupied","identity":address,"settings_sha256":m.settings})
            } else {
                json!({"state":"vacant"})
            };
            rows.push(json!({"destination":m.place,"observation":observation}));
        }
        let inventory = Inventory::simulation(&serde_json::to_vec(&json!({
            "format":"rigzen.deployment-simulation","version":1,"records":rows
        }))?)?;
        let (review, _) = plan::build(
            &self.layout,
            &self.members,
            self.scope.clone(),
            &inventory,
            self.dependencies.clone(),
            self.layout_sha256.clone(),
        )?;
        let steps = serde_json::from_value(review["steps"].clone())?;
        Ok(Graph {
            steps,
            review,
            placements,
        })
    }
}
