//! Live candidates are anchored to an independently identified, clean
//! selection. Subsequent revisions retain these bindings. A displayed
//! number or a library entry by itself cannot authorize a write.
use super::WorkingObservation;
use crate::h90::{
    builder::Effect,
    comparison, parse_native,
    source::PropertyValue,
    sysex::{
        Control,
        live_knob::{self, Row},
    },
};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[path = "live_targets/domains.rs"]
pub(super) mod domains;
#[path = "live_targets/guarded.rs"]
mod guarded;
#[path = "live_targets/positions.rs"]
mod positions;
pub(super) use positions::Trial;
#[path = "live_targets/stutter.rs"]
pub(super) mod stutter;

#[derive(Clone, Debug, Serialize)]
pub(super) struct Target {
    pub address: [u32; 3],
    pub side: char,
    pub algorithm: String,
    pub control: String,
    // A pedal label may be abbreviated. Only an exact saved field match
    // may translate the working name back to the registered draft name.
    #[serde(skip)]
    pub draft_control: Option<&'static str>,
    pub current: f32,
    pub min: f32,
    pub max: f32,
    pub step: Option<f64>,
    pub mode: String,
    pub position: Option<f32>,
    pub default: Option<f32>,
    pub unit: String,
    // A measured legacy knob may return to its original state or repeat
    // one exact point from this session. Never interpolate between them.
    #[serde(skip)]
    pub points: Option<Box<[live_knob::Sample; 2]>>,
}

impl Target {
    /// The device derives positions from text for these nonlinear controls.
    /// Writing the stored position back can lose precision in the scalar.
    pub(super) fn restore_by_value(&self) -> bool {
        self.mode == "display"
            && (self.guarded_text_return()
                || matches!(
                    (self.algorithm.as_str(), self.control.as_str()),
                    ("HotSawz", "Attack")
                        | ("H910 H949", "Mix")
                        | ("SpaceTime", "Delay B")
                        | ("Sculpt", "Mix")
                        | ("Room", "Mix")
                )
                || ((self.min, self.max) == (-100., 100.)
                    && live_knob::position_residue(self.position, self.current).is_some()))
    }

    /// A changed manual value must still be the same independent control,
    /// and must be expressible by the normal working tone planner.
    pub(super) fn validate_observation(&self, row: &Row, control: &Control) -> Result<()> {
        ensure!(
            self.address == row.address && independent(row, control) && row.widget != 42,
            "unexpected or assigned manual H90 control"
        );
        let original = row.value == self.current;
        if !original {
            self.validate_requested(f64::from(row.value))?;
            if let Some(points) = &self.points {
                ensure!(
                    row.position == points[1].row.position && row.display == points[1].row.display,
                    "H90 position and display differ from the verified measurement"
                );
            }
            if self.mode == "display" {
                ensure!(
                    display_number(row, &self.unit).and_then(|n| n.parse::<f64>().ok())
                        == Some(f64::from(row.value)),
                    "H90 manual display and value disagree"
                );
            }
        }
        let (mode, value) = self.wire_value(row.value, original)?;
        live_knob::encode(self.address, value, mode)?;
        Ok(())
    }

    /// Validate the requested number before conversion to wire precision.
    /// A generated probe can already contain the exact f32 image of a step.
    pub fn validate_requested(&self, value: f64) -> Result<()> {
        if let Some(values) = self.verified_values() {
            ensure!(
                values.iter().any(|&n| f64::from(n) == value),
                "H90 {} {} requires one of the verified values {values:?}",
                self.algorithm,
                self.control
            );
        }
        self.validate_domain(value)
    }

    pub(super) fn tremolo_depth(&self) -> bool {
        self.algorithm == "TremoloVerb"
            && self.control == "Stereo Depth"
            && self.address[1..] == [6, 5]
            && self.mode == "measured_position"
    }

    pub(super) fn guarded_choice(&self) -> bool {
        self.stutter_trigger()
            || self.mode == "choice"
                && self.address[1] == 6
                && crate::h90::profile::LIVE.guarded_menu(
                    &self.algorithm,
                    self.address[2],
                    &self.control,
                )
    }

    pub(super) fn matches_choice(&self, row: &Row) -> bool {
        self.address == row.address
            && !row.tempo
            && row.name == self.control
            && if self.stutter_trigger() {
                stutter::selector(row)
            } else {
                domains::choice(&self.algorithm, row)
                    && row.max == 1.
                    && matches!(row.value, 0. | 1.)
            }
    }

    pub(super) fn micropitch_shape(&self) -> bool {
        self.algorithm == "MicroPitch"
            && self.address[1..] == [6, 6]
            && self.control == "Shape"
            && self.mode == "choice"
    }

    pub(super) fn verified_values(&self) -> Option<[f32; 2]> {
        if let Some(probe) = self.guarded_probe() {
            return Some([self.current, probe]);
        }
        if self.stutter_trigger() || self.micropitch_shape() {
            return Some([0., 1.]);
        }
        if let Some(points) = &self.points {
            return Some([self.current, points[1].row.value]);
        }
        // Filter Post returned 99.05 for a display entry of 99. Only
        // the endpoints completed an exact change and reversal.
        (self.algorithm == "Sculpt"
            && self.control == "Filter Post"
            && self.address[1..] == [6, 7]
            && self.mode == "display"
            && (self.min, self.max) == (-100., 100.))
            .then_some([-100., 100.])
    }

    pub(super) fn validate_domain(&self, value: f64) -> Result<()> {
        // A declared decimal endpoint can lie just outside its f32 image.
        // Accept only an exact step that encodes back to that same endpoint.
        let decimal_bound = self.mode == "float"
            && self.step.is_some_and(|step| {
                let scale = 1. / step;
                [self.min, self.max].into_iter().any(|bound| {
                    value == (f64::from(bound) * scale).round() / scale && value as f32 == bound
                })
            });
        ensure!(
            value.is_finite()
                && (decimal_bound || (f64::from(self.min)..=f64::from(self.max)).contains(&value))
                && (value == 0. || value as f32 != 0.),
            "H90 setting outside the observed control range"
        );
        if let Some(step) = self.step {
            let scale = 1. / step;
            let exact = (value * scale).round() / scale;
            ensure!(
                value == exact || value == f64::from(exact as f32),
                "H90 control requires increments of {step}"
            );
        }
        self.validate(value as f32)
    }

    pub fn validate(&self, value: f32) -> Result<()> {
        ensure!(
            value.is_finite() && (self.min..=self.max).contains(&value),
            "H90 setting outside the observed control range"
        );
        if self.guarded_numeric() {
            ensure!(
                value == self.current || self.guarded_probe() == Some(value),
                "expected the standalone H90 exercise value or its original setting"
            );
        }
        match self.mode.as_str() {
            "float" if self.address[1] == 4 => ensure!(
                (value * 10.).round() / 10. == value,
                "H90 gain requires increments of 0.1 dB"
            ),
            "float" if self.step == Some(1.) => {
                ensure!(value.fract() == 0., "expected a whole-number H90 control")
            }
            "float" => (),
            "choice" => ensure!(value.fract() == 0., "expected an integer H90 choice index"),
            "measured_position" => ensure!(
                self.verified_values()
                    .is_some_and(|values| values.contains(&value)),
                "expected a measured H90 value"
            ),
            "display" => ensure!(
                value == self.current || value.fract() == 0.,
                "expected a whole-number H90 display entry"
            ),
            "bypass" => ensure!(matches!(value, 0. | 1.), "expected 0 or 1 for H90 bypass"),
            _ => anyhow::bail!("unsupported H90 control mode"),
        }
        Ok(())
    }

    /// Legacy display widgets must restore the recorded position, which
    /// may contain more precision than either the label or its raw scalar.
    pub fn wire_value(&self, requested: f32, reverse: bool) -> Result<(&str, f32)> {
        if let Some(points) = &self.points {
            let point = &points[usize::from(!reverse)].row;
            ensure!(point.value == requested, "unmeasured H90 position");
            return Ok((
                "position",
                point.position.context("missing measured H90 position")?,
            ));
        }
        if reverse && self.mode == "display" {
            let pos = self
                .position
                .context("missing original H90 knob position")?;
            ensure!(
                requested == self.current && (0.0..=1.).contains(&pos),
                "expected the original H90 setting and position"
            );
            return Ok(("position", pos));
        }
        if !reverse {
            self.validate(requested)?;
        } else {
            ensure!(
                requested == self.current,
                "expected the original H90 setting"
            );
        }
        Ok((&self.mode, requested))
    }

    /// Prefer small decreases. Never infer an audible result from a probe.
    pub fn probe(&self) -> Option<f32> {
        if self.guarded_numeric() {
            return self.guarded_probe();
        }
        let n = self.current;
        let pair = match self.mode.as_str() {
            "measured_position" => [self.points.as_ref()?[1].row.value; 2],
            _ if self.verified_values().is_some() => [self.min, self.max],
            "bypass" => [1. - n; 2],
            "display" | "choice" => [n.round() - 1., n.round() + 1.],
            "float" if self.address[1] == 4 => {
                let ticks = (n * 10.).round();
                [(ticks - 5.) / 10., (ticks + 5.) / 10.]
            }
            "float" if self.step.is_some() => {
                let scale = 1. / self.step?;
                let ticks = (f64::from(n) * scale).round();
                [ticks - 1., ticks + 1.].map(|t| (t / scale) as f32)
            }
            "float" if self.max - self.min <= 10. => {
                [(n * 10.).round() / 10. - 0.1, (n * 10.).round() / 10. + 0.1]
            }
            "float" => [n.round() - 1., n.round() + 1.],
            _ => return None,
        };
        pair.into_iter()
            .find(|v| *v != n && self.validate_requested(f64::from(*v)).is_ok())
    }
}

pub(super) struct Discovery {
    pub targets: Vec<Target>,
    pub read_only: Vec<Value>,
    pub trials: Vec<Trial>,
}

pub(super) fn discover(before: &WorkingObservation, names: [&str; 2]) -> Result<Vec<Target>> {
    Ok(inventory(before, names)?.targets)
}

pub(super) fn inventory(before: &WorkingObservation, names: [&str; 2]) -> Result<Discovery> {
    let playlist = &before.inventory;
    let profile = playlist.device_profile()?;
    let entry = playlist
        .entries
        .get(&before.slot)
        .context("missing selected H90 program")?;
    ensure!(
        playlist.manifest.is_some()
            && playlist.entries.len() == 99
            && playlist.working == Some(before.slot)
            && playlist.edit_marker.is_none()
            && before.working.slot == u32::from(before.slot)
            && !entry.blank
            && playlist.aliases(before.slot) == [before.slot]
            && entry
                .ids
                .references
                .iter()
                .zip(names)
                .all(|(id, name)| profile.effect_name(id) == Some(name)),
        "expected a clean, unique H90 selection matching both algorithms"
    );
    let saved = parse_native(&entry.raw)?;
    let report = comparison::performance::library(&saved, &before.working, names)?;
    ensure!(
        report["controller_records"]["all_match"] == true
            && report["performance"]["controller_targets_matched"] == 12
            && report["performance"]["differences"] == json!([]),
        "H90 working settings or controller records disagree with the saved program"
    );
    let rows = live_knob::rows(&before.working_data)?;
    let mut targets = Vec::new();
    let mut read_only = Vec::new();
    let mut trials = Vec::new();
    let mut addresses = BTreeSet::new();
    let mut labels = BTreeSet::new();
    for (bank, side) in ["A", "B"].into_iter().enumerate() {
        let name = names[bank];
        if name == "Thru" {
            continue;
        }
        let effect = Effect::read(&saved, bank)?;
        let payload = saved.algorithm_data.get(&['A', 'B'][bank]);
        let saved_mode = effect.properties.get(&4).map(|v| v.scalar);
        let mode = before
            .working
            .controls
            .iter()
            .find(|c| c.address == [bank as u32, 4, 4]);
        let free_time = unsynced(
            saved_mode,
            payload.and_then(|p| p.get("tsyn")).and_then(Value::as_bool),
            mode,
        );
        let free_object = payload.is_none() && mode_off(saved_mode, mode);
        let guarded_mode = payload.is_none() && mode_agrees(saved_mode, mode);
        // position_fields admits only specifically pinned, non-timing
        // grid trials when the legacy payload carries its sync flag.
        let trial_fields = payload
            .filter(|_| mode_off(saved_mode, mode))
            .and_then(|fields| effect.position_fields(name, ['A', 'B'][bank], fields));
        let bindings = effect.verified_assignments(name, ['A', 'B'][bank]);
        let variant = comparison::live_variant(
            &effect,
            payload,
            name,
            bank as u32,
            &before.working.controls,
        )?;
        let controls = variant
            .as_ref()
            .or_else(|| report["knobs"]["sides"][side]["controls"].as_array())
            .context("missing H90 knob comparison")?;
        for row in rows.iter().filter(|r| r.address[0] == bank as u32) {
            ensure!(
                addresses.insert(row.address),
                "duplicate H90 live control address"
            );
            let observed = before
                .working
                .controls
                .iter()
                .find(|c| c.address == row.address)
                .context("absent H90 working control")?;
            if !independent(row, observed)
                || effect.assignments.iter().any(|m| m.target == row.object)
                || (delay_entry(row) && !free_time)
                || (row.widget == 42 && !free_object)
            {
                continue;
            }
            let trigger = name == "Stutter" && row.address[1..] == [6, 3];
            let shape = name == "MicroPitch" && row.address[1..] == [6, 6];
            if shape && row.value != 1. {
                continue;
            }
            let standalone =
                crate::h90::profile::LIVE.guarded_numeric(name, row.address[2], &row.name);
            let position_rule =
                crate::h90::profile::LIVE.position_rule(name, row.address[2], &row.name);
            let registered = position_rule.and_then(|rule| rule.draft_object);
            let spec = match row.address[1] {
                4 => common(
                    row,
                    effect.properties.get(&row.address[2]).map(|v| v.scalar),
                ),
                6 if trigger => {
                    stutter::binding(row, &effect, &rows, &before.working.controls, controls)
                        .then_some(("Trigger Mode", "choice", "index"))
                }
                6 if crate::h90::profile::LIVE.guarded_menu(name, row.address[2], &row.name) => {
                    guarded_menu(name, row, controls, &effect).then_some((
                        row.name.as_str(),
                        "choice",
                        "index",
                    ))
                }
                6 if standalone.is_some() => standalone
                    .filter(|_| free_time || free_object)
                    .and_then(|rule| guarded::spec(rule, row, controls, &effect, payload)),
                6 => knob(name, row, controls),
                _ => None,
            };
            let trial = if spec.is_none() && row.address[1] == 6 {
                if free_object
                    && crate::h90::profile::LIVE
                        .position(name, row.address[2], &row.name)
                        .is_some()
                {
                    let sample = live_knob::Sample::original(&before.working_data, row.address)?;
                    positions::object(name, row, controls, &effect, &sample)
                } else if registered.is_some() && free_time {
                    // A registered, independently writable draft key is verified
                    // below. Still require its original unlinked decimal token.
                    matched(row, controls).and_then(|checked| {
                        let key = checked["key"].as_str()?;
                        if !guarded::decimal(payload?, row, checked, key) {
                            return None;
                        }
                        let fields = std::collections::BTreeMap::from([(key, registered?)]);
                        positions::proposal(name, row, controls, &fields)
                    })
                } else {
                    trial_fields
                        .as_ref()
                        .and_then(|fields| positions::proposal(name, row, controls, fields))
                }
            } else {
                None
            };
            let Some((control, mode, unit)) =
                spec.or_else(|| trial.map(|_| (row.name.as_str(), "measured_position", "raw")))
            else {
                continue;
            };
            ensure!(
                labels.insert((bank, control)),
                "ambiguous H90 live control name"
            );
            // A timing trial has already matched the registered object,
            // unsynced scalar and subdivision. Resolve a draft name only
            // through an independent binding in the ordinary native writer.
            let eligible = if position_rule
                .is_some_and(|r| r.grid_trial.is_some() || r.object_grid.is_some())
            {
                // A grid never obtains a field from an ordinary native
                // label. Only a complete position exercise can bind one.
                false
            } else if row.widget == 42 {
                trial.is_some()
                    && crate::h90::profile::LIVE.position(name, row.address[2], &row.name)
                        == Some(crate::h90::profile::ProbeKind::Time)
            } else {
                trial.is_none() || row.widget == 31
            };
            let draft_control = if row.address[1] == 6 && eligible {
                controls
                    .iter()
                    .find(|c| c["address"] == json!(row.address))
                    .and_then(|c| c["key"].as_str())
                    .and_then(|key| {
                        if trial.is_some()
                            && let Some(rule) = crate::h90::profile::LIVE.position_rule(
                                name,
                                row.address[2],
                                &row.name,
                            )
                            && let Some(expected) = rule.guarded_save
                        {
                            let field = effect.measured_field(
                                name,
                                ['A', 'B'][bank],
                                &row.name,
                                profile,
                            )?;
                            return (key == expected
                                && field.key == expected
                                && field.value.to_bits() == row.value.to_bits())
                            .then_some(rule.label);
                        }
                        if crate::h90::profile::LIVE.guarded_menu(name, row.address[2], &row.name) {
                            if !guarded_mode {
                                return None;
                            }
                            effect.guarded_draft_label(name, key, &row.name, profile)
                        } else {
                            effect.draft_control_for(name, ['A', 'B'][bank], key, profile)
                        }
                    })
            } else {
                None
            };
            if (standalone.is_some() || registered.is_some())
                && draft_control != Some(row.name.as_str())
            {
                continue;
            }
            let target = Target {
                draft_control,
                address: row.address,
                side: ['A', 'B'][bank],
                algorithm: name.into(),
                control: control.into(),
                current: row.value,
                min: row.min,
                max: if trigger || shape { 1. } else { row.max },
                step: match mode {
                    _ if standalone.is_some() => None,
                    "bypass" | "display" | "choice" => Some(1.),
                    "float" if row.address[1] == 4 => Some(0.1),
                    "float" => domains::step(name, row),
                    _ => None,
                },
                mode: mode.into(),
                position: row.position,
                default: row.default,
                unit: unit.into(),
                points: None,
            };
            if let Some(position) = trial {
                trials.push(Trial {
                    target,
                    position,
                    standalone: positions::standalone(name, row, controls, position),
                    replay_only: crate::h90::profile::LIVE
                        .position_rule(name, row.address[2], &row.name)
                        .is_none_or(|r| r.replay_only),
                });
            } else {
                targets.push(target);
            }
        }
        // Shape changes two labels on the rate knob. Only the LFO
        // baseline with a separately bound, unassigned rate is eligible.
        if name == "MicroPitch"
            && !targets.iter().any(|t| {
                t.address == [bank as u32, 6, 8]
                    && t.control == "Mod Rate"
                    && t.mode == "display"
                    && rows.iter().any(|r| {
                        r.address == t.address && r.object == "tjknobs-knob2" && r.legacy_position
                    })
            })
        {
            targets.retain(|t| t.address[0] != bank as u32 || !t.micropitch_shape());
        }
        // Inspect the full working list. A missing or unsupported widget must
        // remain visible without entering the list used to authorize writes.
        for observed in before.working.controls.iter().filter(|c| {
            c.address[0] == bank as u32
                && matches!(c.address, [_, 6, _] | [_, 4, 0..=2])
                && !targets.iter().any(|t| t.address == c.address)
        }) {
            let assignments = effect
                .assignments
                .iter()
                .filter(|m| m.target == observed.object)
                .count();
            let row = rows.iter().find(|row| row.address == observed.address);
            let checked = controls
                .iter()
                .find(|c| c["address"] == json!(observed.address));
            let mut info = unavailable(side, name, observed, row, checked, assignments);
            if let Some(trial) = trials.iter().find(|t| t.target.address == observed.address) {
                if trial.replay_only {
                    info["reason"] = "position_replay_only".into();
                } else {
                    info["position_trial"] = json!({"side":side, "control":trial.target.control,
                        "value":trial.position});
                }
            } else if info["reason"] == "unverified_domain"
                && let Some(row) = row
                && row.legacy_position
                && let Some(blocker) = positions::grid_blocker(name, row)
            {
                info["position_trial_blocker"] = blocker.into();
            } else if info["reason"] == "unverified_domain"
                && let Some(row) = row
                && row.legacy_position
                && !positions::linear_start(row)
                && crate::h90::profile::LIVE.position(name, row.address[2], &row.name)
                    == Some(crate::h90::profile::ProbeKind::Legacy)
            {
                info["position_trial_blocker"] = "nonreversible_linear_start".into();
            }
            if info["reason"] == "assigned" {
                if let Some(binding) = bindings.get(observed.object.as_str()) {
                    info["assignment"] = binding.clone();
                }
            } else if info["reason"] == "unverified_display"
                && row.is_some_and(delay_entry)
                && !free_time
                || info["reason"] == "linked_time_or_rate" && !free_object
            {
                info["reason"] = "requires_free_time".into();
            }
            read_only.push(info);
        }
    }
    targets.sort_by_key(|t| t.address);
    Ok(Discovery {
        targets,
        read_only,
        trials,
    })
}

// A legacy delay can display a number even in a synced program. Require
// the independent mode property, saved payload and working mode to agree.
fn unsynced(saved: Option<PropertyValue>, synced: Option<bool>, current: Option<&Control>) -> bool {
    synced == Some(false) && mode_off(saved, current)
}

fn mode_off(saved: Option<PropertyValue>, current: Option<&Control>) -> bool {
    saved == Some(PropertyValue::Integer(0)) && mode_agrees(saved, current)
}

pub(super) fn mode_agrees(saved: Option<PropertyValue>, current: Option<&Control>) -> bool {
    let Some(PropertyValue::Integer(mode @ (0 | 1))) = saved else {
        return false;
    };
    current.is_some_and(|c| {
        c.object == "alg-tempo-mode-obj"
            && c.value.as_i64() == Some(i64::from(mode))
            && !c.has_mapping
            && c.midi_cc.is_none()
    })
}

fn delay_entry(row: &Row) -> bool {
    row.widget == 31
        && matches!(
            row.name.as_str(),
            "Delay A" | "Delay B" | "Delay D" | "Rev Delay A"
        )
}

fn unavailable(
    side: &str,
    algorithm: &str,
    observed: &Control,
    row: Option<&Row>,
    checked: Option<&Value>,
    assignments: usize,
) -> Value {
    let reason = if let Some(check) = checked
        && !matches!(check["status"].as_str(), Some("exact" | "precision"))
    {
        check["reason"]
            .as_str()
            .unwrap_or("saved_working_difference")
    } else if assignments > 0 || observed.has_mapping || observed.midi_cc.is_some() {
        "assigned"
    } else if let Some(row) = row {
        if row.tempo {
            "tempo_sync"
        } else if row.address[1] == 4 {
            "unverified_effect_setting"
        } else if !independent(row, observed) {
            "inconsistent_metadata"
        } else if row.widget == 19 {
            "unverified_choice"
        } else if row.widget == 42 {
            "linked_time_or_rate"
        } else if row.widget == 31 && domains::unit(algorithm, row).is_some() {
            "unverified_display"
        } else {
            "unverified_domain"
        }
    } else {
        "unsupported_widget_or_metadata"
    };
    let mut info = json!({"side":side,"algorithm":algorithm,"address":observed.address,
        "control":observed.label,"current":observed.value,"assignment_count":assignments,
        "reason":reason,"editable":false});
    if let Some(row) = row {
        info["min"] = json!(row.min);
        info["max"] = json!(row.max);
        info["default"] = json!(row.default);
        info["tempo_sync"] = json!(row.tempo);
        describe_value(&mut info, row);
    }
    if let Some(check) = checked {
        info["comparison"] = check["status"].clone();
        for key in ["saved", "linked", "adjacent_float"] {
            if let Some(value) = check.get(key) {
                info[key] = value.clone();
            }
        }
    }
    info
}

pub(super) fn describe_value(info: &mut Value, row: &Row) {
    info["position"] = json!(row.position);
    info["display"] = json!(row.display);
    if !row.choices.is_empty() {
        info["choices"] = json!(row.choices);
        info["current_label"] = json!(row.choices.get(row.value as usize));
    }
}

pub(super) fn independent(row: &Row, observed: &Control) -> bool {
    !row.tempo
        && !observed.has_mapping
        && observed.midi_cc.is_none()
        && row.address == observed.address
        && row.object == observed.object
        && observed.value.is_f64() == row.float
        && observed.value.as_f64() == Some(row.value.into())
        && row.min.is_finite()
        && row.max.is_finite()
        && row.min < row.max
        && (row.min..=row.max).contains(&row.value)
        && row.position.is_none_or(|n| (0.0..=1.).contains(&n))
        && !row.name.is_empty()
        && !row.name.chars().any(char::is_control)
        && observed.label.as_deref() == Some(row.name.as_str())
}

type Spec<'a> = (&'a str, &'static str, &'static str);

fn common(row: &Row, saved: Option<PropertyValue>) -> Option<Spec<'static>> {
    let index = row.address[2];
    if comparison::performance::object(4, index)? != row.object
        || row.position.is_some()
        || ["In Gain", "Out Gain", "Bypass"].get(index as usize)? != &row.name
    {
        return None;
    }
    match (index, row.widget, row.float, saved?) {
        (0 | 1, 1, true, PropertyValue::Float(n))
            if n.to_bits() == row.value.to_bits() && (row.min, row.max) == (-60., 12.) =>
        {
            Some((
                if index == 0 {
                    "input_gain_db"
                } else {
                    "output_gain_db"
                },
                "float",
                "dB",
            ))
        }
        (2, 45, false, PropertyValue::Integer(n))
            if n <= 1 && n as f32 == row.value && (row.min, row.max) == (0., 1.) =>
        {
            Some(("bypass", "bypass", "boolean"))
        }
        _ => None,
    }
}

fn matched<'a>(row: &Row, controls: &'a [Value]) -> Option<&'a Value> {
    let address = json!(row.address);
    let checked = controls.iter().find(|v| v["address"] == address)?;
    if !matches!(checked["status"].as_str(), Some("exact" | "precision"))
        || checked["working"].as_f64()? != f64::from(row.value)
        || checked["saved"].as_f64()? as f32 != row.value
    {
        return None;
    }
    Some(checked)
}

// A binary selector can change which other settings have an effect. Only
// offer a standalone reversible exercise on a single independent ordinal.
fn guarded_menu(algorithm: &str, row: &Row, controls: &[Value], effect: &Effect) -> bool {
    let Some(check) = matched(row, controls) else {
        return false;
    };
    let mut objects = effect.objects.iter().filter(|o| o.name == row.object);
    effect.payload.is_none()
        && effect.code == 0
        && row.max == 1.
        && matches!(row.value, 0. | 1.)
        && !row.tempo
        && domains::choice(algorithm, row)
        && crate::h90::profile::LIVE.guarded_menu(algorithm, row.address[2], &row.name)
        && check["status"] == "exact"
        && check["key"] == row.object
        && check["saved"].as_f64() == Some(f64::from(row.value))
        && controls.iter().filter(|r| r["key"] == row.object).count() == 1
        && !effect.assignments.iter().any(|a| a.target == row.object)
        && check["linked"].as_object().is_some_and(|m| m.is_empty())
        && objects
            .next()
            .is_some_and(|o| o.properties == [(0, 3, row.value as u32)])
        && objects.next().is_none()
}

fn knob<'a>(algorithm: &str, row: &'a Row, controls: &[Value]) -> Option<Spec<'a>> {
    let checked = matched(row, controls)?;
    let label = row.name.as_str();
    if !row.float {
        return (checked["status"] == "exact" && domains::choice(algorithm, row))
            .then_some((label, "choice", "index"));
    }
    let unit = domains::unit(algorithm, row)?;
    if let Some(step) = domains::step(algorithm, row) {
        let scale = 1. / step;
        if row.resolution != Some(step as f32)
            || row.value != ((f64::from(row.value) * scale).round() / scale) as f32
        {
            return None;
        }
    }
    match (row.widget, row.position) {
        (1, None) if row.object.ends_with("-obj") => Some((label, "float", unit)),
        (31, Some(_)) => Some((label, "display", numeric_display(row, unit)?)),
        _ => None,
    }
}

// For text entry, require a plain finite number in the registered unit.
fn numeric_display(row: &Row, unit: &'static str) -> Option<&'static str> {
    let shown = display_number(row, unit)?.parse::<f32>().ok()?;
    (shown.is_finite() && (shown - row.value).abs() <= 0.5).then_some(unit)
}

fn display_number<'a>(row: &'a Row, unit: &str) -> Option<&'a str> {
    let text = row.display.as_deref()?.trim();
    if unit == "raw" {
        Some(text)
    } else if unit == "cents" {
        Some(text.strip_suffix('c')?.trim())
    } else {
        Some(text.strip_suffix(unit)?.trim())
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{mix_sample, observation};
    use super::*;
    use crate::h90::{install::device::tests::guarded_program, source::example_room};

    fn gain() -> Row {
        Row {
            address: [1, 4, 0],
            object: "alg-in-gain-obj".into(),
            name: "In Gain".into(),
            value: -1.,
            min: -60.,
            max: 12.,
            position: None,
            resolution: None,
            widget: 1,
            float: true,
            tempo: false,
            legacy_position: false,
            default: Some(0.),
            display: None,
            choices: vec![],
        }
    }

    #[test]
    fn restricted_menus_need_the_exact_single_saved_ordinal_and_label_order() {
        use crate::h90::builder::Object;
        for (algorithm, index, object, label, options) in [
            (
                "Aggravate",
                11,
                "PUMPSOURCE-obj",
                "Pump Control",
                ["Pump Rate", "Manual"],
            ),
            (
                "PolyFlex",
                14,
                "AutoEngage:1-obj",
                "Auto Engage",
                ["Off", "On"],
            ),
            (
                "GrainMod",
                3,
                "RETRIG_SRC-obj",
                "Retrig Src",
                ["Manual", "Envelope"],
            ),
        ] {
            let mut row = Row {
                address: [0, 6, index],
                object: object.into(),
                name: label.into(),
                choices: options.map(String::from).to_vec(),
                value: 0.,
                min: 0.,
                max: 1.,
                resolution: Some(1.),
                widget: 19,
                float: false,
                ..gain()
            };
            let mut effect = Effect {
                label: "Synthetic".into(),
                code: 0,
                properties: Default::default(),
                payload: None,
                assignments: vec![],
                objects: vec![Object {
                    name: object.into(),
                    properties: vec![(0, 3, 0)],
                }],
            };
            let mut checks = [json!({"address":row.address,"key":object,"status":"exact",
                "saved":0,"working":0,"linked":{}})];
            assert!(guarded_menu(algorithm, &row, &checks, &effect));
            row.choices.swap(0, 1);
            assert!(!guarded_menu(algorithm, &row, &checks, &effect));
            row.choices.swap(0, 1);
            checks[0]["status"] = "precision".into();
            assert!(!guarded_menu(algorithm, &row, &checks, &effect));
            checks[0]["status"] = "exact".into();
            effect.objects[0].properties.push((2, 3, 1));
            assert!(!guarded_menu(algorithm, &row, &checks, &effect));
            assert!(!comparison::object_menus(algorithm, 0).any(|(name, _, _)| name == label));
        }
    }

    fn example(r: &Row) -> Control {
        Control {
            address: r.address,
            object: r.object.clone(),
            value: json!(r.value),
            label: Some(r.name.clone()),
            key: None,
            display: None,
            has_mapping: false,
            midi_cc: None,
        }
    }

    #[test]
    fn require_identity_clean_selection_and_saved_knob_match() -> Result<()> {
        let names = ["Room", "Thru"];
        // The shared sample maps Mix to CC zero. A real assignment, even
        // to CC 0, must exclude only its own target.
        let mapped = discover(&mix_sample(None, None)?, names)?;
        assert!(mapped.iter().all(|t| t.control != "Mix"));
        assert!(mapped.iter().any(|t| t.control == "Size"));
        let saved = guarded_program(&example_room(false, None))?;
        let (mut initial, _) = observation(&saved, None, &[])?;
        let candidates = discover(&initial, names)?;
        let mix = candidates
            .iter()
            .find(|t| t.control == "Mix")
            .expect("Room Mix available");
        assert_eq!(mix.address, [0, 6, 0]);
        assert!(
            candidates
                .iter()
                .all(|t| t.side == 'A' && t.algorithm == "Room")
        );
        assert_eq!(mix.current, 16.);
        assert_eq!(mix.step, Some(1.));
        assert_eq!(mix.probe(), Some(15.));
        assert_eq!(mix.wire_value(16., true)?, ("position", 16. / 128.));
        assert_eq!(mix.wire_value(15., false)?, ("display", 15.));
        assert!(mix.validate_requested(15.).is_ok());
        for value in [14.5, 14.00000001, -1., 101., f64::NAN, f64::INFINITY] {
            assert!(mix.validate_requested(value).is_err());
        }
        assert!(discover(&initial, ["Thru", "Room"]).is_err());
        let marked = mix_sample(Some(1), Some(14.))?;
        assert!(discover(&marked, names).is_err());
        let (other, _) = observation(&saved, None, &[([0, 6, 0], 15.)])?;
        assert!(discover(&other, names)?.iter().all(|t| t.control != "Mix"));
        initial.inventory.profile = None;
        assert!(discover(&initial, names).is_err());
        Ok(())
    }

    #[test]
    fn reject_assigned_mismatched_and_unstored_general_controls() {
        let r = gain();
        let c = example(&r);
        let saved = Some(PropertyValue::Float(-1.));
        assert!(independent(&r, &c));
        assert_eq!(common(&r, saved), Some(("input_gain_db", "float", "dB")));
        assert!(common(&r, None).is_none());
        assert!(common(&r, Some(PropertyValue::Float((-1.0_f32).next_up()))).is_none());
        assert!(common(&r, Some(PropertyValue::Integer(0))).is_none());
        let mut mapped = c.clone();
        mapped.has_mapping = true;
        assert!(!independent(&r, &mapped));
        let mut other = r.clone();
        other.address[2] = 1;
        assert!(!independent(&other, &c));
        assert!(common(&other, saved).is_none());
        other.object = "alg-out-gain-obj".into();
        other.name = "Out Gain".into();
        assert_eq!(
            common(&other, saved),
            Some(("output_gain_db", "float", "dB"))
        );
        let mut bypass = r;
        bypass.address[2] = 2;
        bypass.object = "alg-bypass-obj".into();
        bypass.name = "Bypass".into();
        bypass.min = 0.;
        bypass.max = 1.;
        bypass.value = 0.;
        bypass.float = false;
        bypass.widget = 45;
        assert_eq!(
            common(&bypass, Some(PropertyValue::Integer(0))),
            Some(("bypass", "bypass", "boolean"))
        );
        assert!(common(&bypass, Some(PropertyValue::Integer(1))).is_none());
        bypass.widget = 19;
        assert!(common(&bypass, Some(PropertyValue::Integer(0))).is_none());
    }

    #[test]
    fn quantized_display_limits_new_work_without_losing_old_observations() {
        let target = Target {
            points: None,
            side: 'A',
            address: [0, 6, 7],
            algorithm: "Sculpt".into(),
            control: "Filter Post".into(),
            draft_control: None,
            min: -100.,
            max: 100.,
            current: 100.,
            position: Some(1.),
            default: Some(-100.),
            mode: "display".into(),
            unit: "raw".into(),
            step: Some(1.),
        };
        assert!(target.validate_domain(99.).is_ok());
        assert!(target.validate_requested(99.).is_err());
        assert!(target.validate_requested(100.).is_ok());
        assert_eq!(target.probe(), Some(-100.));
    }

    #[test]
    fn gain_request_checks_user_precision_before_wire_conversion() -> Result<()> {
        let r = gain();
        let mut target = Target {
            points: None,
            draft_control: None,
            address: r.address,
            control: "input_gain_db".into(),
            mode: "float".into(),
            algorithm: "Mute".into(),
            side: 'B',
            min: r.min,
            max: r.max,
            current: r.value,
            default: r.default,
            unit: "dB".into(),
            position: None,
            step: Some(0.1),
        };
        assert_eq!(target.probe(), Some(-1.5));
        for i in -600..=120 {
            let n = f64::from(i) / 10.;
            target.validate_requested(n)?;
            target.validate_requested(f64::from(n as f32))?;
        }
        for value in [-60.1, 12.1, -1.25, 1.99999999, f64::NEG_INFINITY, 1e-90] {
            assert!(target.validate_requested(value).is_err());
        }
        target.current = -60.;
        assert_eq!(target.probe(), Some(-59.5));
        target.mode = "bypass".into();
        target.min = 0.;
        target.max = 1.;
        target.current = 1.;
        target.step = Some(1.);
        assert_eq!(target.probe(), Some(0.));
        assert!(target.validate_requested(0.25).is_err());
        assert!(target.validate_requested(1.).is_ok());
        Ok(())
    }

    #[test]
    fn direct_steps_and_linked_times_are_separate() {
        let mut row = Row {
            address: [0, 6, 11],
            name: "Bend Range".into(),
            object: "bend:1-obj".into(),
            value: 3.,
            min: 1.,
            max: 12.,
            resolution: Some(1.),
            ..gain()
        };
        let actual = [json!({"status":"exact","address":row.address,"working":3.,"saved":3.})];
        assert!(knob("VocalShiftMIDI", &row, &actual).is_some());
        row.resolution = Some(0.1);
        assert!(knob("VocalShiftMIDI", &row, &actual).is_none());
        let row = Row {
            address: [1, 6, 5],
            name: "Pre Delay".into(),
            object: "pdly-obj".into(),
            value: 999.,
            min: 1.,
            max: 999.,
            resolution: Some(1.),
            display: Some("999 ms".into()),
            position: Some(1.),
            widget: 42,
            ..gain()
        };
        let check = [
            json!({"address":row.address,"key":row.object,"status":"exact","working":999.,"saved":999.,
            "linked":{"subdivision":{"status":"exact","working":0.0,"saved":0.0}}}),
        ];
        assert!(knob("SP2016 Reverb", &row, &check).is_none());
    }

    #[test]
    fn whole_step_controls_and_legacy_menus_bind_independent_metadata() {
        for (algorithm, index, name, min, max, unit) in [
            ("Cosmic Web", 2, "AutoRetrig", -80., 0., "dB"),
            ("Instant Phaser", 9, "Manual", 0., 100., "raw"),
            ("Instant Flanger", 9, "Manual", 0., 100., "raw"),
            ("VocalShift", 29, "Quant Error", 0., 50., "cents"),
        ] {
            let mut row = Row {
                address: [1, 6, index],
                name: name.into(),
                value: 0.,
                min,
                max,
                resolution: Some(1.),
                ..gain()
            };
            let checked = [json!({"status":"exact","address":row.address,"working":0.,"saved":0.})];
            assert_eq!(knob(algorithm, &row, &checked), Some((name, "float", unit)));
            row.resolution = Some(0.1);
            assert!(knob(algorithm, &row, &checked).is_none());
        }
        for (algorithm, index, name, object, choices) in [
            ("Diatonic", 8, "Quant", "Quant-obj", "Off,On"),
            ("MicroPitch", 6, "Shape", "shape-obj", "-ENV,LFO,+ENV"),
            ("Quadravox", 8, "Quant", "Quant-obj", "Off,On"),
            (
                "Sculpt",
                11,
                "Stereo Mode",
                "stereo_mode-obj",
                "Dual Mono,Split",
            ),
        ] {
            let mut row = Row {
                address: [0, 6, index],
                name: name.into(),
                value: 0.,
                min: 0.,
                max: (choices.split(',').count() - 1) as f32,
                resolution: Some(1.),
                widget: 19,
                float: false,
                object: object.into(),
                choices: choices.split(',').map(String::from).collect(),
                ..gain()
            };
            let checked = [json!({"status":"exact","address":row.address,"working":0,"saved":0})];
            assert_eq!(
                knob(algorithm, &row, &checked),
                Some((name, "choice", "index"))
            );
            row.choices.swap(0, 1);
            assert!(knob(algorithm, &row, &checked).is_none());
            row.choices.swap(0, 1);
            row.position = Some(0.);
            assert!(knob(algorithm, &row, &checked).is_none());
        }
    }

    #[test]
    fn isolated_grid_trials_require_an_exact_unlinked_aligned_start() {
        let mut count = 0;
        for rule in &crate::h90::profile::LIVE.positions {
            let Some(grid) = &rule.grid_trial else {
                continue;
            };
            let [min, max] = rule.bounds.unwrap();
            let (object, integer) =
                comparison::legacy_field(rule.algorithm, rule.index, grid.key).unwrap();
            assert!(!integer);
            let step = 1. / f32::from(grid.ticks);
            let row = Row {
                address: [0, 6, rule.index],
                name: rule.label.into(),
                object: object.into(),
                display: Some("Original".into()),
                legacy_position: true,
                value: min,
                min,
                max,
                position: Some(0.),
                widget: 31,
                resolution: Some(step),
                ..gain()
            };
            let checked = [
                json!({"status":"exact","key":grid.key,"address":row.address,
                "working":min,"saved":min,"linked":{}}),
            ];
            let fields = std::collections::BTreeMap::from([(grid.key, object)]);
            let trial = |row: &Row, checked: &[Value]| {
                positions::proposal(rule.algorithm, row, checked, &fields)
            };
            let point = trial(&row, &checked).unwrap();
            assert!(point > 0. && point < 1.);
            assert_eq!((point / step).round() * step, point);
            assert!(positions::standalone(rule.algorithm, &row, &checked, point));
            assert!(knob(rule.algorithm, &row, &checked).is_none());
            for bad in [
                Row {
                    resolution: Some(step.next_up()),
                    ..row.clone()
                },
                Row {
                    tempo: true,
                    ..row.clone()
                },
                Row {
                    legacy_position: false,
                    ..row.clone()
                },
                Row {
                    max: max.next_up(),
                    ..row.clone()
                },
                Row {
                    object: "tjknobs-knob99".into(),
                    ..row.clone()
                },
                Row {
                    display: None,
                    ..row.clone()
                },
            ] {
                assert!(trial(&bad, &checked).is_none());
            }
            let unaligned = Row {
                position: Some(step / 2.),
                value: (step / 2.) * max,
                ..row.clone()
            };
            let mut changed = checked.clone();
            changed[0]["working"] = json!(unaligned.value);
            changed[0]["saved"] = json!(unaligned.value);
            assert_eq!(
                positions::grid_blocker(rule.algorithm, &unaligned),
                Some("off_grid_start")
            );
            assert!(trial(&unaligned, &changed).is_none());
            let mut changed = checked.clone();
            changed[0]["linked"] = json!({"subdivision":{"status":"exact"}});
            assert!(trial(&row, &changed).is_none());
            let mut precision = checked.clone();
            precision[0]["status"] = "precision".into();
            precision[0]["scalar_status"] = "precision".into();
            precision[0]["saved"] = json!(1e-50);
            assert_eq!(positions::same_scalar(&precision[0], min), Some(true));
            assert!(trial(&row, &precision).is_none());
            count += 1;
        }
        assert_eq!(count, 12);
    }

    #[test]
    fn legacy_positions_require_a_matched_unlinked_start_and_a_reviewed_widget() {
        let row = Row {
            address: [1, 6, 1],
            name: "Pitch Mix".into(),
            object: "tjknobs-knob9".into(),
            display: Some("A10+B10".into()),
            legacy_position: true,
            value: 50.,
            min: 0.,
            max: 100.,
            position: Some(0.5),
            widget: 31,
            resolution: Some(0.01),
            ..gain()
        };
        let checked = [
            json!({"status":"exact","key":"pmix","address":row.address,"working":50.,"saved":50.,"linked":{}}),
        ];
        let fields = std::collections::BTreeMap::from([("pmix", "tjknobs-knob9")]);
        let trial = |r: &Row, c: &[Value]| positions::proposal("MicroPitch", r, c, &fields);
        assert_eq!(trial(&row, &checked), Some(0.25));
        assert!(knob("MicroPitch", &row, &checked).is_none());
        let mut modified = checked.clone();
        modified[0]["linked"]["subdivision"] = json!({"status":"exact"});
        assert!(trial(&row, &modified).is_none());
        modified = checked.clone();
        modified[0]["status"] = "mismatch".into();
        assert!(trial(&row, &modified).is_none());
        modified[0]["status"] = "precision".into();
        assert!(trial(&row, &modified).is_none());
        modified[0]["scalar_status"] = "precision".into();
        assert!(trial(&row, &modified).is_none());
        modified[0]["saved"] = json!(50.00000001);
        assert_eq!(trial(&row, &modified), Some(0.25));
        assert!(positions::standalone("MicroPitch", &row, &modified, 0.25));
        modified[0]["saved"] = json!(50.001);
        assert!(trial(&row, &modified).is_none());
        let stepped = Row {
            resolution: Some(0.1),
            ..row.clone()
        };
        assert_eq!(trial(&stepped, &checked), Some(0.4));
        assert!(positions::standalone("MicroPitch", &stepped, &checked, 0.4));
        modified = checked.clone();
        modified[0]["saved"] = json!(50.00000001);
        assert!(trial(&row, &modified).is_none());
        modified[0]["key"] = "other".into();
        modified[0]["saved"] = json!(50.);
        assert!(trial(&row, &modified).is_none());
        assert!(trial(&row, &[checked[0].clone(), checked[0].clone()]).is_none());
        for invalid in [
            Row {
                name: "Feedback".into(),
                ..row.clone()
            },
            Row {
                widget: 42,
                ..row.clone()
            },
            Row {
                tempo: true,
                ..row.clone()
            },
            Row {
                position: Some(0.50001),
                ..row.clone()
            },
            Row {
                object: "other-obj".into(),
                ..row.clone()
            },
            Row {
                max: 101.,
                ..row.clone()
            },
            Row {
                resolution: None,
                ..row.clone()
            },
            Row {
                resolution: Some(1. / 29.),
                ..row.clone()
            },
            Row {
                object: "tjknobs-knob6".into(),
                ..row.clone()
            },
        ] {
            assert!(trial(&invalid, &checked).is_none());
        }
        let mut c = example(&row);
        c.midi_cc = Some(crate::h90::sysex::MidiCc {
            number: 0,
            raw_endpoints: [0., 1.],
        });
        assert!(!independent(&row, &c));
    }

    #[test]
    fn menu_entries_require_an_exact_saved_value_and_all_choices_in_order() -> Result<()> {
        for bank in 0..=1 {
            let mut row = gain();
            row.address = [bank, 6, 3];
            row.object = "THICK-obj".into();
            row.name = "Thick".into();
            row.resolution = Some(1.);
            row.widget = 19;
            row.float = false;
            row.value = 1.;
            row.min = 0.;
            row.max = 2.;
            row.choices = ["Off", "On", "More On"].map(String::from).to_vec();
            let mut observed = example(&row);
            observed.value = json!(1);
            let ok = [json!({"status":"exact","address":row.address,"working":1,"saved":1})];
            assert!(independent(&row, &observed));
            assert_eq!(
                knob("Aggravate", &row, &ok),
                Some(("Thick", "choice", "index"))
            );
            let mut info = json!({});
            describe_value(&mut info, &row);
            assert_eq!(info["current_label"], "On");
            assert_eq!(info["choices"], json!(["Off", "On", "More On"]));
            let target = Target {
                points: None,
                draft_control: None,
                address: row.address,
                side: ['A', 'B'][bank as usize],
                algorithm: "Aggravate".into(),
                control: row.name.clone(),
                mode: "choice".into(),
                current: row.value,
                min: row.min,
                max: row.max,
                step: Some(1.),
                position: None,
                default: None,
                unit: "index".into(),
            };
            assert_eq!(target.probe(), Some(0.));
            assert_eq!(target.wire_value(2., false)?, ("choice", 2.));
            assert_eq!(target.wire_value(1., true)?, ("choice", 1.));
            for bad in [-1., 0.5, 1.00000001, 2.00000001, 3.] {
                assert!(target.validate_requested(bad).is_err());
            }
            let mut mismatch = ok.clone();
            mismatch[0]["status"] = "mismatch".into();
            assert!(knob("Aggravate", &row, &mismatch).is_none());
            observed.has_mapping = true;
            assert!(!independent(&row, &observed));
            let locked = unavailable("A", "Aggravate", &observed, Some(&row), Some(&ok[0]), 1);
            assert_eq!(locked["editable"], false);
            assert_eq!(locked["reason"], "assigned");
            row.choices.swap(0, 2);
            assert!(knob("Aggravate", &row, &ok).is_none());
            row.choices.swap(0, 2);
            row.max = 3.;
            assert!(knob("Aggravate", &row, &ok).is_none());
            row.max = 2.;
            row.object = "Other-obj".into();
            assert!(knob("Aggravate", &row, &ok).is_none());
        }
        Ok(())
    }

    #[test]
    fn display_units_and_delay_mode_are_independently_verified_on_each_side() {
        for bank in 0..=1 {
            let mut tempo = example(&gain());
            tempo.address = [bank, 4, 4];
            tempo.object = "alg-tempo-mode-obj".into();
            tempo.value = json!(0);
            let disabled = Some(PropertyValue::Integer(0));
            assert!(unsynced(disabled, Some(false), Some(&tempo)));
            assert!(!unsynced(disabled, None, Some(&tempo)));
            assert!(!unsynced(None, Some(false), Some(&tempo)));
            assert!(!unsynced(disabled, Some(true), Some(&tempo)));
            tempo.has_mapping = true;
            assert!(!unsynced(disabled, Some(false), Some(&tempo)));
            tempo.has_mapping = false;
            tempo.value = json!(1);
            assert!(!unsynced(disabled, Some(false), Some(&tempo)));
            let enabled = Some(PropertyValue::Integer(1));
            assert!(mode_agrees(enabled, Some(&tempo)));
            assert!(!mode_agrees(disabled, Some(&tempo)));
            assert!(!mode_agrees(Some(PropertyValue::Float(1.)), Some(&tempo)));
            assert!(!mode_agrees(Some(PropertyValue::Integer(2)), Some(&tempo)));
            tempo.has_mapping = true;
            assert!(!mode_agrees(enabled, Some(&tempo)));
            tempo.has_mapping = false;
            tempo.value = json!(1.);
            assert!(!mode_agrees(enabled, Some(&tempo)));

            for (name, index, label, min, max, text, unit, delay) in [
                ("MicroPitch", 2, "Pitch A", 0., 50., "8 c", "cents", false),
                ("EQ Compressor", 0, "Gain 1", -18., 12., "8 dB", "dB", false),
                ("SpaceTime", 7, "Delay A", 0., 2500., "8 ms", "ms", true),
                ("Quadravox", 6, "Delay D", 0., 1480., "8 ms", "ms", true),
            ] {
                let mut row = gain();
                row.address = [bank, 6, index];
                row.widget = 31;
                row.name = label.into();
                row.position = Some(0.25);
                row.display = Some(text.into());
                row.min = min;
                row.max = max;
                row.value = 8.;
                let controls =
                    [json!({"status":"exact","address":row.address,"working":8.0,"saved":8.0})];
                assert_eq!(delay_entry(&row), delay);
                assert_eq!(knob(name, &row, &controls), Some((label, "display", unit)));
                for wrong in ["8 Hz", "8", "11 c", "1/8"] {
                    row.display = Some(wrong.into());
                    assert!(knob(name, &row, &controls).is_none());
                }
            }
        }
    }

    #[test]
    fn legacy_controls_require_their_specific_numeric_domain() {
        let mut row = gain();
        row.widget = 31;
        row.position = Some(0.2);
        row.display = Some("2".into());
        row.value = 2.;
        for (name, index, label, min, max) in [
            ("Filter Pong", 9, "Filter", 0., 100.),
            ("Tape Echo", 7, "Wow", 0., 10.),
            ("Tape Echo", 8, "Flutter", 0., 10.),
            ("Tape Echo", 9, "Filter", 0., 100.),
            ("PitchFuzz", 1, "Fuzz Tone", -100., 100.),
        ] {
            row.address = [0, 6, index];
            row.name = label.into();
            row.min = min;
            row.max = max;
            let controls =
                [json!({"status":"exact","address":row.address,"working":2.0,"saved":2.0})];
            assert_eq!(knob(name, &row, &controls), Some((label, "display", "raw")));
            row.max += 1.;
            assert!(knob(name, &row, &controls).is_none());
            row.max = max;
            row.name = "Feedback".into();
            assert!(knob(name, &row, &controls).is_none());
        }
    }

    #[test]
    fn one_unresolved_knob_and_its_neighbors_are_independent() {
        let mut row = gain();
        row.address = [1, 6, 0];
        row.name = "Mix".into();
        row.object = "Mix-obj".into();
        row.min = 0.;
        row.max = 100.;
        row.value = 34.;
        let valid =
            json!({"status":"exact","address":[1,6,0],"working":34.0,"saved":34.0,"key":"Mix-obj"});
        let mismatch = json!({"status":"mismatch","address":[1,6,1],"working":34.0,"saved":34.0});
        let controls = [valid, mismatch];
        assert_eq!(
            knob("Wormhole", &row, &controls),
            Some(("Mix", "float", "raw"))
        );
        let mut bad = row.clone();
        bad.address[2] = 1;
        assert!(knob("Wormhole", &bad, &controls).is_none());
        bad.address[2] = 2;
        assert!(knob("Wormhole", &bad, &controls).is_none());
        bad.address[2] = 0;
        bad.value = 34.01;
        assert!(knob("Wormhole", &bad, &controls).is_none());
        bad.value = 34.;
        bad.position = Some(0.34);
        assert!(knob("Wormhole", &bad, &controls).is_none());
        bad.widget = 31;
        bad.display = Some("34".into());
        assert!(knob("Wormhole", &bad, &controls).is_none());
        assert_eq!(
            knob("Room", &bad, &controls),
            Some(("Mix", "display", "raw"))
        );
        for text in ["1/8", "A10+B8", "100", "OFF", "NaN"] {
            bad.display = Some(text.into());
            assert!(knob("Room", &bad, &controls).is_none());
        }
        let mut next = row.clone();
        next.tempo = true;
        assert!(!independent(&next, &example(&row)));
        for text in ["Feedback", "Record", "Play", "Tap", "Mod Source"] {
            next.name = text.into();
            assert!(knob("Wormhole", &next, &controls).is_none());
        }
    }
}
