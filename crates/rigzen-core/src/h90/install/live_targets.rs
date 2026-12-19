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
mod domains;

#[derive(Clone, Debug, Serialize)]
pub(super) struct Target {
    pub address: [u32; 3],
    pub side: char,
    pub algorithm: String,
    pub control: String,
    pub current: f32,
    pub min: f32,
    pub max: f32,
    pub step: Option<f64>,
    pub mode: String,
    pub position: Option<f32>,
    pub default: Option<f32>,
    pub unit: String,
}

impl Target {
    /// The device derives positions from text for these nonlinear controls.
    /// Writing the stored position back can lose precision in the scalar.
    pub(super) fn restore_by_value(&self) -> bool {
        self.mode == "display"
            && (matches!(
                (self.algorithm.as_str(), self.control.as_str()),
                ("HotSawz", "Attack") | ("H910 H949", "Mix")
            ) || ((self.min, self.max) == (-100., 100.)
                && live_knob::position_residue(self.position, self.current).is_some()))
    }

    /// A changed manual value must still be the same independent control,
    /// and must be expressible by the normal working tone planner.
    pub(super) fn validate_observation(&self, row: &Row, control: &Control) -> Result<()> {
        ensure!(
            self.address == row.address && independent(row, control),
            "unexpected or assigned manual H90 control"
        );
        let original = row.value == self.current;
        if !original {
            self.validate_requested(f64::from(row.value))?;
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
        ensure!(
            value.is_finite()
                && (f64::from(self.min)..=f64::from(self.max)).contains(&value)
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
        match self.mode.as_str() {
            "float" if self.address[1] == 4 => ensure!(
                (value * 10.).round() / 10. == value,
                "H90 gain requires increments of 0.1 dB"
            ),
            "float" => (),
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
        let n = self.current;
        let pair = match self.mode.as_str() {
            "bypass" => [1. - n; 2],
            "display" => [n.round() - 1., n.round() + 1.],
            "float" if self.address[1] == 4 => {
                let ticks = (n * 10.).round();
                [(ticks - 5.) / 10., (ticks + 5.) / 10.]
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

pub(super) fn discover(before: &WorkingObservation, names: [&str; 2]) -> Result<Vec<Target>> {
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
    let mut addresses = BTreeSet::new();
    let mut labels = BTreeSet::new();
    for (bank, side) in ["A", "B"].into_iter().enumerate() {
        let name = names[bank];
        if name == "Thru" {
            continue;
        }
        let effect = Effect::read(&saved, bank)?;
        let variant = comparison::live_variant(
            &effect,
            saved.algorithm_data.get(&['A', 'B'][bank]),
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
            {
                continue;
            }
            let spec = match row.address[1] {
                4 => common(
                    row,
                    effect.properties.get(&row.address[2]).map(|v| v.scalar),
                ),
                6 => knob(name, row, controls),
                _ => None,
            };
            let Some((control, mode, unit)) = spec else {
                continue;
            };
            ensure!(
                labels.insert((bank, control)),
                "ambiguous H90 live control name"
            );
            targets.push(Target {
                address: row.address,
                side: ['A', 'B'][bank],
                algorithm: name.into(),
                control: control.into(),
                current: row.value,
                min: row.min,
                max: row.max,
                step: match mode {
                    "bypass" | "display" => Some(1.),
                    "float" if row.address[1] == 4 => Some(0.1),
                    _ => None,
                },
                mode: mode.into(),
                position: row.position,
                default: row.default,
                unit: unit.into(),
            });
        }
    }
    targets.sort_by_key(|t| t.address);
    Ok(targets)
}

fn independent(row: &Row, observed: &Control) -> bool {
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

fn knob<'a>(algorithm: &str, row: &'a Row, controls: &[Value]) -> Option<Spec<'a>> {
    if !row.float {
        return None;
    }
    let address = json!(row.address);
    let checked = controls.iter().find(|v| v["address"] == address)?;
    if !matches!(checked["status"].as_str(), Some("exact" | "precision"))
        || checked["working"].as_f64()? != f64::from(row.value)
        || checked["saved"].as_f64()? as f32 != row.value
    {
        return None;
    }
    let label = row.name.as_str();
    let unit = domains::unit(algorithm, row)?;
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
            widget: 1,
            float: true,
            tempo: false,
            default: Some(0.),
            display: None,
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
    fn gain_request_checks_user_precision_before_wire_conversion() -> Result<()> {
        let r = gain();
        let mut target = Target {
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
