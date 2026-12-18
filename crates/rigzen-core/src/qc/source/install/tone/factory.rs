//! The operator supplies a private menu. Only a standard, single speaker
//! group anchored by this channel's target default can enter a live plan.
use super::*;
use std::borrow::Cow;
const SYNTHETIC: &str = "Simulated mic";

fn group(s: &str) -> Option<&str> {
    let (speaker, label) = s.rsplit_once('_')?;
    let (family, cab) = speaker.split_once('_')?;
    (name(s)
        && s.is_ascii()
        && !family.is_empty()
        && !cab.is_empty()
        && !cab.contains('_')
        && !label.is_empty())
    .then_some(speaker)
}

impl MicMap {
    fn menu(&self, id: u32, i: usize) -> Option<&[Mic]> {
        let list = self.0.get(&(id, i))?;
        let group_id = group(&list.first()?.key)?;
        list.iter()
            .all(|m| group(&m.key) == Some(group_id))
            .then_some(list)
    }

    pub(in crate::qc::source::install::tone) fn contains(
        &self,
        id: u32,
        i: usize,
        key: &str,
    ) -> bool {
        self.menu(id, i)
            .is_some_and(|menu| menu.iter().any(|m| m.key == key))
    }

    pub(super) fn eligible(&self, id: u32, i: usize, target: Option<&Value>) -> bool {
        self.menu(id, i).is_some()
            && target.is_none_or(|t| {
                compatible(t, i)
                    && t["controls"][i]["default"]
                        .as_str()
                        .is_some_and(|key| self.contains(id, i, key))
            })
    }
}

fn selected<'a>(d: &'a Definition, at: &str, id: u32, i: usize) -> Result<&'a str> {
    let (r, c) = grid_address(at)?;
    let m = &d.rows[r].cells[c]
        .as_ref()
        .context("missing QC cabinet")?
        .model;
    ensure!(
        m.id == id
            && models::mono_cabinet(id)
            && matches!(i, 1 | 9)
            && d.firmware.modified == models::BOOK.firmware,
        "unverified QC cabinet or firmware"
    );
    let p = m.parameters.get(i).context("missing microphone selector")?;
    ensure!(
        p.index == i && p.unit == "mic_selector" && p.expression.is_none(),
        "invalid or expression-assigned microphone selector"
    );
    let States::Shared(Value::String(key)) = &p.values else {
        anyhow::bail!("a microphone selector must be shared across scenes");
    };
    Ok(key)
}

// Only this module constructs a typed microphone operation. Generic
// settings, arbitrary strings and source replay cannot create one.
#[derive(Serialize)]
pub(in crate::qc::source::install) struct FactoryMic {
    pub(in crate::qc::source::install) from: String,
    change: Operation,
}

impl FactoryMic {
    pub(in crate::qc::source::install) fn operation(&self) -> &Operation {
        &self.change
    }
    pub(in crate::qc::source::install) fn describe(&self) -> Result<Value> {
        let Operation::Value {
            at,
            model,
            index,
            value,
            ..
        } = &self.change
        else {
            anyhow::bail!("invalid QC microphone change")
        };
        Ok(
            json!({"operation":"set_microphone","control":setting_key(*model,*index),
            "at":capabilities::owner(*at),"model_id":model,"scene":null,"from":self.from,
            "value":crate::qc::source::parameter_out(*model,*index,value.clone())?,
            "hardware_verified":false}),
        )
    }
}

impl Tone {
    pub fn has_mic_selection(&self) -> bool {
        self.microphones().next().is_some()
    }

    fn selections(review: &Value) -> impl Iterator<Item = &Value> {
        ["changes", "existing_changes"]
            .into_iter()
            .flat_map(|k| review[k].as_array().into_iter().flatten())
            .filter(|r| r["operation"] == "set_microphone")
    }

    pub fn changes_mics(review: &Value) -> bool {
        Self::selections(review).next().is_some()
    }

    pub fn require_mic_menu(&self, review: &Value) -> Result<()> {
        for row in Self::selections(review) {
            let id: u32 = serde_json::from_value(row["model_id"].clone())?;
            let i = selector(
                id,
                row["control"]
                    .as_str()
                    .context("missing microphone control")?,
            )
            .context("unknown microphone selector")?;
            for key in ["from", "value"] {
                ensure!(
                    row[key].as_str().is_some_and(|k| self.1.contains(id, i, k)),
                    "provide --mic-map with the original and desired microphone on this cabinet and channel"
                );
            }
        }
        Ok(())
    }
    pub(in crate::qc::source::install::tone) fn factory_key<'a>(
        &self,
        id: u32,
        i: usize,
        v: &'a Value,
    ) -> Option<&'a str> {
        v["key"].as_str().filter(|k| self.1.contains(id, i, k))
    }

    pub(in crate::qc::source::install::tone) fn project_mics(
        &self,
        d: &mut Definition,
    ) -> Result<()> {
        for (at, id, i, v) in self.microphones() {
            let Some(key) = self.factory_key(id, i, v) else {
                continue;
            };
            let default = selected(d, at, id, i)?;
            ensure!(
                default == SYNTHETIC || self.1.contains(id, i, default),
                "the observed default at {at} is absent from this microphone menu"
            );
            let (r, c) = grid_address(at)?;
            d.rows[r].cells[c].as_mut().unwrap().model.parameters[i].values =
                States::Shared(json!(key));
        }
        Ok(())
    }

    pub(in crate::qc::source::install::tone) fn mic_plan<'a>(
        &self,
        prior: Option<&Self>,
        defaults: &Definition,
        base: &'a Definition,
        goal: &Definition,
    ) -> Result<(Cow<'a, Definition>, Vec<Action>)> {
        let mut projected = Cow::Borrowed(base);
        let mut steps = Vec::new();
        let mut sites = BTreeSet::new();
        // The new document owns a selection. A removed override may only
        // return to the exact original insertion key on that same channel.
        for (doc, removal) in std::iter::once((self, false)).chain(prior.map(|p| (p, true))) {
            for (at, id, i, v) in doc.microphones() {
                if !sites.insert((at, i)) {
                    continue;
                }
                let Some(k) = doc.factory_key(id, i, v) else {
                    continue;
                };
                let from = selected(base, at, id, i)?;
                let to = selected(goal, at, id, i)?;
                if from == to {
                    continue;
                }
                let default = selected(defaults, at, id, i)?;
                let want = if removal { default } else { k };
                ensure!(
                    to == want
                        && (from == default || doc.1.contains(id, i, from))
                        && (default == SYNTHETIC || doc.1.contains(id, i, default)),
                    "unverified microphone transition at {at}"
                );
                let (r, c) = grid_address(at)?;
                let change = Operation::Value {
                    at: Address::Cell {
                        row: r as u8,
                        column: c as u8,
                    },
                    model: id,
                    index: i,
                    scene: None,
                    value: crate::qc::source::parameter_in(id, i, &json!(to))?,
                };
                let selection = FactoryMic {
                    from: from.to_owned(),
                    change,
                };
                steps.push(Action::FactoryMic { selection });
                projected.to_mut().rows[r].cells[c]
                    .as_mut()
                    .unwrap()
                    .model
                    .parameters[i]
                    .values = States::Shared(json!(to));
            }
        }
        Ok((projected, steps))
    }

    /// Retain only menus referenced by this revision in its private
    /// journal. Reopening it never reads a later version of a user file.
    pub fn checkpoint(&self) -> Result<Value> {
        let mut menus = BTreeMap::<u32, BTreeMap<String, &Vec<Mic>>>::new();
        for (_, id, i, _) in self.microphones() {
            if let Some(list) = self.1.0.get(&(id, i)) {
                menus
                    .entry(id)
                    .or_default()
                    .insert(setting_key(id, i), list);
            }
        }
        if menus.is_empty() {
            return Ok(serde_json::to_value(self)?);
        }
        let cabinets = menus
            .into_iter()
            .map(|(id, selectors)| {
                json!({"id":id,"model":models::model(id).unwrap().name,
            "selectors":selectors})
            })
            .collect::<Vec<_>>();
        Ok(
            json!({"definition":self,"mic_menu":{"format":"rigzen.mics","version":1,
            "firmware":models::BOOK.firmware,"cabinets":cabinets}}),
        )
    }

    pub fn from_checkpoint(bytes: &[u8]) -> Result<Self> {
        crate::check_size(bytes)?;
        let value: Value = crate::source::change_document(bytes)?;
        if value.get("mic_menu").is_none() {
            return Self::parse_stored(bytes, &MicMap::default());
        }
        let menus = MicMap::parse(&serde_json::to_vec(&value["mic_menu"])?)?;
        let tone = Self::parse_stored(&serde_json::to_vec(&value["definition"])?, &menus)?;
        ensure!(
            tone.checkpoint()? == value,
            "inconsistent microphone checkpoint"
        );
        Ok(tone)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::qc::source::install::tone::simulation::placement;
    use crate::qc::source::install::{checkpoint, sparse};
    use prost::Message;

    fn menu() -> Result<MicMap> {
        let m = json!({"format":"rigzen.mics","version":1,"firmware":models::BOOK.firmware,"cabinets":[
            {"id":12079,"model":models::model(12079).unwrap().name,"selectors":{
                "IR SELECTOR [1]":[{"key":"Series_Example_A","label":"A"},{"key":"Series_Example_B","label":"B"},{"key":"Series_Example_C","label":"C"}],
                "IR SELECTOR [9]":[{"key":"Series_Example_B","label":"B"},{"key":"Series_Example_A","label":"A"}]}}]});
        MicMap::parse(&serde_json::to_vec(&m)?)
    }
    fn cab(t: &mut Definition) -> &mut Model {
        &mut t.rows[0].cells[1].as_mut().unwrap().model
    }
    fn fixture() -> Result<(Tone, Tone, Definition)> {
        let t = Tone::parse_with_mics(
            br#"format: rigzen.tone
version: 1
name: Test
blocks:
  R1C2: {id: 12079, controls: {"IR SELECTOR [1]": {label: A}}}
"#,
            &menu()?,
        )?;
        let other = t.revise("R1C2", "IR SELECTOR [1]", None, json!({"label":"B"}))?;
        let mut d = placement(&t)?;
        cab(&mut d).parameters[1].values = States::Shared(json!("Series_Example_A"));
        cab(&mut d).parameters[9].values = States::Shared(json!("Series_Example_B"));
        Ok((t, other, d))
    }

    #[test]
    fn one_bound_factory_key_survives_the_wire_and_all_other_grid_bytes_are_checked() -> Result<()>
    {
        let (t, b, d) = fixture()?;
        t.require_device_controls()?;
        let initial = t.diff(None, &d, &d)?;
        assert!(initial.steps.is_empty());
        assert_eq!(initial.report["can_apply"], true);
        let change = b.diff(Some(&t), &d, &d)?;
        b.require_mic_menu(&change.report)?;
        assert_eq!(change.steps.len(), 1);
        assert_eq!(change.report["changes"][0]["from"], "Series_Example_A");
        assert_eq!(change.report["changes"][0]["value"], "Series_Example_B");
        let a = &change.steps[0];
        let Action::FactoryMic { selection } = a else {
            panic!("wrong action")
        };
        assert!(sparse::one(1, selection.operation()).is_err());
        let (_, bytes) = a.request(35, 'A')?;
        assert!(bytes.windows(16).any(|x| x == b"Series_Example_B"));
        assert!(a.request(36, 'B').is_err());
        let mut raw = preset::Preset::decode(d.encode()?.as_slice())?;
        assert!(checkpoint::apply(&mut raw, selection.operation())?);
        a.compare(&d.encode()?, &raw.encode_to_vec(), &change.goal)?;
        let changed = Definition::read(&raw.encode_to_vec())?;
        assert_eq!(changed.encode()?, change.goal.encode()?);
        assert!(b.diff(Some(&b), &d, &changed)?.steps.is_empty());
        let mut wrong = changed.clone();
        cab(&mut wrong).parameters[9].values = States::Shared(json!("Series_Example_A"));
        assert!(
            a.compare(&d.encode()?, &wrong.encode()?, &change.goal)
                .is_err()
        );
        let reverse = t.diff(Some(&b), &d, &changed)?;
        assert_eq!(reverse.steps.len(), 1);
        assert_eq!(reverse.goal.encode()?, d.encode()?);
        let empty = Tone::parse(
            br#"{"format":"rigzen.tone","version":1,"name":"Test","blocks":{"R1C2":{"id":12079}}}"#,
        )?;
        let restore = empty.diff(Some(&b), &d, &changed)?;
        assert_eq!(restore.steps.len(), 1);
        assert_eq!(restore.goal.encode()?, d.encode()?);
        assert!(empty.require_mic_menu(&restore.report).is_err());
        Ok(())
    }

    #[test]
    fn manual_changes_assignments_and_foreign_speakers_cannot_be_overwritten() -> Result<()> {
        let (t, b, d) = fixture()?;
        let mut manual = d.clone();
        cab(&mut manual).parameters[1].values = States::Shared(json!("Series_Example_C"));
        let conflict = b.diff(Some(&t), &d, &manual)?;
        assert_eq!(conflict.report["can_apply"], false);
        assert!(conflict.steps.is_empty());
        let hold = t.diff(Some(&t), &d, &manual)?;
        assert!(hold.steps.is_empty());
        assert_eq!(hold.goal.encode()?, manual.encode()?);
        assert!(hold.save_ready().is_err());
        let omit = Tone::parse(
            br#"{"format":"rigzen.tone","version":1,"name":"Test","blocks":{"R1C2":{"id":12079,"bypass":true}}}"#,
        )?;
        let removed = omit.diff(Some(&t), &d, &manual)?;
        assert_eq!(removed.report["can_apply"], false);
        assert_eq!(
            removed.report["conflicts"][0]["working"],
            "Series_Example_C"
        );
        assert!(removed.steps.is_empty());
        let adopt = t.revise("R1C2", "IR SELECTOR [1]", None, json!({"label":"C"}))?;
        adopt.diff(Some(&t), &d, &manual)?.save_ready()?;
        assert!(
            t.revise("R1C2", "IR SELECTOR [1]", Some('B'), json!({"label":"B"}))
                .is_err()
        );
        cab(&mut manual).parameters[1].values = States::Shared(json!("Series_Other_C"));
        assert!(b.diff(Some(&t), &d, &manual).is_err());
        assert!(t.resolve(&manual).is_err());
        let meta = |key: &str| {
            json!({"status":"checked_declarations","controls":[null,
            {"index":1,"type":"string","status":"reviewed","default":key}]})
        };
        assert_eq!(
            menu()?.discovery(12079, 1, Some(&meta("Series_Example_A")))["scope"],
            "shared"
        );
        assert_eq!(
            menu()?.discovery(12079, 1, Some(&meta("Series_Other_A")))["scope"],
            "dependency_only"
        );
        Ok(())
    }

    #[test]
    fn selected_keys_and_menu_scope_survive_a_private_checkpoint() -> Result<()> {
        let (a, b, _) = fixture()?;
        let private = serde_json::to_vec(&a.checkpoint()?)?;
        let stored = Tone::from_checkpoint(&private)?;
        assert_eq!(stored.id()?, a.id()?);
        assert!(Tone::parse(&private).is_err());
        assert!(!a.yaml()?.contains("Series_Example_C"));
        assert!(a.yaml()?.contains("Series_Example_A"));
        let mut sim = Simulation::default();
        sim.apply(&a, None)?;
        let mut next = Simulation::restore(&sim.snapshot()?)?;
        let revised = next.apply(&b, None)?;
        assert_eq!(revised["request_count"], 1);
        assert_eq!(next.apply(&b, None)?["request_count"], 0);
        let verified = next.snapshot()?;
        let mut renamed = b.checkpoint()?;
        renamed["mic_menu"]["cabinets"][0]["selectors"]["IR SELECTOR [1]"][1]["label"] =
            "Another".into();
        let same = Tone::from_checkpoint(&serde_json::to_vec(&renamed)?)?;
        assert_eq!(next.apply(&same, None)?["request_count"], 0);
        assert_eq!(next.snapshot()?, verified);
        next.save(&b)?;
        let mut damaged = a.checkpoint()?;
        damaged["mic_menu"]["cabinets"][0]["selectors"]["IR SELECTOR [1]"][0]["key"] =
            "Other_Group_D".into();
        assert!(Tone::from_checkpoint(&serde_json::to_vec(&damaged)?).is_err());
        Ok(())
    }
}
