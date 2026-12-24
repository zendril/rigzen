//! A short two-mic plugin layout has paired empty room dependency lists.
//! Preserve the whole cell and mask. Neither those lists nor a room setting
//! can authorize a write. Only the two named polarity bits are candidates.
use super::super::super::PolarityStart;
use super::*;
use crate::qc::{preset::ParamValue, profile::CabinetPolarity, wire::catalog_compare as compare};

impl Catalog {
    fn polarity_layout(&self, id: u32) -> Result<&CabinetPolarity> {
        let rule = RULES
            .cabinet_polarity
            .as_ref()
            .context("no QC polarity profile")?;
        let overrides = rule
            .models
            .get(&id)
            .context("unreviewed QC polarity model")?;
        let index = &self.0.definitions;
        let model = index.models.get(&id).context("missing QC polarity model")?;
        let root = index
            .models
            .get(&rule.parent)
            .context("missing QC cabinet parent")?;
        let mut parents = Vec::new();
        let params = index.layout(id, &mut parents)?;
        ensure!(
            parents == [rule.parent]
                && root.parent.is_none()
                && root.category == rule.parent / 1000
                && root.metadata.len() == 1
                && root.metadata.get("hidden").is_some_and(|s| s == "true")
                && model.category == id / 1000
                && model.metadata.is_empty()
                && [root, model]
                    .iter()
                    .all(|m| m.plugin == Some(rule.package[0]) && m.sku == Some(rule.package[1]))
                && params.len() == rule.parameters
                && model.params.len() == overrides.len()
                && self.spec(id)?.generated(),
            "wrong QC polarity layout, inheritance or package"
        );
        let excluded =
            shared::empty_room_levels(&params).context("unrecognized QC room level pair")?;
        let cabinet = self.cabinet_trial(id)?;
        ensure!(
            cabinet.probes.iter().map(|p| p.index).eq([
                RULES.cabinet.mic_bypass_indices[0],
                RULES.cabinet.mic_level_indices[0],
                RULES.cabinet.mic_bypass_indices[1],
                RULES.cabinet.mic_level_indices[1],
                rule.room_switches[0],
                rule.room_switches[1]
            ]),
            "changed QC microphone or room addresses"
        );
        for (i, p) in params.iter().enumerate() {
            ensure!(
                p.replace == overrides.contains(&i).then(|| i.to_string())
                    && !p.fields.contains_key("linkedSceneMode")
                    && !p.fields.contains_key("dynamic")
                    && (excluded.contains(&i)
                        || ["toggleOn", "toggleOff", "toggleStep"]
                            .iter()
                            .all(|key| !p.fields.contains_key(*key))),
                "unexpected QC polarity dependency or override at {i}"
            );
        }
        let selector = &RULES.cabinet.factory_selector;
        for i in selector.indices {
            let p = params[i];
            ensure!(
                p.name == selector.name
                    && p.kind == selector.kind
                    && p.fields == selector.fields
                    && p.default.as_ref().is_some_and(|s| !s.is_empty()),
                "unrecognized QC microphone selector"
            );
        }
        for i in rule.indices {
            let p = params[i];
            ensure!(
                p.name == "phi"
                    && p.kind == "switch"
                    && p.fields == rule.fields
                    && p.default.as_deref() == Some("0")
                    && matches!(Domain::parse(p), Some(Domain::Switch)),
                "unrecognized QC polarity bit at {i}"
            );
        }
        let mode = &RULES.cabinet.hidden_room.mode;
        let p = params[rule.mode];
        ensure!(
            p.name == mode.name
                && p.kind == mode.kind
                && p.fields == mode.fields
                && p.default.as_deref() == Some(mode.default),
            "unrecognized QC plugin mode"
        );
        for (i, label) in rule
            .room_distances
            .into_iter()
            .zip(["ROOM L DIST.", "ROOM R DIST."])
        {
            let p = params[i];
            ensure!(
                p.name == label
                    && p.kind == "comboBox"
                    && p.default.as_deref() == Some("0")
                    && p.fields.len() == 5
                    && p.fields.get("units").is_some_and(String::is_empty)
                    && p.fields
                        .get("stepNames")
                        .is_some_and(|s| s == "Close,Mid,Far")
                    && matches!(Domain::parse(p), Some(Domain::Choice { base: 0, .. })),
                "unrecognized QC room distance layout"
            );
        }
        Ok(rule)
    }

    // Called only during checked offline replay. A missing measurement
    // denies v25 eligibility without invalidating a historical shared run.
    fn polarity_start(
        &self,
        trial: &Trial,
        passed: &BTreeSet<usize>,
        grid: &[u8],
        version: u8,
    ) -> Result<[String; 2]> {
        let id = trial.id;
        let rule = self.polarity_layout(id)?;
        let required = if version == 6 {
            [rule.indices, rule.room_switches, rule.room_distances]
        } else {
            [
                RULES.cabinet.mic_bypass_indices,
                RULES.cabinet.mic_level_indices,
                rule.room_switches,
            ]
        };
        ensure!(
            passed.len() == 6
                && trial.probes.len() == 6
                && required.into_iter().flatten().all(|i| passed.contains(&i)),
            "incomplete QC cabinet reversals"
        );
        compare::check_bypass_address(grid, 2, 0, trial)?;
        ensure!(
            !compare::bypass_at(grid, 2, 0, id)?.0,
            "unexpected QC cabinet bypass"
        );
        let params = self.0.definitions.layout(id, &mut vec![])?;
        for (i, p) in params.into_iter().enumerate() {
            if p.kind == "string" {
                let text = p.default.as_ref().context("missing QC cabinet selector")?;
                let (_, projected) = compare::project_selector(
                    grid,
                    2,
                    0,
                    id,
                    i,
                    ParamValue::from_text(text.clone()),
                    false,
                )?;
                ensure!(
                    projected == grid,
                    "QC selector differs from its declared default"
                );
            } else {
                let table = compare::numeric_table(grid, 2, 0, id, i, false)?;
                table.require_shared(grid)?;
                if rule.indices.contains(&i)
                    || rule.room_switches.contains(&i)
                    || rule.room_distances.contains(&i)
                    || i == rule.mode
                {
                    ensure!(
                        table.values[0].to_bits() == 0,
                        "unexpected QC cabinet switch or mode"
                    );
                }
            }
        }
        compare::cabinet_start(grid)
    }

    pub(in crate::qc) fn polarity_observation(
        &self,
        trial: &Trial,
        passed: &BTreeSet<usize>,
        grid: &[u8],
        version: u8,
    ) -> Option<(u32, Option<[String; 2]>)> {
        RULES.cabinet_polarity.as_ref()?.models.get(&trial.id)?;
        Some((
            trial.id,
            self.polarity_start(trial, passed, grid, version).ok(),
        ))
    }

    pub(in crate::qc) fn record_polarity_starts(
        &mut self,
        version: u8,
        approval: &str,
        observed_us: u64,
        starts: BTreeMap<u32, Option<[String; 2]>>,
    ) -> Result<()> {
        for (id, fingerprints) in starts {
            let key = (id, version);
            if let Some(prior) = self.6.polarity_starts.get_mut(&key) {
                if prior.as_ref().map(|s| &s.fingerprints) != fingerprints.as_ref() {
                    *prior = None;
                    let rule = RULES
                        .cabinet_polarity
                        .as_ref()
                        .context("missing QC polarity rules")?;
                    ensure!(
                        !rule.indices.iter().any(|&i| self.scene_trial(id, i)),
                        "conflicting verified QC cabinet insertions"
                    );
                }
            } else {
                self.6.polarity_starts.insert(
                    key,
                    fingerprints.map(|fingerprints| PolarityStart {
                        approval: approval.into(),
                        observed_us,
                        fingerprints,
                    }),
                );
            }
        }
        Ok(())
    }

    pub(in crate::qc) fn cabinet_polarity_probes(
        &self,
        trial: &mut Trial,
        fresh_us: u64,
    ) -> Result<Value> {
        let id = trial.id;
        let rule = self.polarity_layout(id)?;
        let get = |version| {
            self.6.polarity_starts.get(&(id,version)).and_then(Option::as_ref)
            .with_context(||format!("need a complete v{version} reversal and consistent cabinet start on this QC for {id}"))
        };
        let a = get(6)?;
        let b = get(11)?;
        ensure!(
            self.cabinet_verified(id)
                && trial.assets.is_empty()
                && a.approval != b.approval
                && a.observed_us != b.observed_us
                && a.observed_us.max(b.observed_us) < fresh_us
                && a.fingerprints == b.fingerprints,
            "need matching independent cabinet insertions and a newer blank"
        );
        let scope = self.session_controls(trial)?;
        let mut probes = Vec::new();
        for mut p in self.gated_trial(id)?.probes {
            if !rule.indices.contains(&p.index) {
                continue;
            }
            let scale = scope
                .numeric
                .get(&p.key)
                .context("missing QC shared polarity reversal")?;
            ensure!(
                p.key == format!("phi [{}]", p.index)
                    && scale.index == p.index
                    && scale.verified_edit
                    && scale.extended == p.extended
                    && p.gate.is_none()
                    && p.second_gate.is_none()
                    && p.extended.as_ref().is_some_and(
                        |e| e.mode.is_none() && e.labels == [json!(false), json!(true)]
                    )
                    && scale.observed.map(f32::to_bits) == Some(0)
                    && p.expected.to_bits() == 0
                    && p.target == 1.,
                "changed QC polarity setting or shared reversal"
            );
            p.measured_start = Some(p.expected);
            probes.push(p);
        }
        ensure!(
            probes.iter().map(|p| p.index).eq(rule.indices),
            "need both QC polarity reversals"
        );
        trial.probes = probes;
        Ok(
            json!({"model":id,"plugin":trial.plugin,"shared_v6_plan":a.approval,"shared_v11_plan":b.approval,
            "cell_and_mask_sha256":a.fingerprints}),
        )
    }
}
