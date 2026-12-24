//! Archive evidence never mixes with hypothetical records. In particular a
//! missing observation is unknown. Only the explicit empty rehearsal assumes
//! that every selected position is vacant.
use super::*;
use crate::h90::install::ProgramGoal;
use crate::{capture::Qc, h90::install::Playlist};

#[cfg(test)]
mod history_tests;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Debug)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Finding {
    Unresolved,
    Unknown,
    Vacant,
    Matching,
    RecalledUnchanged,
    ModifiedManaged,
    Unrelated,
    OccupiedUnverified,
    Corrupt,
    Unreadable,
    Ambiguous,
    Protected,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Simulation {
    format: String,
    version: u8,
    records: Vec<Row>,
    #[serde(default)]
    managed: BTreeMap<String, String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    destination: Place,
    observation: Observation,
}
#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
enum Observation {
    Vacant {},
    Occupied {
        identity: String,
        settings_sha256: String,
    },
    Corrupt {},
    Unreadable {},
    Ambiguous {},
    Protected {},
}
type Records = BTreeMap<Place, Observation>;

#[derive(Default)]
struct Scenario {
    empty: bool,
    records: Records,
    managed: BTreeMap<String, String>,
    ambiguous: BTreeSet<String>,
}

fn valid_identity(id: &str) -> bool {
    !id.trim().is_empty() && id.trim() == id && id.len() <= 128 && !id.chars().any(char::is_control)
}

impl Scenario {
    fn parse(bytes: &[u8]) -> Result<Self> {
        let data: Simulation = source::change_document(bytes)?;
        ensure!(
            data.format == "rigzen.deployment-simulation" && data.version == 1,
            "expected deployment simulation v1"
        );
        let mut out = Self {
            managed: data.managed,
            ..Self::default()
        };
        let mut seen = BTreeSet::new();
        for (key, id) in &out.managed {
            ensure!(
                valid_identity(key) && valid_identity(id) && seen.insert(id),
                "invalid or duplicate simulated ownership"
            );
        }
        let mut identities = BTreeSet::new();
        for row in data.records {
            row.destination.validate()?;
            if let Observation::Occupied {
                identity,
                settings_sha256,
            } = &row.observation
            {
                ensure!(
                    valid_identity(identity)
                        && settings_sha256.len() == 64
                        && settings_sha256
                            .bytes()
                            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
                    "invalid simulated identity or settings digest"
                );
                if !identities.insert(identity.clone()) {
                    out.ambiguous.insert(identity.clone());
                }
            }
            ensure!(
                out.records
                    .insert(row.destination, row.observation)
                    .is_none(),
                "duplicate simulated position"
            );
        }
        Ok(out)
    }

    fn classify(&self, key: &str, place: &Place, hash: &str) -> Finding {
        match self.records.get(place) {
            None if self.empty => Finding::Vacant,
            None => Finding::Unknown,
            Some(Observation::Vacant {}) => Finding::Vacant,
            Some(Observation::Corrupt {}) => Finding::Corrupt,
            Some(Observation::Unreadable {}) => Finding::Unreadable,
            Some(Observation::Protected {}) => Finding::Protected,
            Some(Observation::Ambiguous {}) => Finding::Ambiguous,
            Some(Observation::Occupied {
                identity,
                settings_sha256,
            }) => {
                if self.ambiguous.contains(identity) {
                    return Finding::Ambiguous;
                }
                if self.managed.get(key).is_some_and(|id| id != identity)
                    || self
                        .managed
                        .iter()
                        .any(|(owner, id)| owner != key && id == identity)
                {
                    return Finding::Unrelated;
                }
                if settings_sha256 == hash {
                    Finding::Matching
                } else if self.managed.get(key) == Some(identity) {
                    Finding::ModifiedManaged
                } else {
                    Finding::Unrelated
                }
            }
        }
    }
}

/// Construction is deliberately exclusive. There is no conversion from a
/// report, working snapshot or simulation to a checked device archive.
pub struct Inventory<'a> {
    qc: BTreeMap<String, &'a Qc>,
    recalled: Option<Place>,
    h90: Option<&'a Playlist>,
    baseline: Option<&'a Playlist>,
    simulation: Option<Scenario>,
    stamp: String,
}

impl<'a> Inventory<'a> {
    pub fn archives(
        qc: &'a [Qc],
        h90: Option<&'a Playlist>,
        baseline: Option<&'a Playlist>,
    ) -> Result<Self> {
        let mut lists = BTreeMap::new();
        let mut bindings = BTreeMap::new();
        let mut unit = None;
        let mut seen = BTreeSet::new();
        for q in qc {
            let (setlist, device, list, stamp) = q.deployment_binding()?;
            ensure!(
                unit.replace(device).is_none_or(|old| old == device),
                "QC inventories belong to different units"
            );
            ensure!(
                seen.insert(list) && lists.insert(setlist.to_owned(), q).is_none(),
                "duplicate or ambiguous QC inventory"
            );
            bindings.insert(setlist, stamp);
        }
        ensure!(
            baseline.is_none() || h90.is_some(),
            "previous H90 inventory needs a current target"
        );
        let current = h90.map(|p| p.deployment_binding(baseline)).transpose()?;
        let stamp = fingerprint("deployment-inventories", &(bindings, current))?;
        Ok(Self {
            qc: lists,
            recalled: None,
            h90,
            baseline,
            simulation: None,
            stamp,
        })
    }

    pub fn simulated_empty() -> Self {
        Self {
            qc: BTreeMap::new(),
            recalled: None,
            h90: None,
            baseline: None,
            simulation: Some(Scenario {
                empty: true,
                ..Scenario::default()
            }),
            stamp: digest(b"rigzen.deployment.empty.v1"),
        }
    }

    pub fn simulation(bytes: &[u8]) -> Result<Self> {
        Ok(Self {
            simulation: Some(Scenario::parse(bytes)?),
            stamp: digest(bytes),
            ..Self::simulated_empty()
        })
    }

    /// Bind the original QC return to a later, independently captured selection.
    /// This can only prevent a redundant placement. It never establishes file
    /// contents, plugin entitlements or permission to change a device.
    pub fn with_qc_history(self, anchor: &source::ManualAnchor) -> Result<Self> {
        self.bind_return(anchor.returned_qc(), anchor.review())
    }

    fn bind_return(mut self, returned: &Qc, history: &Value) -> Result<Self> {
        ensure!(
            self.simulation.is_none() && self.recalled.is_none(),
            "expected one QC installation history with real target archives"
        );
        let (setlist, ..) = returned.deployment_binding()?;
        let current = self
            .qc
            .get(setlist)
            .context("missing later QC setlist capture")?;
        let (position, _, scene) = returned.clean_local_position()?;
        let successor = returned.scene_successor(current, scene)?;
        self.stamp = fingerprint(
            "deployment-recalled-qc-v1",
            &(&self.stamp, history, successor),
        )?;
        self.recalled = Some(Place::Qc {
            setlist: setlist.into(),
            position,
        });
        Ok(self)
    }

    pub(super) fn check_scope(&self, items: &[Member]) -> Result<()> {
        if let Some(place) = &self.recalled {
            ensure!(
                items.iter().any(|item| &item.place == place),
                "the selected layout does not include the recalled QC position"
            );
        }
        Ok(())
    }

    pub(super) fn simulated(&self) -> bool {
        self.simulation.is_some()
    }

    pub(super) fn describe(&self) -> Value {
        let mode = match &self.simulation {
            Some(s) if s.empty => "simulate_empty",
            Some(_) => "simulation",
            None => "archives",
        };
        json!({"mode":mode,"evidence_sha256":self.stamp,"freshness_proven":false,
            "qc_setlists":self.qc.keys().collect::<Vec<_>>(),"h90_inventory":self.h90.is_some(),
            "prior_h90_inventory":self.baseline.is_some()})
    }

    pub(super) fn compare(
        &self,
        item: &Member,
        blockers: &mut BTreeSet<String>,
    ) -> Result<Finding> {
        let key = &item.sound.logical_id.0;
        let Some(settings) = item.settings.as_deref() else {
            return Ok(Finding::Unresolved);
        };
        if let Some(scenario) = &self.simulation {
            return Ok(scenario.classify(key, &item.place, settings));
        }
        match &item.place {
            Place::Qc { setlist, position } => {
                let Some(q) = self.qc.get(setlist) else {
                    return Ok(Finding::Unknown);
                };
                let Some(grid) = item.qc.as_ref() else {
                    return Ok(Finding::Unknown);
                };
                let state = q.deployment_position(*position, grid, key, blockers)?;
                if state == Finding::OccupiedUnverified
                    && self.recalled.as_ref() == Some(&item.place)
                {
                    let actual = qc::source::Definition::read(q.working_grid()?)?;
                    if actual.encode()? == grid.encode()? {
                        return Ok(Finding::RecalledUnchanged);
                    }
                    blockers.insert(format!(
                        "{key}: requested QC settings differ from the recalled preset"
                    ));
                }
                Ok(state)
            }
            Place::H90 { slot } => {
                let Some(p) = self.h90 else {
                    return Ok(Finding::Unknown);
                };
                let goal = match &item.sound.configuration {
                    Configuration::Resolved(config) => {
                        ProgramGoal::Source(config.h90.as_ref().context("missing H90 member")?)
                    }
                    Configuration::H90Program(defined) => ProgramGoal::Portable(defined),
                    _ => return Ok(Finding::Unknown),
                };
                p.deployment_slot(*slot, goal, self.baseline, key, blockers)
            }
        }
    }

    /// Standalone source checks do not know about the layout's load role.
    /// Check the resolved grid with the same guard as a paired installation.
    pub(super) fn installation_blockers(
        &self,
        item: &Member,
        layout: &Layout,
        blockers: &mut BTreeSet<String>,
    ) -> Result<()> {
        let key = &item.sound.logical_id.0;
        if let (Place::Qc { setlist, .. }, Some(grid)) = (&item.place, &item.qc) {
            let paired = layout.presets[key].on_load.is_some();
            let capture = self.qc.get(setlist).copied();
            let review = qc::source::install::readiness(grid, capture, paired, None)?;
            let issues: Vec<String> = serde_json::from_value(review["blockers"].clone())?;
            for reason in issues {
                blockers.insert(format!("Review {key} before installation (qc.{reason})"));
            }
        }
        for reason in &item.sound.reconstruction.deployment_blockers {
            if reason.starts_with("h90.") || reason == "unverified_qc_model_layouts" {
                blockers.insert(format!("Review {key} before installation ({reason})"));
            }
        }
        Ok(())
    }

    /// Reclassify the projected map, leaving every unselected record intact.
    /// This is an idempotence check of placements, never a simulated receipt.
    pub(super) fn rehearse(&self, items: &[Member], creates: &BTreeSet<String>) -> Result<Value> {
        let Some(input) = &self.simulation else {
            return Ok(Value::Null);
        };
        let mut next = Scenario {
            empty: input.empty,
            records: input.records.clone(),
            managed: input.managed.clone(),
            ambiguous: input.ambiguous.clone(),
        };
        let mut occupied = BTreeSet::new();
        for row in next.records.values() {
            if let Observation::Occupied { identity, .. } = row {
                occupied.insert(identity.clone());
            }
        }
        occupied.extend(next.managed.values().cloned());
        for member in items {
            let key = &member.sound.logical_id.0;
            if creates.contains(key) {
                let settings = member
                    .settings
                    .as_ref()
                    .context("missing simulated settings")?;
                ensure!(
                    next.classify(key, &member.place, settings) == Finding::Vacant,
                    "simulated destination changed"
                );
                let mut identity = fingerprint("simulated-placement", &(key, &member.place))?;
                while !occupied.insert(identity.clone()) {
                    identity = digest(identity.as_bytes());
                }
                next.managed.insert(key.clone(), identity.clone());
                next.records.insert(
                    member.place.clone(),
                    Observation::Occupied {
                        identity,
                        settings_sha256: settings.clone(),
                    },
                );
            }
        }
        for item in items {
            ensure!(
                next.classify(
                    &item.sound.logical_id.0,
                    &item.place,
                    item.settings
                        .as_deref()
                        .context("missing simulated settings")?
                ) == Finding::Matching,
                "simulated replay changed"
            );
        }
        let unchanged = input
            .records
            .iter()
            .filter(|(place, _)| !items.iter().any(|m| m.place == **place))
            .collect::<Vec<_>>();
        ensure!(
            unchanged
                .iter()
                .all(|(p, old)| next.records.get(p) == Some(*old)),
            "unrelated simulated destination changed"
        );
        Ok(
            json!({"scope":"placement_only","simulated_creates":creates.len(),"repeat_configuration_changes":0,
            "unrelated_records_checked":unchanged.len(),"unrelated_records_preserved":true,
            "saved_on_device":false,"recall_verified":false}),
        )
    }
}
