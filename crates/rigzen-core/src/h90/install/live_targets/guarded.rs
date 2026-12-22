//! One reviewed numeric step and its exact return on a clean selection.
//! Feedback is excluded from every automatic exercise and save proposal.
//! No maximum feedback value is ever offered as a test point.
use super::{Effect, Row, Spec, Target, Value, comparison, matched};
use crate::h90::profile::{Exercise, Guarded, LIVE};
use serde_json::Map;

#[cfg(test)]
#[path = "guarded_tests.rs"]
mod tests;

impl Guarded {
    fn proposal(&self, start: f32) -> Option<f32> {
        if !start.is_finite() || start.is_sign_negative() || start > self.bounds[1] {
            return None;
        }
        match self.exercise {
            Exercise::Feedback => {
                // A bipolar widget is not evidence of negative support in
                // the saved draft. Stay on the nonnegative side, away from
                // high regeneration. The sole increase is one tick at zero.
                if start > self.bounds[1].min(100.) * 0.75 {
                    return None;
                }
                let ticks = if self.widget == 1 && self.resolution == 0.1 {
                    10.
                } else {
                    1.
                };
                let next = if start == 0. {
                    1. / ticks
                } else {
                    ((start * ticks).round() - 1.).max(0.) / ticks
                };
                (start == 0. || next < start).then_some(next)
            }
            Exercise::Seconds => {
                // Ask for the next lower whole second. No position scale,
                // sub-second syntax or special endpoint labels are assumed.
                let next = start.ceil() - 1.;
                (next >= 1.).then_some(next)
            }
        }
    }

    fn text_return(&self, original: f32) -> bool {
        self.widget == 31 && (self.exercise == Exercise::Seconds || original.fract() == 0.)
    }

    fn widget_matches(&self, row: &Row) -> bool {
        if row.address[1..] != [6, self.index]
            || row.name != self.label
            || row.widget != self.widget
            || row.resolution != Some(self.resolution)
            || [row.min, row.max] != self.bounds
            || !row.float
            || row.tempo
            || !row.choices.is_empty()
        {
            return false;
        }
        match self.widget {
            1 => row.position.is_none() && row.display.is_none(),
            31 if row.legacy_position && row.position.is_some() => match self.exercise {
                Exercise::Feedback => row.display.as_ref() == Some(&row.value.round().to_string()),
                Exercise::Seconds => row
                    .display
                    .as_deref()
                    .and_then(|s| s.strip_suffix(" s"))
                    .is_some_and(|s| {
                        // Some whole seconds are padded with decimal zeros.
                        // Never round a hidden digit to match a short label.
                        let expected = row.value.to_string();
                        if s == expected {
                            return true;
                        }
                        let Some(suffix) = s.strip_prefix(&expected) else {
                            return false;
                        };
                        let zeros = if expected.contains('.') {
                            suffix
                        } else {
                            let Some(v) = suffix.strip_prefix('.') else {
                                return false;
                            };
                            v
                        };
                        !zeros.is_empty() && zeros.bytes().all(|b| b == b'0')
                    }),
            },
            _ => false,
        }
    }

    fn reversible(&self, row: &Row) -> bool {
        if !self.widget_matches(row) || self.proposal(row.value).is_none() {
            return false;
        }
        // Whole displays and exact seconds return by the same numeric
        // text. A fractional feedback label loses precision. Require an
        // exact two-way start before using its recorded position instead.
        if self.widget == 1 || self.text_return(row.value) {
            return true;
        }
        super::positions::linear_start(row)
    }
}

impl Target {
    fn numeric_exercise(&self) -> Option<&'static Guarded> {
        (self.address[1] == 6)
            .then(|| LIVE.guarded_numeric(&self.algorithm, self.address[2], &self.control))?
    }

    pub(in crate::h90::install) fn guarded_numeric(&self) -> bool {
        self.numeric_exercise().is_some()
    }

    pub(in crate::h90::install) fn standalone(&self) -> bool {
        self.guarded_choice() || self.guarded_numeric()
    }

    pub(in crate::h90::install) fn matches_standalone(&self, row: &Row) -> bool {
        if let Some(rule) = self.numeric_exercise() {
            return self.address == row.address
                && rule.widget_matches(row)
                && (row.value == self.current || self.guarded_probe() == Some(row.value));
        }
        self.matches_choice(row)
    }

    pub(in crate::h90::install) fn rounded_feedback(&self, row: &Row) -> bool {
        self.address == row.address
            && self.numeric_exercise().is_some_and(|d| {
                d.exercise == Exercise::Feedback && d.widget == 31 && d.widget_matches(row)
            })
            && self.guarded_probe() == Some(row.value.round())
    }

    pub(super) fn guarded_probe(&self) -> Option<f32> {
        self.numeric_exercise()?.proposal(self.current)
    }

    pub(super) fn guarded_text_return(&self) -> bool {
        self.numeric_exercise()
            .is_some_and(|d| d.text_return(self.current))
    }
}

// A matching draft label is checked separately by the native editor. No
// linked, mapped, duplicate or implicit saved scalar can enter this path.
pub(super) fn spec<'a>(
    rule: &Guarded,
    row: &'a Row,
    controls: &[Value],
    effect: &Effect,
    payload: Option<&Map<String, Value>>,
) -> Option<Spec<'a>> {
    let checked = matched(row, controls)?;
    let key = rule.exercise_key;
    if !rule.reversible(row)
        || checked["key"] != key
        || !checked["linked"].as_object()?.is_empty()
        || controls.iter().filter(|c| c["key"] == key).count() != 1
        || effect.assignments.iter().any(|a| a.target == row.object)
        || !super::positions::same_scalar(checked, row.value)?
    {
        return None;
    }
    if let Some(fields) = payload {
        let (object, integer) = comparison::legacy_field(rule.algorithm, rule.index, key)?;
        if object != row.object || integer || !decimal(fields, row, checked, key) {
            return None;
        }
    } else {
        let mut objects = effect.objects.iter().filter(|o| o.name == row.object);
        if !comparison::native_controls::object_float(
            rule.algorithm,
            effect,
            rule.index,
            &row.object,
        ) || checked["status"] != "exact"
            || key != row.object
            || objects.next()?.properties != [(0, 1, row.value.to_bits())]
            || objects.next().is_some()
        {
            return None;
        }
    }
    let mode = if row.widget == 1 { "float" } else { "display" };
    Some((&row.name, mode, rule.unit))
}

pub(super) fn decimal(fields: &Map<String, Value>, row: &Row, checked: &Value, key: &str) -> bool {
    let prefix = format!("{key}_");
    fields
        .get(key)
        .is_some_and(|v| v.is_f64() && v == &checked["saved"])
        && !fields.contains_key(&row.object)
        && !fields.keys().any(|field| field.starts_with(&prefix))
}
