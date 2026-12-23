//! Three-way comparison in decoded, native-quantized units. Only an explicit
//! change of intent owns a setting. Never adopt unrelated opaque state.
use super::*;
use crate::sound::revision::{Decision, compare};

pub(in crate::qc::source::install) struct Delta {
    pub(in crate::qc::source::install) goal: Definition,
    pub(in crate::qc::source::install) steps: Vec<Action>,
    pub(in crate::qc::source::install) report: Value,
    conflicts: Vec<Conflict>,
    selectors_resolved: bool,
    // Keep typed addresses independently of the human-readable diff.
    pending: Vec<ManualEdit>,
}

#[derive(Clone, serde::Serialize)]
pub(super) struct ManualChange {
    control: String,
    previous: Value,
    working: Value,
    requested: Value,
}

#[derive(serde::Serialize)]
#[serde(untagged)]
pub(super) enum Conflict {
    Setting(ManualChange),
    Mode {
        control: String,
        reason: &'static str,
        working: bool,
        requested: bool,
        required_by: String,
    },
}

struct ManualEdit {
    at: String,
    control: String,
    scene: Option<char>,
    value: Value,
}

#[derive(Default)]
struct Merge {
    candidate_levels: BTreeSet<String>,
    mic_menus: BTreeMap<(String, usize), MicMap>,
    manual: Vec<ManualChange>,
    pending: Vec<ManualChange>,
    edits: Vec<ManualEdit>,
    conflicts: Vec<Conflict>,
}

impl Merge {
    fn scalar<T: PartialEq + Clone>(
        &mut self,
        site: (&str, &str, Option<char>),
        old: &T,
        seen: &mut T,
        next: &mut T,
        show: impl Fn(&T) -> Value,
    ) {
        if old == seen {
            return;
        }
        let (at, control, scene) = site;
        let key = match scene {
            Some(letter) => format!("{at}.{control}.{letter}"),
            None => format!("{at}.{control}"),
        };
        let detail = ManualChange {
            control: key,
            previous: show(old),
            working: show(seen),
            requested: show(next),
        };
        let decision = compare(Some(old), seen, next);
        self.manual.push(detail.clone());
        if decision == Decision::Preserve {
            next.clone_from(seen);
            self.edits.push(ManualEdit {
                at: at.into(),
                control: control.into(),
                scene,
                value: detail.working.clone(),
            });
            self.pending.push(detail);
        } else if decision == Decision::Conflict {
            self.conflicts.push(Conflict::Setting(detail));
        }
        // Only these explained differences may disappear from the final
        // byte comparison with the previously authorized definition.
        seen.clone_from(old);
    }

    fn table<T: PartialEq + Clone>(
        &mut self,
        at: &str,
        control: &str,
        old: &States<T>,
        seen: &mut States<T>,
        next: &mut States<T>,
        show: impl Fn(&T) -> Value + Copy,
    ) -> Result<()> {
        match (old, seen, next) {
            (States::Shared(a), States::Shared(b), States::Shared(c)) => {
                self.scalar((at, control, None), a, b, c, show)
            }
            (States::Scenes(a), States::Scenes(b), States::Scenes(c)) => {
                for letter in SCENES {
                    self.scalar(
                        (at, control, Some(letter)),
                        &a[&letter],
                        b.get_mut(&letter).context("missing working scene")?,
                        c.get_mut(&letter).context("missing requested scene")?,
                        show,
                    );
                }
            }
            (States::Shared(a), States::Shared(b), States::Scenes(_)) => {
                ensure!(
                    a == b,
                    "manual change at {at}.{control} conflicts with a new scene assignment"
                );
            }
            (States::Scenes(_), States::Scenes(_), States::Shared(_)) => {
                anyhow::bail!("cannot remove the scene assignment at {at}.{control} in place")
            }
            _ => anyhow::bail!(
                "manual assignment change at {at}.{control}. Preserve the working grid before continuing"
            ),
        }
        Ok(())
    }

    fn model(&mut self, at: &str, old: &Model, seen: &mut Model, next: &mut Model) -> Result<()> {
        ensure!(
            old.id == seen.id
                && old.id == next.id
                && old.parameters.len() == seen.parameters.len()
                && old.parameters.len() == next.parameters.len(),
            "working model or layout changed at {at}"
        );
        // A manual turn on a supported cabinet can precede the first YAML
        // override. A simulation on another cabinet grants no such scope.
        let levels = self.candidate_levels.contains(at)
            || models::model(old.id).is_some_and(|m| m.tone_mic_db.is_some());
        for (i, c) in models::fields(old.id)
            .context("unknown QC model")?
            .iter()
            .enumerate()
        {
            let p = &old.parameters[i];
            if levels
                && let Some(scale) = models::mic_level(old.id, i)
                && p.expression.is_none()
                && matches!(p.values, States::Shared(_))
            {
                let s = &mut seen.parameters[i].values;
                let n = &mut next.parameters[i].values;
                for states in [&p.values, &*s, &*n] {
                    ensure!(
                        matches!(states, States::Shared(v) if level::display(scale,v).is_some()),
                        "invalid or assigned microphone level at {at}"
                    );
                }
                self.table(at, &level::key(old.id, i), &p.values, s, n, |v| {
                    level::display(scale, v).unwrap_or_default()
                })?;
                continue;
            }
            if matches!(c.domain, Domain::Mic)
                && let Some(menu) = self.mic_menus.get(&(at.to_owned(), i))
            {
                let s = &mut seen.parameters[i].values;
                let n = &mut next.parameters[i].values;
                for v in [&p.values, &*s, &*n] {
                    ensure!(
                        matches!(v,States::Shared(Value::String(k)) if k=="Simulated mic" || menu.contains(old.id,i,k)),
                        "unknown or assigned microphone on {at}"
                    );
                }
                self.table(at, &setting_key(old.id, i), &p.values, s, n, Value::clone)?;
                continue;
            }
            if !supports(c, matches!(p.values, States::Scenes(_))) || p.expression.is_some() {
                continue;
            }
            self.table(
                at,
                &setting_key(old.id, i),
                &p.values,
                &mut seen.parameters[i].values,
                &mut next.parameters[i].values,
                |v| display(old.id, i, v),
            )?;
        }
        Ok(())
    }

    fn reconcile(
        &mut self,
        old: &Definition,
        working: &Definition,
        new: &mut Definition,
    ) -> Result<()> {
        let mut observed = working.clone();
        observed.name.clone_from(&old.name);
        for (r, row) in old.rows.iter().enumerate() {
            let now = &mut observed.rows[r];
            let target = &mut new.rows[r];
            if r == 0 {
                self.model("R1.input", &row.input, &mut now.input, &mut target.input)?;
            }
            if r == 2 && matches!(row.split_points.as_slice(),[p] if p.split>=0) {
                self.model(
                    "R3.mixer",
                    row.mixer.as_ref().context("missing baseline mixer")?,
                    now.mixer.as_mut().context("missing working mixer")?,
                    target.mixer.as_mut().context("missing requested mixer")?,
                )?;
            }
            if row.output_port == 19 {
                self.model(
                    &format!("R{}.output", r + 1),
                    &row.output,
                    &mut now.output,
                    &mut target.output,
                )?;
            }
            for (c, cell) in row.cells.iter().enumerate() {
                let Some(a) = cell else { continue };
                let at = format!("R{}C{}", r + 1, c + 1);
                let b = now.cells[c]
                    .as_mut()
                    .with_context(|| format!("{at} is now empty"))?;
                let target_cell = target.cells[c].as_mut().context("missing tone cell")?;
                self.model(&at, &a.model, &mut b.model, &mut target_cell.model)?;
                self.table(
                    &at,
                    "bypass",
                    &a.bypass,
                    &mut b.bypass,
                    &mut target_cell.bypass,
                    |v| json!(v),
                )?;
            }
        }
        ensure!(
            old.encode()? == observed.encode()?,
            "unexplained QC drift outside supported controls (routing, assignments, labels, MIDI, protected fields or firmware). Nothing was applied"
        );
        Ok(())
    }
}

fn previous<'a>(v: &'a Value, scene: &Option<char>) -> Result<&'a Value> {
    let value = match scene {
        Some(s) if v.is_object() => &v[s.to_string()],
        _ => v,
    };
    ensure!(
        value.is_number() || value.is_boolean(),
        "missing prior tone setting"
    );
    Ok(value)
}

fn describe(step: &Action, values: &Value) -> Result<Value> {
    if let Action::FactoryMic { selection } = step {
        return selection.describe();
    }
    let Action::Setting { change } = step else {
        return Ok(serde_json::to_value(step)?);
    };
    let position = capabilities::owner;
    Ok(match change {
        Operation::Value {
            at,
            model,
            index,
            scene,
            value,
        } if models::mic_level(*model, *index).is_some() => {
            let scale = models::mic_level(*model, *index).context("unknown microphone level")?;
            ensure!(scene.is_none(), "no scene microphone edits");
            let control = level::key(*model, *index);
            let from = previous(&values[position(*at)]["offline_estimates"][&control], scene)?;
            let to = level::display(
                scale,
                &crate::qc::source::parameter_out(*model, *index, value.clone())?,
            )
            .context("invalid microphone level")?;
            let mut change = json!({"operation":"set","at":position(*at),"control":control,"scene":null,
                "from":from,"value":to});
            if level::exact_preview(*model) {
                change["mic_preview_required"] = true.into();
                change["hardware_verified"] = false.into();
            }
            if level::working_level(*model, &to) {
                change["status"] = "shared_working_level".into();
            } else {
                change["status"] = "offline_candidate".into();
                change["hardware_verified"] = false.into();
            }
            change
        }
        Operation::Value {
            at,
            model,
            index,
            scene,
            value,
        } => json!({"operation":"set","at":position(*at),
            "control":setting_key(*model,*index),"scene":scene,
            "from":previous(&values[position(*at)]["controls"][setting_key(*model,*index)],scene)?,
            "value":display(*model,*index,&crate::qc::source::parameter_out(*model,*index,value.clone())?)}),
        Operation::Parameter {
            at, model, index, ..
        } => json!({"operation":"assign_scenes","at":position(*at),
            "control":setting_key(*model,*index)}),
        Operation::Bypass {
            at,
            scene,
            bypassed,
            ..
        } => {
            json!({"operation":"bypass","at":position(*at),"scene":scene,"from":previous(&values[position(*at)]["bypass"],scene)?,"value":bypassed})
        }
        Operation::AssignBypass { at, .. } => {
            json!({"operation":"assign_bypass","at":position(*at)})
        }
        _ => serde_json::to_value(change)?,
    })
}

impl Delta {
    /// Only propose YAML for previously observed manual turns. Recompile
    /// the entire suggestion, including scene tables and dependencies. A
    /// rounded display value is insufficient if it would cause any write.
    pub(in crate::qc::source::install) fn manual_revision(
        &self,
        previous: &Tone,
        defaults: &Definition,
        current: &Definition,
    ) -> Result<Tone> {
        self.ready()?;
        ensure!(
            self.steps.is_empty() && !self.pending.is_empty(),
            "expected only pending manual changes"
        );
        let mut doc = previous.0.clone();
        for change in &self.pending {
            let v = if doc
                .blocks
                .get(&change.at)
                .is_some_and(|b| mics::selector(b.id, &change.control).is_some())
            {
                json!({"key":change.value})
            } else {
                change.value.clone()
            };
            doc.edit(&change.at, &change.control, change.scene, v)?;
        }
        let candidate = Tone::parse_with_mics(&serde_json::to_vec(&doc)?, &previous.1)?;
        candidate.require_device_controls()?;
        let proof = candidate.diff(Some(previous), defaults, current)?;
        proof.save_ready()?;
        ensure!(
            proof.goal.encode()? == self.goal.encode()?,
            "manual revision would change other QC settings"
        );
        Ok(candidate)
    }

    pub(super) fn can_apply(&self) -> bool {
        self.selectors_resolved && self.conflicts.is_empty()
    }
    pub(super) fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }
    pub(in crate::qc::source::install) fn ready(&self) -> Result<()> {
        ensure!(
            self.selectors_resolved,
            "resolve microphone dependencies first"
        );
        ensure!(
            self.conflicts.is_empty(),
            "manual QC changes conflict with the requested controls: {}. No writes",
            json!(&self.conflicts)
        );
        Ok(())
    }
    pub(in crate::qc::source::install) fn save_ready(&self) -> Result<()> {
        self.ready()?;
        ensure!(
            self.steps.is_empty() && !self.has_pending(),
            "reconcile manual settings in the tone and apply all pending changes before saving"
        );
        Ok(())
    }
}

impl Tone {
    pub(in crate::qc::source::install) fn diff(
        &self,
        previous: Option<&Self>,
        defaults: &Definition,
        actual: &Definition,
    ) -> Result<Delta> {
        let mut goal = self.resolve(defaults)?;
        let mut merge = Merge {
            candidate_levels: self
                .levels()
                .chain(previous.into_iter().flat_map(Tone::levels))
                .map(|(at, ..)| at.to_owned())
                .collect(),
            ..Merge::default()
        };
        if let Some(prior) = previous {
            prior.require_continuation(self)?;
            for t in [prior, self] {
                for (at, id, i, v) in t.microphones() {
                    if t.factory_key(id, i, v).is_some() {
                        merge.mic_menus.insert((at.to_owned(), i), t.1.clone());
                    }
                }
            }
            let old = prior.resolve(defaults)?;
            merge.reconcile(&old, actual, &mut goal)?;
            // If an explicit key equalled the insertion default, dropping
            // it alone would orphan a manual change and its reviewed menu
            // in the next revision. Require adoption before removing it.
            for (at, id, i, _) in prior.microphones() {
                let field = setting_key(id, i);
                if !self.0.blocks[at].controls.contains_key(&field) {
                    let name = format!("{at}.{field}");
                    if let Some(row) = merge.pending.iter().find(|v| v.control == name) {
                        merge.conflicts.push(Conflict::Setting(row.clone()));
                    }
                }
            }
            conditions::conflicts(self, prior, &goal, &mut merge.conflicts)?;
        } else {
            ensure!(
                actual.encode()? == defaults.encode()?,
                "initial working grid changed since placement"
            );
        }
        let ok = merge.conflicts.is_empty();
        if ok && self.split().is_some() && !merge.pending.is_empty() {
            // A preserved bypass can remove the last active block on a
            // branch, even when the requested definition alone is valid.
            compute::check_target(&goal)?;
        }
        let steps = if ok {
            settings(self, previous, defaults, &goal, actual)?
        } else {
            vec![]
        };
        let current = self.values(actual);
        let changes = steps
            .iter()
            .map(|step| describe(step, &current))
            .collect::<Result<Vec<_>>>()?;
        let mut report = json!({"definition_id":self.id()?,"name":self.name(),"changes":changes,
            "request_count":steps.len(),"manual_changes":merge.manual,
            "pending_manual_changes":merge.pending,"conflicts":merge.conflicts,
            "rebuild":false,"saves":0,"preset_switches":0,"h90_required":false});
        self.annotate(&mut report);
        let selectors_resolved = self.mic_requirements(&mut report, Some(actual))?;
        let mut delta = Delta {
            selectors_resolved,
            goal,
            steps,
            report,
            pending: merge.edits,
            conflicts: merge.conflicts,
        };
        delta.report["can_apply"] = json!(delta.can_apply());
        Ok(delta)
    }

    pub(in crate::qc::source::install) fn require_continuation(&self, next: &Self) -> Result<()> {
        ensure!(
            self.name() == next.name(),
            "the session is bound to the original preset name"
        );
        ensure!(
            self.grid() == next.grid() && self.0.parallel == next.0.parallel,
            "signal chain changed. An incremental edit cannot replace, move or remove models. No rebuild was attempted"
        );
        for (key, b) in &self.0.blocks {
            ensure!(
                b.latch == next.0.blocks[key].latch,
                "changing a footswitch binding requires a separate review"
            );
        }
        Ok(())
    }
}
