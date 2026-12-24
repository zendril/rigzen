//! Configuration coverage is descriptive, scoped and derived. It has no
//! authority over selection, delivery, journal replay or a device permit.
use super::*;
use catalog::Class;
use configuration::Requirements;

mod catalog;
mod facts;
mod fields;
#[cfg(test)]
mod tests;

pub fn capabilities(device: Option<Device>) -> Value {
    catalog::reference(device)
}

pub(super) fn validate(device: Device, requirements: &Requirements) -> Result<()> {
    let rules = catalog::matrix(device);
    let valid = |s: &str, len: usize| {
        !s.is_empty() && s.len() <= len && s.trim() == s && !s.chars().any(char::is_control)
    };
    ensure!(
        requirements.values().map(BTreeMap::len).sum::<usize>() <= 256,
        "too many device requirements"
    );
    for (area, values) in requirements {
        ensure!(
            rules.get(area.as_str()).is_some_and(|r| r.classification
                == Class::RequiresManualProvisioning
                || area == "other"),
            "unknown or non-manual configuration area {area}"
        );
        let mut keys = BTreeSet::new();
        ensure!(
            !values.is_empty()
                && values.iter().all(|(label, value)| valid(label, 96)
                    && keys.insert(label.to_lowercase())
                    && valid(value, 512)),
            "expected unique manual setting names and short, nonempty text values"
        );
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Evidence {
    Unverified,
    RecalledUnchanged,
    ArchiveMatch,
    ProjectedMatch,
    Pending,
    Uncertain,
    Held,
    SimulatedReadback,
    SimulatedComplete,
}

pub(super) struct Report {
    data: Value,
    keys: Vec<String>,
}

impl Report {
    pub(super) fn new(
        layout: &Layout,
        items: &[Member],
        scope: &Scope,
        plan: &Value,
    ) -> Result<Self> {
        let full = matches!(scope, Scope::Rig);
        let mut devices = BTreeMap::new();
        let mut open = Vec::new();
        let manifest = &plan["dependencies"]["manifest"];
        for device in [Device::Qc, Device::H90] {
            let Some(requirements) = layout.requirements(device) else {
                continue;
            };
            let selected = items
                .iter()
                .filter(|m| {
                    matches!(
                        (device, &m.place),
                        (Device::Qc, Place::Qc { .. }) | (Device::H90, Place::H90 { .. })
                    )
                })
                .collect::<Vec<_>>();
            if selected.is_empty() && !full {
                continue;
            }
            let rules = catalog::matrix(device);
            let mut declarations = vec![];
            for (area, values) in requirements {
                for (setting, value) in values {
                    declarations.push(json!({"area":area,"setting":setting,"expected":value,
                        "classification":rules[area.as_str()].classification,"verified":false}));
                }
            }
            for (area, rule) in &rules {
                if rule.classification != Class::FullyManaged {
                    open.push(
                        json!({"device":device,"area":area,"classification":rule.classification}),
                    );
                }
            }
            let mut info = json!({"areas":rules,"selected":selected.len(),
                "verify_only":!selected.is_empty() && selected.iter().all(|m|m.verify_only),
                "requirements":declarations,"prerequisites":facts::prerequisites(device,manifest)});
            if device == Device::H90
                && let Some((channel, first_pc)) = layout.pedal_mapping()
            {
                info["declared_mapping"] =
                    json!({"channel":channel,"first_pc":first_pc,"verified_on_device":false});
            }
            devices.insert(device, info);
        }
        let mut members = BTreeMap::new();
        let mut keys = vec![];
        for item in items {
            let key = item.key();
            let dependencies = &manifest["members"][key];
            let requirements = item.sound.reconstruction.remaining(true);
            let mut value = json!({"definition":fields::assess(item,&requirements)?,
                "destination":item.place,"verify_only":item.verify_only,
                "source_revision":item.sound.revision,"desired_settings_sha256":item.settings,
                "relationships":item.links,"physical_restore_verified":false});
            if matches!(item.place, Place::Qc { .. }) {
                value["asset_loaders"] = json!(facts::loaders(dependencies));
            }
            keys.push(key.to_owned());
            members.insert(key, value);
        }
        let data = json!({
            "format":"rigzen.configuration-coverage","version":1,
            "scope":scope,"full_layout_selected":full,"declared_sounds":layout.programs.len()+layout.presets.len(),
            "selected_sounds":items.len(),"review_sha256":plan["review_sha256"],
            "classifications":BTreeMap::from(catalog::LEGEND),"devices":devices,
            "members":members,"outside_automatic_restore":open,"physical_blockers":plan["blockers"],
            "full_device_restore_complete":false,"hardware_ready":false,"device_access":false,
            "device_writes":0,"device_write_allowed":false,"listening_verified":false,"offline_only":true
        });
        Ok(Self { data, keys })
    }

    pub(super) fn plan(
        mut self,
        inventory: &Inventory<'_>,
        positions: &[plan::Position],
    ) -> Result<Value> {
        ensure!(
            self.keys.len() == positions.len(),
            "incomplete placement review"
        );
        let mut evidence = BTreeMap::new();
        for (key, p) in self.keys.iter().zip(positions) {
            self.data["members"][key]["position_review"] = json!(p);
            let state = match (p.state, inventory.simulated()) {
                (Finding::Matching, true) => Evidence::ProjectedMatch,
                (Finding::Matching, false) => Evidence::ArchiveMatch,
                (Finding::RecalledUnchanged, false) => Evidence::RecalledUnchanged,
                _ => Evidence::Unverified,
            };
            evidence.insert(key.clone(), state);
        }
        self.data["inventory"] = inventory.describe();
        self.finish("plan", evidence)
    }

    pub(super) fn rehearsal(
        mut self,
        evidence: BTreeMap<String, Evidence>,
        issues: &impl Serialize,
        complete: bool,
        head: &str,
        observations: &str,
    ) -> Result<Value> {
        self.data["simulation_complete"] = json!(complete);
        self.data["issues"] = json!(issues);
        self.data["journal_head"] = json!(head);
        self.data["observations_sha256"] = json!(observations);
        self.finish("rehearsal", evidence)
    }

    fn finish(mut self, context: &str, evidence: BTreeMap<String, Evidence>) -> Result<Value> {
        let mut counts = BTreeMap::new();
        for key in &self.keys {
            let status = evidence.get(key).context("missing configuration outcome")?;
            self.data["members"][key]["evidence"] = json!(status);
            *counts.entry(status).or_insert(0usize) += 1;
        }
        self.data["context"] = json!(context);
        self.data["sound_outcomes"] = json!(counts);
        self.data.sort_all_objects();
        self.data["coverage_sha256"] = fingerprint("configuration-coverage-v1", &self.data)?.into();
        Ok(self.data)
    }
}
