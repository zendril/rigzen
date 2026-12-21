//! A draft can describe a group of settings without granting permission to
//! send any member. The scalar trial planner still requires a single gate.
use super::*;
use crate::qc::source::repository::Parameter;

#[cfg(test)]
mod tests;
mod trial;

#[derive(Serialize)]
pub(super) struct Choice {
    pub(super) control: String,
    pub(super) values: Vec<String>,
}

impl Choice {
    pub(super) fn check(
        &self,
        at: &str,
        key: &str,
        controls: &BTreeMap<String, Value>,
    ) -> Result<()> {
        ensure!(
            controls
                .get(&self.control)
                .and_then(Value::as_str)
                .is_some_and(|v| self.values.iter().any(|allowed| allowed == v)),
            "{at}.{key} requires an explicit {} choice from {}",
            self.control,
            json!(self.values)
        );
        Ok(())
    }
}

enum Gates {
    Switches(Vec<Requirement>),
    Named(Choice),
}

fn gates(
    id: u32,
    p: &Parameter,
    params: &[&Parameter],
    controls: &BTreeMap<usize, Field<'_>>,
) -> Option<Gates> {
    let steps = p.fields.get("toggleStep");
    // A positive step list belongs to one unconditional, zero-based menu.
    // Leave inverse and nested conditions unresolved.
    if steps.is_some() && (p.fields.contains_key("toggleOff") || !p.fields.contains_key("toggleOn"))
    {
        return None;
    }
    let mut seen = BTreeSet::new();
    let mut result = vec![];
    for (attr, on) in [("toggleOn", true), ("toggleOff", false)] {
        let Some(list) = p.fields.get(attr) else {
            continue;
        };
        for token in list.split(',') {
            let j = token.parse::<usize>().ok()?;
            let gate = controls.get(&j)?;
            if token != j.to_string()
                || !seen.insert(j)
                || seen.len() > 2
                || gate.draft_only.is_some()
                || Catalog::coupled_settings(id, j).is_some()
                || ["toggleOn", "toggleOff", "toggleStep"]
                    .iter()
                    .any(|&k| params[j].fields.contains_key(k))
            {
                return None;
            }
            if let Some(steps) = steps {
                let Domain::Choice { base: 0, choices } = &gate.domain else {
                    return None;
                };
                if list.contains(',') || choices.len() < 3 {
                    return None;
                }
                let mut values = vec![];
                let mut previous = None;
                for step in steps.split(',') {
                    let i = step.parse::<usize>().ok()?;
                    if step != i.to_string() || previous.is_some_and(|n| n >= i) {
                        return None;
                    }
                    values.push(choices.get(i)?.to_string());
                    previous = Some(i);
                }
                return Some(Gates::Named(Choice {
                    control: gate.key.clone(),
                    values,
                }));
            }
            if params[j].kind != "switch" {
                return None;
            }
            result.push(Requirement {
                control: gate.key.clone(),
                value: gate.domain.gate(on)?,
            });
        }
    }
    Some(Gates::Switches(result))
}

// Resolve against the original set. A hidden, ambiguous or itself gated
// switch must never become an unconditional prerequisite by elimination.
pub(super) fn resolve_switches(
    id: u32,
    params: &[&Parameter],
    controls: &mut BTreeMap<usize, Field<'_>>,
) {
    let mut resolved = controls
        .keys()
        .filter_map(|&i| Some((i, gates(id, params[i], params, controls)?)))
        .collect::<BTreeMap<_, _>>();
    controls.retain(|i, field| {
        match resolved.remove(i) {
            None => return false,
            Some(Gates::Named(c)) => {
                field.draft_only = Some("named_mode");
                if c.values.len() == 1 {
                    field.requires = Some(Requirement {
                        control: c.control,
                        value: json!(c.values[0]),
                    });
                } else {
                    field.requires_one_of = Some(c);
                }
            }
            Some(Gates::Switches(requirements)) if requirements.len() > 1 => {
                field.draft_only = Some("multiple_switches");
                field.requires_all = requirements;
            }
            Some(Gates::Switches(mut requirements)) => field.requires = requirements.pop(),
        }
        true
    });
}

// Looper X has hidden action buttons and an independent physical route.
// Admit only configuration menus by exact address, kind and name. MIDI
// clock start can trigger recording, so it is also outside the draft.
pub(super) fn domain(category: u32, i: usize, p: &Parameter) -> Option<Domain<'_>> {
    if category != 27 {
        return Domain::draft_control(p);
    }
    let count = match (i, p.name.as_str(), p.kind.as_str()) {
        (8, "PLAYBACK LEVEL", "float")
        | (9, "OVERDUB LEVEL", "float")
        | (10, "HIGH PASS", "float")
        | (11, "LOW PASS", "float")
        | (12, "THRESHOLD", "float") => return Domain::parse(p),
        (13, "RECORD MODE", "switch")
        | (14, "OVERDUB MODE", "switch")
        | (15, "DUPLICATE MODE", "switch")
        | (16, "PUNCH MODE", "switch")
        | (21, "METRONOME MUTE", "toggleButton") => 2,
        (18, "QUANTIZE", "rotarySwitch") => 10,
        (20, "PRE ROLL", "rotarySwitch") => 4,
        (22, "REC. LENGTH", "rotarySwitch") => 33,
        _ => return None,
    };
    if ["linkedSceneMode", "toggleOn", "toggleOff"]
        .iter()
        .any(|&k| p.fields.contains_key(k))
    {
        return None;
    }
    let menu = Domain::draft_menu(p)?;
    matches!(&menu, Domain::Choice { base: 0, choices } if choices.len() == count).then_some(menu)
}

// These are the two independent observations from an inserted Multivoicer
// on CorOS 4.1.0. They establish neither the inverse nor the effect of
// selecting a different chord, MIDI channel or combination of selectors.
const VOICING: usize = 49;
const MIDI: usize = 50;
const BIG_UNISON: &str = "Other¤Big Unison (8-8-R-8-8)";

pub(super) fn member(id: u32, i: usize) -> bool {
    [VOICING, MIDI].into_iter().any(|selector| {
        Catalog::coupled_settings(id, selector).is_some_and(|indices| indices.contains(&i))
    })
}

#[derive(Serialize)]
pub(super) struct Group<'a> {
    pub(super) selector: &'a str,
    #[serde(skip)]
    pub(super) reversal: Option<usize>,
    insertion: BTreeMap<&'a str, &'a str>,
    observed: BTreeMap<&'a str, &'a str>,
}

impl Group<'_> {
    pub(super) fn member(&self, key: &str) -> bool {
        self.selector != key && self.observed.contains_key(key)
    }

    // Existing selector-only draft definitions retain their exact identity.
    // Only a complete, explicit group asserts the four collateral settings.
    pub(super) fn check(
        &self,
        at: &str,
        controls: &BTreeMap<String, Value>,
        row: &mut Value,
    ) -> Result<()> {
        let explicit = controls.keys().any(|key| self.member(key));
        if explicit {
            for (key, expected) in &self.observed {
                ensure!(
                    controls.get(*key).and_then(Value::as_str) == Some(expected),
                    "{at}.{} needs the complete observed group, including {key} = {expected:?}. Use one adjustment for all five settings or omit the four voice fields",
                    self.selector
                );
            }
            let other = if self.selector == "VOICING" {
                "MIDI CH"
            } else {
                "VOICING"
            };
            ensure!(
                controls.get(other).is_none_or(|v| v == "Off"),
                "{at}.{} was observed with {other} off. Omit {other} or set it to \"Off\"",
                self.selector
            );
        }
        if let Some(value) = controls.get(self.selector) {
            let restore = value == "Off" && self.reversal.is_some();
            row["coupled_settings"][self.selector] = json!({
                "scope": if explicit { "observed_group" } else if restore { "restore_group" } else { "selector_only" },
                "affected_keys": self.observed.keys().filter(|k| self.member(k)).collect::<Vec<_>>(),
                "working_edit_blocked":(!explicit && !restore) || self.reversal.is_none(),
                "reversal_verified":self.reversal.is_some()
            });
        }
        Ok(())
    }
}

// Bind labels only when the two menus and all four destinations still match
// the observed layout. In particular, toggleOff 32 names a continuous knob
// in this release. It cannot serve as an independent binary gate.
pub(super) fn groups<'a>(
    id: u32,
    category: u32,
    params: &[&'a Parameter],
    controls: &BTreeMap<usize, Field<'_>>,
) -> Vec<Group<'a>> {
    if (id, category, params.len()) != (18012, 18, 56) {
        return vec![];
    }
    [VOICING, MIDI]
        .into_iter()
        .filter_map(|index| {
            let (name, count, initial, target, label) = if index == VOICING {
                ("VOICING", 27, 26, 25, BIG_UNISON)
            } else {
                ("MIDI CH", 18, 0, 1, "1")
            };
            let gate = controls.get(&index)?;
            let Domain::Choice { choices, base: 0 } = &gate.domain else {
                return None;
            };
            if gate.key != name
                || params[index].kind != "comboBox"
                || gate.requires.is_some()
                || gate.draft_only.is_some()
                || choices.len() != count
                || choices[initial] != "Off"
                || choices[target] != label
                || params[index].default.as_ref()? != &initial.to_string()
            {
                return None;
            }
            let mut insertion = BTreeMap::from([(name, "Off")]);
            let mut observed = BTreeMap::from([(name, label)]);
            for (voice, &i) in Catalog::coupled_settings(id, index)?.iter().enumerate() {
                let p = params[i];
                if p.fields.get("toggleOff")? != "32"
                    || p.fields.contains_key("toggleOn")
                    || params.iter().filter(|q| q.name == p.name).count() != 1
                {
                    return None;
                }
                let Domain::Choice { choices, base } = Domain::draft_menu(p)? else {
                    return None;
                };
                let (from, to) = if index == VOICING {
                    let link = 40 + voice;
                    if p.kind != "rotarySwitch"
                        || p.name != format!("V{} INTERVAL", voice + 1)
                        || base != -14
                        || choices.len() != 29
                        || p.fields.get("linkedSceneMode")? != &link.to_string()
                        || params[link].fields.get("linkedSceneMode")? != &i.to_string()
                        || params[link].name != format!("V{} SEMITONES", voice + 1)
                    {
                        return None;
                    }
                    let from = [18, 16, 18, 21][voice];
                    let to = [21, 0, 7, 28][voice];
                    if choices[from] != ["+5th", "+3rd", "+5th", "+8th"][voice]
                        || choices[to] != ["+8th", "-15th", "-8th", "+15th"][voice]
                    {
                        return None;
                    }
                    (from, to)
                } else {
                    if p.kind != "switch"
                        || p.name != format!("V{} ACTIVE", voice + 1)
                        || base != 0
                        || choices != ["No", "Yes"]
                        || p.fields.contains_key("linkedSceneMode")
                    {
                        return None;
                    }
                    (1, 0)
                };
                if p.default.as_ref()? != &(from as i32 + base).to_string() {
                    return None;
                }
                insertion.insert(&p.name, choices[from]);
                observed.insert(&p.name, choices[to]);
            }
            Some(Group {
                selector: name,
                reversal: None,
                insertion,
                observed,
            })
        })
        .collect()
}

impl Catalog {
    pub(super) fn unsupported_control(&self, id: u32, key: &str) -> &'static str {
        if let Ok(spec) = self.classify(id) {
            if spec.coupled.iter().any(|g| g.observed.contains_key(key)) {
                return "Use the exact five-setting Multivoicer group and provide matching isolated activation and reversal trials";
            }
            if let Some(field) = spec.fields.iter().flatten().find(|f| f.key == key) {
                if eq::band_gain(id, field.index) {
                    return "Use matching shared adjustment and reversal evidence from --unverified for this EQ band";
                }
                if field.draft_only.is_some() {
                    return match field.draft_only {
                        Some("looper_configuration") => {
                            "Use matching evidence from a completed --looper-menu trial for this exact Looper X key"
                        }
                        Some("named_mode") => {
                            "This setting and its named prerequisite are draft-only until the full sequence is verified"
                        }
                        _ => {
                            "This control requires multiple switches. Keep the group offline until the full sequence is verified"
                        }
                    };
                }
            }
        }
        "Use a shared numeric key or an edit verified with --extended from tone models"
    }

    pub(in crate::qc::source::repository::catalog) fn describe_coupled(
        &self,
        row: &mut Value,
        id: u32,
        detail: bool,
    ) {
        if !detail || !matches!(id, 18012 | 27000) {
            return;
        }
        let Ok(spec) = self.classify(id) else { return };
        if !spec.coupled.is_empty() {
            row["coupled_settings"] = json!({
                "groups":spec.coupled, "source":"separate_unsaved_insertion_trials",
                "authoring":"Use the complete observed group with matching activation and reversal trials. Return to Off before switching groups. A selector alone is draft intent.",
                "device_write_allowed":false
            });
            for (selector, trial) in &self.7 {
                row["coupled_settings"]["isolated_trials"][selector] = json!({
                    "change_verified":true, "off_restored_group":trial.off_restored,
                    "direct_restoration_verified":trial.direct_restored,
                    "working_group":self.multivoicer_restore_writes(selector).is_some(),
                    "restoration_requests":self.multivoicer_restore_writes(selector),
                    "clean_blank_return":true, "saved_preset_writes":0
                });
            }
        }
        if spec.category == 27 && id == 27000 {
            let verified: Vec<_> = spec
                .fields
                .iter()
                .flatten()
                .filter(|f| self.looper_menu_verified(&f.key))
                .map(|f| &f.key)
                .collect();
            row["looper"] = json!({
                "draft_menus":spec.fields.iter().flatten()
                    .filter(|f| matches!(f.domain, Domain::Choice { .. }))
                    .map(|f| &f.key).collect::<Vec<_>>(),
                "trial_menus":self.looper_trial().map(|t| t.probes.into_iter().map(|p| p.key).collect::<Vec<_>>()).unwrap_or_default(),
                "transport":false, "clock_start":false, "routing":false,
                "connected_menus":!verified.is_empty(), "connected_menu_keys":verified
            });
        }
    }
}
