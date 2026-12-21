//! A stored amount and the selector that makes it effective are separate.
//! Read the selector from the current side on every discovery and request.
use super::*;
use wire_live::Row;

pub(super) struct Activation<'a> {
    pub(super) selector: &'static str,
    any_of: &'static [&'static str],
    current: Option<&'a str>,
    ordinal: Option<f64>,
    independent: bool,
    trial: bool,
}

impl Activation<'_> {
    fn active(&self) -> Option<bool> {
        self.current.map(|label| self.any_of.contains(&label))
    }

    pub(super) fn editable(&self) -> bool {
        self.independent || self.active() == Some(true)
    }

    pub(super) fn exercise(&self) -> bool {
        self.editable() || self.trial
    }

    pub(super) fn describe(&self) -> Value {
        json!({"control":self.selector,"any_of":self.any_of,"current":self.current,
            "active":self.active(),"independent_edit":self.independent})
    }

    pub(super) fn validate(&self, side: char, request: &LiveRequest) -> Result<()> {
        match request {
            LiveRequest::Change { changes } => {
                ensure!(
                    self.editable(),
                    "H90 control requires {side}.{} set to one of {:?}",
                    self.selector,
                    self.any_of
                );
                ensure!(
                    !changes.iter().any(|item| item.side == side
                        && item.control == self.selector
                        && Some(item.value) != self.ordinal),
                    "verify {side}.{} before editing its dependent control",
                    self.selector
                );
            }
            // Each exercise returns to the exact selection before advancing.
            LiveRequest::Exercise { .. } => {
                ensure!(self.exercise(), "unverified H90 selector {}", self.selector)
            }
            _ => (),
        }
        Ok(())
    }
}

const PHASER: &str = "Oscillator,Envelope,Manual,Osc + Env,Osc + Man,Env + Man,All";
const FLANGER: &str = "Oscillator,Manual,Envelope,Osc + Man,Osc + Env,Man + Env,All";

fn observed<'a>(
    rows: &'a [Row],
    address: [u32; 3],
    algorithm: &str,
    selector: &str,
) -> Option<(&'a str, f64)> {
    let row = rows.iter().find(|row| row.address == address)?;
    let labels = match (algorithm, selector, row.object.as_str()) {
        ("Stutter", "Trigger Mode", _) if live_targets::stutter::selector(row) => {
            return Some((row.choices.get(row.value as usize)?, f64::from(row.value)));
        }
        ("Instant Phaser", "Source", "Source-obj") => PHASER,
        ("Instant Flanger", "Source", "msrc-obj") => FLANGER,
        _ => crate::h90::comparison::menu(algorithm, address[2], &row.object, selector)?,
    };
    if row.name != selector
        || row.widget != 19
        || row.resolution != Some(1.)
        || row.position.is_some()
        || row.float
        || row.tempo
        || row.min != 0.
        || row.max + 1. != row.choices.len() as f32
        || row.value.fract() != 0.
        || !(0.0..=row.max).contains(&row.value)
        || !labels.split(',').eq(row.choices.iter().map(String::as_str))
    {
        return None;
    }
    Some((
        row.choices.get(row.value as usize)?.as_str(),
        f64::from(row.value),
    ))
}

impl LiveSession {
    pub(super) fn activation<'a>(
        &self,
        target: &Target,
        rows: &'a [Row],
    ) -> Option<Activation<'a>> {
        let algorithm = target.algorithm.as_str();
        let (selector, index, any_of): (_, _, &'static [&'static str]) =
            match (algorithm, target.control.as_str()) {
                ("SP2016 Reverb", "Low Freq" | "Low Gain" | "High Freq" | "High Gain") => (
                    "ReverbType",
                    1,
                    &["Vntg St Room", "Vntg Room", "Mdrn St Room", "Mdrn Room"],
                ),
                ("Instant Phaser", "Manual") => {
                    ("Source", 1, &["Manual", "Osc + Man", "Env + Man", "All"])
                }
                ("Instant Flanger", "Manual") => {
                    ("Source", 1, &["Manual", "Osc + Man", "Man + Env", "All"])
                }
                ("Instant Phaser", "Env Thresh") => {
                    ("Source", 1, &["Envelope", "Osc + Env", "Env + Man", "All"])
                }
                ("Instant Flanger", "Env Thresh") => {
                    ("Source", 1, &["Envelope", "Osc + Env", "Man + Env", "All"])
                }
                ("MicroPitch", "Mod Rate") => ("Shape", 6, &["LFO"]),
                ("Stutter", "Chance") => ("Trigger Mode", 3, &["Chance"]),
                ("Stutter", "Env Sens") => ("Trigger Mode", 3, &["Envelope"]),
                ("VocalShift", "Quant Error") => ("Quant", 4, &["on"]),
                // Attack has independently round-tripped. The Gate mode is
                // not a verified menu on this layout, so activity is unknown.
                ("HotSawz", "Attack") => {
                    return Some(Activation {
                        selector: "Gate",
                        any_of: &["Cutoff", "Volume", "Pitch", "Depth"],
                        current: None,
                        ordinal: None,
                        independent: true,
                        trial: false,
                    });
                }
                _ => return None,
            };
        let address = [target.address[0], 6, index];
        let known = self.targets.iter().any(|s| {
            s.address == address
                && s.algorithm == algorithm
                && s.control == selector
                && s.mode == "choice"
                && !self.manual.protects(s)
        }) || selector == "Source"
            && self.read_only.iter().any(|s| {
                s["address"] == json!(address)
                    && s["algorithm"] == algorithm
                    && s["control"] == selector
                    && s["comparison"] == "exact"
                    && matches!(s["reason"].as_str(), Some("assigned" | "unverified_choice"))
            });
        let (current, ordinal) = known
            .then(|| observed(rows, address, algorithm, selector))
            .flatten()
            .unzip();
        // Independent changes and exact reversals were observed in these
        // inactive modes. No audible result follows from that evidence.
        let independent = matches!(
            (selector, target.control.as_str(), current),
            ("ReverbType", _, Some("Mdrn Plate"))
                | ("Source", "Env Thresh", Some("Oscillator"))
                | ("Trigger Mode", "Chance", Some("Envelope"))
        );
        let trial = target.control == "Manual" && current == Some("Oscillator");
        Some(Activation {
            selector,
            any_of,
            current,
            ordinal,
            independent,
            trial,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::Rig;
    use super::*;

    fn menu(name: &str, key: &str, index: u32, labels: &str) -> Row {
        let choices = labels.split(',').map(String::from).collect::<Vec<_>>();
        Row {
            address: [0, 6, index],
            object: key.into(),
            name: name.into(),
            value: 0.,
            min: 0.,
            max: (choices.len() - 1) as f32,
            resolution: Some(1.),
            widget: 19,
            position: None,
            display: None,
            choices,
            float: false,
            default: Some(0.),
            tempo: false,
            legacy_position: false,
        }
    }

    #[test]
    fn require_the_current_exact_selector_and_recheck_each_request() -> Result<()> {
        let mut session = Rig::new()?.session()?;
        let mut target = session.targets[0].clone();
        target.address = [0, 6, 29];
        target.control = "Quant Error".into();
        target.algorithm = "VocalShift".into();
        let mut selector = target.clone();
        selector.address = [0, 6, 4];
        selector.control = "Quant".into();
        selector.mode = "choice".into();
        session.targets = vec![selector];
        let mut rows = [menu("Quant", "Quant-obj", 4, "off,on")];
        let change = |value| LiveRequest::Change {
            changes: vec![LiveChange {
                side: 'A',
                control: "Quant".into(),
                value,
            }],
        };
        let inactive = session.activation(&target, &rows).unwrap();
        assert_eq!(inactive.describe()["active"], false);
        assert!(!inactive.exercise());
        assert!(inactive.validate('A', &change(1.)).is_err());
        rows[0].value = 1.;
        let active = session.activation(&target, &rows).unwrap();
        assert_eq!(active.describe()["current"], "on");
        assert!(active.editable());
        active.validate('A', &change(1.))?;
        assert!(active.validate('A', &change(0.)).is_err());
        active.validate('A', &LiveRequest::Exercise { changes: vec![] })?;
        for fault in 0..7 {
            let mut bad = rows.clone();
            let row = &mut bad[0];
            match fault {
                0 => row.address[0] = 1,
                1 => row.choices.swap(0, 1),
                2 => row.object = "another-obj".into(),
                3 => row.float = true,
                4 => row.position = Some(0.5),
                5 => row.resolution = Some(0.5),
                _ => row.value = 1.25,
            }
            let unknown = session.activation(&target, &bad).unwrap();
            assert_eq!(unknown.active(), None);
            assert!(!unknown.exercise());
        }
        Ok(())
    }

    #[test]
    fn inactive_source_and_independent_edit_are_distinct() -> Result<()> {
        let mut session = Rig::new()?.session()?;
        let mut target = session.targets[0].clone();
        for (name, key, labels, manual) in [
            ("Instant Phaser", "Source-obj", PHASER, 2.),
            ("Instant Flanger", "msrc-obj", FLANGER, 1.),
        ] {
            target.address = [0, 6, 9];
            target.algorithm = name.into();
            target.control = "Manual".into();
            let mut rows = [menu("Source", key, 1, labels)];
            session.read_only = vec![
                json!({"address":[0,6,1],"algorithm":name,"control":"Source",
                "comparison":"exact","reason":"assigned"}),
            ];
            let inactive = session.activation(&target, &rows).unwrap();
            assert_eq!(inactive.active(), Some(false));
            assert!(!inactive.editable());
            inactive.validate('A', &LiveRequest::Exercise { changes: vec![] })?;
            assert!(
                inactive
                    .validate('A', &LiveRequest::Change { changes: vec![] })
                    .is_err()
            );
            rows[0].value = manual;
            assert_eq!(
                session.activation(&target, &rows).unwrap().active(),
                Some(true)
            );
            rows[0].value = 0.;
            target.control = "Env Thresh".into();
            let amount = session.activation(&target, &rows).unwrap();
            assert_eq!(amount.active(), Some(false));
            assert!(amount.editable());
            session.read_only[0]["comparison"] = "different".into();
            assert!(!session.activation(&target, &rows).unwrap().editable());
        }
        Ok(())
    }
}
