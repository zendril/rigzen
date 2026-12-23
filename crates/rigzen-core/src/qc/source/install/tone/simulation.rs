//! Deterministic OFFLINE receiver. Private hardware code cannot construct
//! a permit from this simulation. Its values are synthetic, never factory
//! defaults. Exercise the same numeric conversion, diff and request encoders.
use super::*;
use crate::qc::source::{Firmware, Midi, Row, Scene, Stomps};

fn model(id: u32) -> Result<Model> {
    let n = if id == models::BOOK.tempo.id {
        models::BOOK.tempo.fields
    } else {
        models::fields(id).context("unknown simulated model")?.len() + 1
    };
    let mut params = Vec::new();
    for index in 0..n {
        let value = match models::control(id, index).map(|c| &c.domain) {
            Some(Domain::Mic) => json!({"string_value":"Simulated mic"}),
            Some(Domain::Native {
                empty_string: true, ..
            }) => json!({"string_value":""}),
            Some(Domain::Continuous { linear_points, .. }) => {
                // Some reviewed tables only cover part of the native axis.
                // Pick a synthetic point inside the interval, independently
                // of any requested value or advertised factory default.
                let raw = linear_points.as_ref().map_or(0.5, |points| {
                    f64::midpoint(points[0][1], points[points.len() - 1][1])
                });
                json!({"float_value":raw})
            }
            _ => json!({"float_value":0.0}),
        };
        let value: ParamValue = serde_json::from_value(value)?;
        params.push(preset::Param {
            expression: Some(0),
            expression_min: Some(0.),
            expression_max: Some(1.),
            param_values: vec![value; 8],
            ..Default::default()
        });
    }
    Model::read(preset::Block {
        hash: id,
        params,
        notify_flag: Some(false),
        sidechain_sink_flag: Some(false),
        sidechain_source_flag: Some(false),
        ..Default::default()
    })
}

fn blank(name: &str) -> Result<Definition> {
    let lane = Row {
        input_port: 0,
        output_port: 0,
        cells: Default::default(),
        split_points: vec![],
        input: model(models::lane(Role::Input))?,
        output: model(models::lane(Role::Output))?,
        splitter: None,
        combined_splitter: None,
        mixer: None,
        split_bypass: vec![],
        mix_bypass: vec![],
    };
    let mut rows = std::array::from_fn(|_| lane.clone());
    for r in [0, 2] {
        rows[r].split_points.push(Split { split: -1, mix: -1 });
    }
    let fw = models::BOOK.firmware;
    Ok(Definition {
        name: name.to_owned(),
        default_scene: 'A',
        scenes: SCENES
            .into_iter()
            .map(|s| {
                (
                    s,
                    Scene {
                        label: s.to_string(),
                        color: 0,
                    },
                )
            })
            .collect(),
        volume: 0.5,
        pan: 0.5,
        tempo: Some(100),
        scene_tempo: vec![100; 8],
        rows,
        midi: Midi {
            on_load: BTreeMap::new(),
            general: BTreeMap::new(),
            general_v2: BTreeMap::new(),
        },
        stomps: Stomps {
            assignments: vec![],
            labels: BTreeMap::new(),
            single_labels: BTreeMap::new(),
            momentary: BTreeMap::new(),
        },
        tempo_program: model(models::BOOK.tempo.id)?,
        layout_codes: [1, 1],
        recompile_codes: [0, 0],
        side_chain_follow_exists: false,
        migration_flag: false,
        firmware: Firmware {
            created: fw.into(),
            modified: fw.into(),
            oldest_compatible: fw.into(),
        },
    })
}

pub(super) fn neutral_grid(name: &str, parallel: bool) -> Result<Definition> {
    let mut d = blank(name)?;
    if parallel {
        let lane = &mut d.rows[2];
        lane.splitter = Some(model(models::lane(Role::Splitter))?);
        lane.combined_splitter = Some(model(models::lane(Role::CombinedSplitter))?);
        lane.mixer = Some(model(models::lane(Role::Mixer))?);
        lane.split_bypass = vec![false; 8];
        lane.mix_bypass = vec![false; 8];
    }
    Ok(d)
}

pub(super) fn placement(tone: &Tone) -> Result<Definition> {
    let neutral = neutral_grid(tone.name(), tone.split().is_some())?;
    let mut d = neutral.clone();
    for (at, id) in tone.grid() {
        let (r, c) = grid_address(&at)?;
        d.rows[r].cells[c] = Some(Cell {
            model: model(id)?,
            bypass: States::Shared(false),
        });
    }
    if tone.split().is_some() {
        tone.route(&mut d)?;
        Ok(d)
    } else {
        tone.layout().fixture(&d, &neutral)
    }
}

fn place(mut grid: Definition, goal: &Definition) -> Result<(Definition, Vec<Value>)> {
    let (routes, models) = compute::topology(goal, &grid)?;
    let mut steps = Vec::new();
    for action in routes.into_iter().chain(models) {
        action.request(request_id(steps.len()), 'A')?;
        let before = grid.encode()?;
        match action {
            Action::Ports { row, input, output } => {
                let lane = &mut grid.rows[usize::from(row)];
                lane.input_port = input;
                lane.output_port = output;
            }
            Action::Split { row: 2, ref points } => {
                grid.rows[2].split_points = vec![points.clone()];
            }
            Action::Insert {
                row,
                column,
                model: id,
            } => {
                let cell = &mut grid.rows[usize::from(row)].cells[usize::from(column)];
                ensure!(
                    cell.is_none(),
                    "simulated insertion would overwrite a block"
                );
                *cell = Some(Cell {
                    model: model(id)?,
                    bypass: States::Shared(false),
                });
            }
            _ => anyhow::bail!("unexpected simulated placement operation"),
        }
        action.compare(&before, &grid.encode()?, goal)?;
        steps.push(serde_json::to_value(&action)?);
    }
    ensure!(
        grid.encode()? == goal.encode()?,
        "simulated placement mismatch"
    );
    Ok((Definition::read(&grid.encode()?)?, steps))
}

fn receive(actual: &Definition, delta: &reconcile::Delta) -> Result<Vec<u8>> {
    delta.ready()?;
    let mut p = preset::Preset::decode(actual.encode()?.as_slice())?;
    let mut scene = 'A';
    for (i, op) in delta.steps.iter().enumerate() {
        op.request(request_id(i), scene)?;
        let before = p.encode_to_vec();
        match op {
            Action::Setting {
                change: Operation::SelectScene { scene: s },
            } => scene = *s,
            Action::FactoryMic { selection } => ensure!(
                checkpoint::apply(&mut p, selection.operation())?,
                "ineffective microphone change"
            ),
            Action::Setting { change } => ensure!(
                checkpoint::apply(&mut p, change)?,
                "redundant or unsupported tone edit"
            ),
            _ => anyhow::bail!("incremental settings cannot change the signal chain"),
        }
        op.compare(&before, &p.encode_to_vec(), &delta.goal)?;
    }
    let readback = p.encode_to_vec();
    ensure!(
        scene == 'A' && readback == delta.goal.encode()?,
        "working readback differs from the expected projection"
    );
    Ok(readback)
}

struct State {
    definition: Tone,
    working: Vec<u8>,
    revision: u32,
    saved: bool,
}

struct RevisionPlan {
    report: Value,
    working: Vec<u8>,
    preview_id: String,
    can_apply: bool,
    pending: bool,
}

impl State {
    // Store an exact, typed projection only when the simulated player has
    // changed something. Old checkpoints stay valid. Never load grid bytes.
    fn manual(&self) -> Result<Option<(Tone, Value)>> {
        let defaults = placement(&self.definition)?;
        if self.definition.resolve(&defaults)?.encode()? == self.working {
            return Ok(None);
        }
        ensure!(
            !self.saved,
            "saved simulation cannot have pending manual controls"
        );
        let actual = Definition::read(&self.working)?;
        let delta = self
            .definition
            .diff(Some(&self.definition), &defaults, &actual)?;
        let candidate = delta.manual_revision(&self.definition, &defaults, &actual)?;
        ensure!(
            candidate.resolve(&defaults)?.encode()? == self.working,
            "cannot represent these simulated manual controls exactly"
        );
        Ok(Some((
            candidate,
            delta.report["pending_manual_changes"].clone(),
        )))
    }
}

#[derive(Default)]
pub struct Simulation(Option<State>);

impl Simulation {
    pub fn resolve_sound(&self, expected: &str) -> Result<Resolution> {
        let s = self.0.as_ref().context("apply a tone first")?;
        ensure!(
            s.manual()?.is_none(),
            "reconcile manual QC settings before acceptance"
        );
        Resolution::reviewed("simulation", &s.definition, expected, &s.working)
    }

    pub fn current(&self) -> Result<&Tone> {
        Ok(&self.0.as_ref().context("apply a tone first")?.definition)
    }

    /// Simulate a player moving one existing control. The authored
    /// definition stays unchanged. Assignment and mode changes are excluded.
    pub fn simulate_turn(
        &mut self,
        at: &str,
        control: &str,
        scene: Option<char>,
        value: Value,
    ) -> Result<Value> {
        ensure!(
            value.is_number() || value.is_boolean(),
            "turn one numeric or boolean control"
        );
        let s = self.0.as_ref().context("apply a simulated tone first")?;
        ensure!(!s.saved, "this tone simulation was saved and closed");
        let prior = s.manual()?.map_or_else(|| s.definition.clone(), |(t, _)| t);
        let next = prior.revise(at, control, scene, value)?;
        let actual = Definition::read(&s.working)?;
        let delta = next.diff(Some(&prior), &placement(&prior)?, &actual)?;
        delta.ready()?;
        let mut controls = 0;
        for step in &delta.steps {
            match step {
                Action::Setting {
                    change: Operation::SelectScene { .. },
                } => {}
                Action::Setting {
                    change: Operation::Value { .. } | Operation::Bypass { .. },
                } => controls += 1,
                _ => anyhow::bail!(
                    "a simulated turn must keep the existing layout, selectors and scene assignments"
                ),
            }
        }
        ensure!(controls <= 1, "a simulated turn can move only one control");
        let working = receive(&actual, &delta)?;
        if working == s.working {
            return self.status();
        }
        let candidate = Self(Some(State {
            definition: s.definition.clone(),
            working,
            revision: s
                .revision
                .checked_add(1)
                .context("too many tone revisions")?,
            saved: false,
        }));
        let status = candidate.status()?;
        *self = candidate;
        Ok(status)
    }

    pub fn status(&self) -> Result<Value> {
        let mut status = self.snapshot()?;
        status["device_access"] = false.into();
        status["device_write_allowed"] = false.into();
        if status.get("pending_manual_changes").is_none() {
            status["pending_manual_changes"] = json!([]);
        }
        if let Some(s) = &self.0 {
            status["definition_id"] = s.definition.id()?.into();
            status["yaml"] = s.definition.yaml()?.into();
        }
        Ok(status)
    }

    pub fn preview(&self, tone: &Tone) -> Result<Value> {
        Ok(self.plan(tone)?.report)
    }

    fn plan(&self, tone: &Tone) -> Result<RevisionPlan> {
        let defaults = placement(tone)?;
        let previous = self.0.as_ref().map(|s| &s.definition);
        let mut extended = None;
        let (actual, structure) = match &self.0 {
            Some(s) => {
                ensure!(!s.saved, "this tone simulation was saved and closed");
                let working = Definition::read(&s.working)?;
                if tone.grows(&s.definition) {
                    let add = tone.additions(&s.definition)?;
                    add.existing
                        .diff(previous, &placement(&s.definition)?, &working)?
                        .ready()?;
                    let mut after = working.clone();
                    add.fill_empty(&mut after, &defaults)?;
                    extended = Some(add.baseline);
                    place(working, &after)?
                } else {
                    (working, vec![])
                }
            }
            None => place(
                neutral_grid(tone.name(), tone.split().is_some())?,
                &defaults,
            )?,
        };
        let delta = tone.diff(extended.as_ref().or(previous), &defaults, &actual)?;
        let can_apply = delta.can_apply();
        let pending = delta.has_pending();
        let next = if can_apply {
            receive(&actual, &delta)?
        } else {
            actual.encode()?
        };
        let mut summary = delta.report;
        summary["format"] = json!("rigzen.tone.preview");
        summary["mode"] = json!("simulation");
        summary["defaults"] = json!("synthetic");
        summary["device_access"] = json!(false);
        summary["device_write_allowed"] = json!(false);
        summary["revision"] = json!(self.0.as_ref().map_or(0, |s| s.revision));
        summary["placement"] = json!(structure);
        summary["request_count"] = json!(structure.len() + delta.steps.len());
        summary["insertions"] = json!(
            structure
                .iter()
                .filter(|v| v["operation"] == "insert")
                .count()
        );
        summary["working_sha256"] = json!(match &self.0 {
            Some(s) => digest(&s.working),
            None => digest(&actual.encode()?),
        });
        summary["projected_sha256"] = json!(digest(&next));
        let preview_id = digest(&serde_json::to_vec(&summary)?);
        summary["preview_id"] = json!(preview_id);
        Ok(RevisionPlan {
            report: summary,
            working: next,
            preview_id,
            can_apply,
            pending,
        })
    }

    pub fn apply(&mut self, tone: &Tone, expected: Option<&str>) -> Result<Value> {
        let RevisionPlan {
            mut report,
            working,
            preview_id,
            can_apply,
            pending,
        } = self.plan(tone)?;
        ensure!(
            expected.is_none_or(|id| preview_id == id),
            "stale tone preview"
        );
        ensure!(can_apply, "working conflict: {}", report["conflicts"]);
        // The operator can revise menu labels without changing the
        // canonical keys. Keep the old checkpoint for a no-op so CLI
        // session files and revision numbers still advance together.
        let (definition, revision) = match &self.0 {
            None => (tone.clone(), 1),
            Some(s) if working == s.working && s.definition.id()? == tone.id()? => {
                (s.definition.clone(), s.revision)
            }
            Some(s) => (
                tone.clone(),
                s.revision
                    .checked_add(1)
                    .context("too many tone revisions")?,
            ),
        };
        report["format"] = json!("rigzen.tone.applied");
        report["revision"] = json!(revision);
        report["unchanged_outside_plan"] = json!(true);
        report["saved"] = json!(false);
        report["working_sha256"] = json!(digest(&working));
        let candidate = State {
            definition,
            working,
            revision,
            saved: false,
        };
        if pending {
            candidate.manual()?;
        }
        self.0 = Some(candidate);
        Ok(report)
    }

    pub fn save(&mut self, tone: &Tone) -> Result<Value> {
        let s = self.0.as_mut().context("apply a tone before saving")?;
        ensure!(
            !s.saved && s.definition.id()? == tone.id()?,
            "apply this exact definition first, and save only once"
        );
        let actual = Definition::read(&s.working)?;
        tone.diff(Some(&s.definition), &placement(tone)?, &actual)?
            .save_ready()?;
        let mut setlist = Setlist::default();
        setlist.install(0, &actual)?;
        let recalled = setlist.recall(0)?;
        ensure!(
            recalled == s.working && Definition::read(&recalled)?.encode()? == s.working,
            "simulation recall mismatch"
        );
        s.saved = true;
        Ok(
            json!({"format":"rigzen.tone.saved","mode":"simulation","revision":s.revision,
            "definition_id":tone.id()?,"name":tone.name(),"working_sha256":digest(&recalled),
            "simulated_creates":1,"simulated_recall_matches":true,"saved_on_device":false,
            "device_access":false,"h90_required":false}),
        )
    }

    /// Small CLI journal. A simulated file has no path into USB execution.
    pub fn snapshot(&self) -> Result<Value> {
        let Some(s) = &self.0 else {
            return Ok(json!({"mode":"simulation","revision":0}));
        };
        let mut data = json!({"mode":"simulation","revision":s.revision,"saved":s.saved,
            "definition":s.definition,"working_sha256":digest(&s.working)});
        if let Some((proposal, pending)) = s.manual()? {
            data["pending_manual_changes"] = pending;
            data["manual_revision"] = crate::source::manual_proposal(Ok(proposal.yaml()?));
            data["manual_revision"]["observation"] = "simulation".into();
        }
        if let Some(map) = s.definition.checkpoint()?.get("mic_menu") {
            data["mic_menu"] = map.clone();
        }
        Ok(data)
    }

    pub fn restore(doc: &Value) -> Result<Self> {
        let checkpoint = if let Some(map) = doc.get("mic_menu") {
            json!({"definition":doc["definition"],"mic_menu":map})
        } else {
            doc["definition"].clone()
        };
        let tone = Tone::from_checkpoint(&serde_json::to_vec(&checkpoint)?)?;
        let observed = match doc.get("manual_revision") {
            Some(proposal) => {
                let yaml = proposal["yaml"]
                    .as_str()
                    .context("missing simulated manual controls")?;
                let active = Tone::parse_with_mics(yaml.as_bytes(), &tone.1)?;
                tone.require_continuation(&active)?;
                active
            }
            None => tone.clone(),
        };
        let working = observed.resolve(&placement(&tone)?)?.encode()?;
        let revision = serde_json::from_value::<u32>(doc["revision"].clone())?;
        let saved = doc["saved"].as_bool().context("missing simulation state")?;
        let result = Self(Some(State {
            definition: tone,
            working,
            revision,
            saved,
        }));
        ensure!(
            revision > 0 && result.snapshot()? == *doc,
            "simulation checkpoint does not match its tone"
        );
        Ok(result)
    }
}
