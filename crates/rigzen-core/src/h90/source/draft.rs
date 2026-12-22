//! Offline H90 arrangements. The separate document signature cannot enter
//! the working editor or ordinary installer. Promotion always goes through
//! the standalone parser. A separate opt-in trial has its own narrow gates.
use super::*;
use crate::{h90::install::WorkingObservation, source::Adjustment};

pub(super) const FORMAT: &str = "rigzen.h90.draft";

pub(super) fn discovery(query: Option<&str>) -> Value {
    json!({"format":FORMAT,"version":1,"cli":"tone h90-draft","tool":"h90_draft",
        "routing":["series","parallel"],"sides":["A","B"],"omit_b_for_thru":true,
        "layout_changes":{"at":"layout","controls":["A","B","routing"],
            "replace_side":"whole side object, or Thru for B"},
        "display":display::discovery(query),
        "catalog_only":"Other names require a capture and accept effect settings only",
        "reviewed":"requires an independently valid rigzen.h90 program",
        "series_creation_trials":BOOK.series_creation_trials,
        "example_yaml":"format: rigzen.h90.draft\nversion: 1\nname: Pair\nrouting: parallel\na: {algorithm: Room, controls: {Mix: 24}}\nb: {algorithm: Spring}\n",
        "device_write_allowed":false})
}

pub(super) fn directory(observation: Option<&WorkingObservation>) -> Result<BTreeSet<&str>> {
    match observation {
        Some(obs) => obs.draft_algorithms(),
        None => Ok(BOOK.algorithms.iter().map(|m| m.name).collect()),
    }
}

impl Tone {
    pub(in crate::h90) fn trial_candidate(bytes: &[u8]) -> Result<(Definition, String)> {
        let mut doc: Self = crate::source::change_document(bytes)?;
        doc.validate_draft(&directory(None)?)?;
        let route = doc.routing.as_deref();
        ensure!(
            route == Some("series"),
            "H90 creation trials require series routing"
        );
        let a = doc.a.normalize('A', Mode::Program, false, None)?;
        let b = doc
            .b
            .as_mut()
            .map(|bank| bank.normalize('B', Mode::Program, false, None))
            .transpose()?;
        ensure!(
            BOOK.series_trial([a.code, b.map_or(BOOK.thru.code, |m| m.code)])
                .is_some(),
            "unsupported H90 creation trial pair"
        );
        let definition = doc.definition()?;
        definition.verify_composition()?;
        let yaml = serde_saphyr::to_string(&doc)?;
        let again: Self = crate::source::change_document(yaml.as_bytes())?;
        ensure!(doc == again, "H90 creation trial YAML changed");
        Ok((definition, yaml))
    }

    pub(super) fn replace_layout(&mut self, edit: &Adjustment, edits: &[Adjustment]) -> Result<()> {
        match edit.control.as_str() {
            "routing" => {
                self.routing = Some(
                    edit.value
                        .as_str()
                        .context("expected a routing name")?
                        .to_owned(),
                )
            }
            side @ ("A" | "B") => {
                let prefix = if side == "A" { "a." } else { "b." };
                ensure!(
                    !edits
                        .iter()
                        .any(|e| e.at == side || e.at.starts_with(prefix)),
                    "replace the whole side or edit its settings separately"
                );
                if side == "A" {
                    self.a = serde_json::from_value(edit.value.clone())
                        .context("replace A with a side object")?;
                } else if edit.value == BOOK.thru.name {
                    self.b = None;
                } else {
                    self.b = Some(
                        serde_json::from_value(edit.value.clone())
                            .context("replace B with a side object or Thru")?,
                    );
                }
            }
            _ => bail!("layout changes require A, B or routing"),
        }
        Ok(())
    }

    fn validate_draft(&mut self, names: &BTreeSet<&str>) -> Result<()> {
        for (side, bank) in ['A', 'B']
            .into_iter()
            .zip(std::iter::once(&self.a).chain(&self.b))
        {
            ensure!(
                bank.reference.is_none(),
                "native references require an H90 library draft"
            );
            properties(false, &bank.settings)?;
            if BOOK.named(&bank.algorithm).is_none() {
                display::validate(side, bank)?;
            }
        }
        self.validate_arrangement(names)
    }

    // Ordinary drafts validate against the display guide above. Native
    // drafts check every override against the selected library example,
    // including exact menu labels and assignments absent from that guide.
    pub(super) fn validate_arrangement(&mut self, names: &BTreeSet<&str>) -> Result<()> {
        ensure!(
            self.format == FORMAT && self.version == 1 && self.mode == Mode::Program,
            "expected rigzen.h90.draft version 1"
        );
        self.validate_name()?;
        ensure!(self.name.is_some(), "H90 draft needs a name");
        let route = self.routing.get_or_insert_with(|| "series".into());
        ensure!(
            matches!(route.as_str(), "parallel" | "series"),
            "expected series or parallel"
        );
        properties(true, &self.program)?;
        for (side, bank) in [('A', Some(&mut self.a)), ('B', self.b.as_mut())] {
            let Some(bank) = bank else { continue };
            ensure!(
                bank.algorithm != BOOK.thru.name && names.contains(bank.algorithm.as_str()),
                "unknown H90 algorithm on {side}. Supply the captured catalog for additional effects and omit B for Thru"
            );
            if BOOK.named(&bank.algorithm).is_some() {
                // The alternate pinned Rotary schema has Mod Sense in
                // place of the standalone model's Mod Rate. Only its
                // fully matched native layout can authorize that override.
                let sense = (side == 'A' && bank.algorithm == "Rotary" && bank.reference.is_some())
                    .then(|| bank.controls.remove("Mod Sense"))
                    .flatten();
                bank.normalize(side, Mode::Program, true, None)?;
                if let Some(value) = sense {
                    bank.controls.insert("Mod Sense".into(), value);
                }
            }
        }
        Ok(())
    }
}

/// A caller can request a reviewed standalone YAML document only after
/// passing all of Tone::parse, including its independent native round trip.
pub fn draft(
    bytes: &[u8],
    observation: Option<&WorkingObservation>,
    changes: Option<&[Adjustment]>,
    reviewed: bool,
) -> Result<Value> {
    let mut names = directory(observation)?;
    if observation.is_none() {
        names.extend(display::DISPLAY.keys().map(String::as_str));
    }
    check(bytes, &names, changes, reviewed)
}

pub(super) fn check(
    bytes: &[u8],
    names: &BTreeSet<&str>,
    changes: Option<&[Adjustment]>,
    reviewed: bool,
) -> Result<Value> {
    let mut doc: Tone = crate::source::change_document(bytes)?;
    doc.validate_draft(names)?;
    let mut changed = false;
    if let Some(changes) = changes {
        let mut revised = doc.apply_edits(changes)?;
        revised.validate_draft(names)?;
        changed = doc != revised;
        doc = revised;
    }
    let yaml = serde_saphyr::to_string(&doc)?;
    let mut reread: Tone = crate::source::change_document(yaml.as_bytes())?;
    reread.validate_draft(names)?;
    ensure!(doc == reread, "H90 draft YAML changed during round trip");
    let mut proposal = doc.clone();
    proposal.format = super::FORMAT.into();
    let candidate = Tone::parse(&serde_json::to_vec(&proposal)?);
    // Known per-side encoder profiles may make a complete offline file
    // even when this exact pair and route have no reviewed live path.
    let mut roundtrip = candidate.is_ok();
    if !roundtrip
        && proposal
            .a
            .normalize('A', Mode::Program, false, None)
            .is_ok()
        && proposal
            .b
            .as_mut()
            .is_none_or(|bank| bank.normalize('B', Mode::Program, false, None).is_ok())
    {
        proposal.definition()?.verify_composition()?;
        roundtrip = true;
    }
    let mut report = json!({"format":"rigzen.h90.draft.check","version":1,
        "definition":doc,"yaml":yaml,"valid":true,"changed":changed,"eligible_for_review":candidate.is_ok(),
        "native_roundtrip_verified":roundtrip,"device_access":false,
        "device_write_allowed":false,"hardware_verified":false,"saved":false});
    if reviewed {
        let tone = candidate.context("H90 draft cannot become a standalone program")?;
        report["reviewed_yaml"] = tone.yaml()?.into();
        report["reviewed"] = tone.check()?;
    } else if let Err(reason) = candidate {
        report["review_blocker"] = reason.to_string().into();
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn added_catalog_effects_are_settings_only_and_cannot_be_promoted() -> Result<()> {
        let names = BTreeSet::from(["Synthetic Echo", "Room", "Spring"]);
        let mut doc = json!({"format":FORMAT,"version":1,"name":"Pair","routing":"parallel",
            "a":{"algorithm":"Synthetic Echo","settings":{"input_gain_db":-3.0}},
            "b":{"algorithm":"Room","controls":{"mmix":20}}});
        let bytes = serde_json::to_vec(&doc)?;
        assert!(draft(&bytes, None, None, false).is_err());
        let report = check(&bytes, &names, None, false)?;
        assert_eq!(report["definition"]["b"]["controls"]["Mix"], 20.);
        assert_eq!(report["eligible_for_review"], false);
        assert!(Tone::parse(report["yaml"].as_str().unwrap().as_bytes()).is_err());
        assert!(check(&bytes, &names, None, true).is_err());
        for (key, value) in [
            ("controls", json!({"Mix":20})),
            ("assignments", json!({"Mix":{"midi_cc":20,"range":[0,1]}})),
            ("settings", json!({"input_gain_db":99})),
        ] {
            doc["a"][key] = value;
            assert!(check(&serde_json::to_vec(&doc)?, &names, None, false).is_err());
            doc["a"].as_object_mut().unwrap().remove(key);
        }
        Ok(())
    }

    #[test]
    fn draft_revisions_use_authoring_domains_and_require_explicit_review() -> Result<()> {
        let example = discovery(None);
        let doc = example["example_yaml"].as_str().unwrap().as_bytes();
        let edits = |value: Value| Adjustment::parse_list(&serde_json::to_vec(&value)?);
        let changes = edits(json!([
            {"at":"layout","control":"B","value":"Thru"},
            {"at":"layout","control":"routing","value":"series"},
            {"at":"A","control":"mmix","value":40},
            {"at":"a.assignments","control":"Decay","value":{"hot_switch":2,"end":0.75}}
        ]))?;
        let checked = draft(doc, None, Some(&changes), false)?;
        assert_eq!(checked["eligible_for_review"], true);
        assert!(checked.get("reviewed_yaml").is_none());
        let reviewed = draft(doc, None, Some(&changes), true)?;
        let accepted = Tone::parse(reviewed["reviewed_yaml"].as_str().unwrap().as_bytes())?;
        assert!(accepted.b.is_none());
        assert_eq!(accepted.check()?["definition"]["a"]["controls"]["Mix"], 40.);
        for invalid in [
            json!([{"at":"layout","control":"B","value":"Thru"},{"at":"B","control":"Mix","value":20}]),
            json!([{"at":"layout","control":"routing","value":"unknown"}]),
            json!([{"at":"a.assignments","control":"Mix","value":{"midi_cc":99,"range":[0,1]}}]),
            json!([{"at":"A","control":"Mix","value":101}]),
            json!([{"at":"A","control":"Mix","value":21},{"at":"A","control":"mmix","value":20}]),
        ] {
            assert!(draft(doc, None, Some(&edits(invalid)?), false).is_err());
        }
        Ok(())
    }
}
