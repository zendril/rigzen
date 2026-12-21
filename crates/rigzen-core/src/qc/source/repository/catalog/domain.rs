//! Display intent only. None of these domains have a native encoder.
use super::super::Parameter;
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum Domain<'a> {
    Continuous {
        min: f64,
        max: f64,
        unit: &'a str,
        integer: bool,
        steps: Option<u32>,
        // An explicit calibrated increment. A step count by itself is not
        // sufficient to quantize an arbitrary continuous control.
        #[serde(skip_serializing_if = "Option::is_none")]
        increment: Option<f64>,
        #[serde(flatten)]
        curve: Curve,
    },
    Switch,
    Choice {
        choices: Vec<&'a str>,
        base: i32,
    },
}

#[derive(Serialize)]
#[serde(tag = "curve", rename_all = "snake_case")]
pub(super) enum Curve {
    Power { skew: f64 },
    Table { x: Vec<f64>, y: Vec<f64> },
}

pub(super) fn on_step(value: f64, increment: f64) -> bool {
    // Compare in display units, allowing only the roundoff of the division.
    let steps = value / increment;
    (steps - steps.round()).abs() <= f64::EPSILON * steps.abs().max(1.) * 2.
}

fn number(s: &str) -> Option<f64> {
    s.parse().ok().filter(|v: &f64| v.is_finite())
}

fn axis(s: &str, lo: f64, hi: f64) -> Option<Vec<f64>> {
    let v: Vec<_> = s
        .split(',')
        .map(|n| number(n.trim()))
        .collect::<Option<_>>()?;
    (v.first() == Some(&lo) && v.last() == Some(&hi) && v.windows(2).all(|w| w[0] < w[1]))
        .then_some(v)
}

impl<'a> Domain<'a> {
    pub(super) fn parse(p: &'a Parameter) -> Option<Self> {
        if p.fields.contains_key("toggleStep") {
            return None;
        }
        Self::draft_control(p)
    }

    // A named dependency must be resolved separately by the draft validator.
    pub(super) fn draft_control(p: &'a Parameter) -> Option<Self> {
        if p.fields.contains_key("linkedSceneMode") || p.kind == "toggleButton" {
            return None;
        }
        Self::display(p)
    }

    // Only for an explicitly checked draft menu. Never a native encoder
    // or permission to operate a button or change a linked scene mode.
    pub(super) fn draft_menu(p: &'a Parameter) -> Option<Self> {
        if p.fields.contains_key("toggleStep") {
            return None;
        }
        match Self::display(p)? {
            choice @ Self::Choice { .. } => Some(choice),
            _ => None,
        }
    }

    fn display(p: &'a Parameter) -> Option<Self> {
        let field = |name: &str| p.fields.get(name).map(String::as_str);
        if !matches!(field("hidden"), None | Some("false"))
            || !matches!(field("dynamic"), None | Some("false"))
            || matches!(
                p.name.trim().to_ascii_lowercase().as_str(),
                "plugin mode" | "grid mode" | "bypass"
            )
        {
            return None;
        }
        let min = number(field("min")?)?;
        let max = number(field("max")?)?;
        if min >= max || !(max - min).is_finite() {
            return None;
        }
        let skew = match field("skew") {
            None | Some("LIN_SKEW") => 1.,
            Some(s) => number(s).filter(|v| *v > 0. && v.recip().is_finite())?,
        };
        let steps = match field("steps") {
            None => None,
            Some(s) => Some(s.parse::<u32>().ok().filter(|&n| n >= 2)?),
        };
        let table = (field("xValues"), field("yValues"));
        match p.kind.as_str() {
            "float" | "floatWithLed" | "fader" | "int" => {
                let unit = field("units")?;
                if field("stepNames").is_some() || unit.trim() != unit || unit.len() > 32 {
                    return None;
                }
                let integer = match field("showAsInteger") {
                    None | Some("false") => p.kind == "int",
                    Some("true") => true,
                    _ => return None,
                };
                if integer && min.ceil() > max.floor() {
                    return None;
                }
                let curve = match table {
                    (None, None) => Curve::Power { skew },
                    (Some(x), Some(y)) if skew == 1. => {
                        let x = axis(x, 0., 1.)?;
                        let y = axis(y, min, max)?;
                        if x.len() != y.len() {
                            return None;
                        }
                        Curve::Table { x, y }
                    }
                    _ => return None,
                };
                Some(Self::Continuous {
                    min,
                    max,
                    unit,
                    integer,
                    steps,
                    increment: None,
                    curve,
                })
            }
            "switch" | "comboBox" | "rotarySwitch" | "toggleButton"
                if skew == 1.
                    && table == (None, None)
                    && field("units").unwrap_or_default().is_empty() =>
            {
                let count = steps?;
                let base = min as i32;
                if min != f64::from(base) || max - min != f64::from(count - 1) {
                    return None;
                }
                if p.kind == "switch"
                    && base == 0
                    && count == 2
                    && field("stepNames").is_none_or(|s| s.eq_ignore_ascii_case("off,on"))
                {
                    return Some(Self::Switch);
                }
                let choices: Vec<_> = field("stepNames")?.split(',').map(str::trim).collect();
                (choices.len() == count as usize
                    && choices.iter().all(|s| !s.is_empty() && s.len() <= 128)
                    && choices.iter().collect::<BTreeSet<_>>().len() == choices.len())
                .then_some(Self::Choice { choices, base })
            }
            _ => None,
        }
    }

    // Steps on floats count display positions. Never snap to a guessed grid.
    // Positions are estimates for the draft and never sent to a receiver.
    pub(super) fn validate(&self, v: &Value) -> Result<Option<f64>> {
        let pos = match self {
            Self::Switch => {
                ensure!(v.is_boolean(), "use true or false");
                return Ok(None);
            }
            Self::Choice { choices, .. } => {
                let s = v.as_str().context("use the exact choice label")?;
                ensure!(choices.contains(&s), "unknown choice label");
                return Ok(None);
            }
            Self::Continuous {
                min,
                max,
                integer,
                increment,
                curve,
                ..
            } => {
                let n = v.as_f64().context("use a shared number in display units")?;
                ensure!((*min..=*max).contains(&n), "value outside declared bounds");
                ensure!(!integer || n.fract() == 0., "expected a whole number");
                if let Some(step) = increment {
                    ensure!(
                        on_step(n, *step),
                        "expected increments of {step} in display units"
                    );
                }
                match curve {
                    Curve::Power { skew } => ((n - min) / (max - min)).powf(*skew),
                    Curve::Table { x, y } => {
                        let i = y.partition_point(|p| *p < n).max(1);
                        x[i - 1] + (x[i] - x[i - 1]) * ((n - y[i - 1]) / (y[i] - y[i - 1]))
                    }
                }
            }
        };
        ensure!((0.0..=1.).contains(&pos), "invalid control curve");
        Ok(Some(pos))
    }

    pub(super) fn gate(&self, on: bool) -> Option<Value> {
        match self {
            Self::Switch => Some(json!(on)),
            Self::Choice { choices, base: 0 } if choices.len() == 2 => {
                Some(json!(choices[usize::from(on)]))
            }
            _ => None,
        }
    }
}
