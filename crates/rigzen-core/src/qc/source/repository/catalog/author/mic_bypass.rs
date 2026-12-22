//! The two model parameters called "bypass" on reviewed factory cabinets
//! switch individual microphones. They are separate from block bypass.
//! Keep the generic domain parser and prior extended trial plans unchanged.
use super::{super::super::Parameter, verification::Probe, *};

pub(super) const KEYS: [&str; 2] = ["MIC BYPASS [0]", "MIC BYPASS [8]"];

pub(super) fn declared(p: &Parameter) -> bool {
    p.name == "bypass"
        && p.kind == "switch"
        && p.replace.is_none()
        && p.default.as_deref() == Some("0")
        && p.fields.len() == 4
        && [("min", "0"), ("max", "1"), ("steps", "2"), ("units", "")]
            .iter()
            .all(|&(k, v)| p.fields.get(k).is_some_and(|s| s == v))
}

impl Catalog {
    pub(in crate::qc) fn mic_bypass_trial(&self, id: u32) -> Result<Trial> {
        let model = models::model(id)
            .filter(|m| m.tone_mic_menu)
            .context("choose a reviewed two-mic QC cabinet")?;
        let mut trial = self.trial(id)?;
        let params = self.0.definitions.layout(id, &mut vec![])?;
        ensure!(
            model.name == trial.name
                && !trial.plugin
                && models::fields(id).is_some_and(|f| f.len() == params.len() && f.len() == 21),
            "unexpected QC cabinet layout"
        );
        trial.probes.clear();
        trial.bypass_test = false;
        for (index, key) in [0, 8].into_iter().zip(KEYS) {
            ensure!(
                models::control(id, index).is_some_and(|c| c.name == "MIC BYPASS"
                    && c.build
                    && c.switch_edit(false)
                    && c.condition.is_none())
                    && crate::qc::source::author::setting_key(id, index) == key
                    && params.get(index).is_some_and(|p| declared(p)),
                "unsupported QC cabinet microphone bypass"
            );
            let mut p = Probe::choice(
                index,
                key.into(),
                vec![json!(false), json!(true)],
                None,
                0.,
                0,
            )
            .context("invalid QC mic switch")?;
            // Both mics must be active on a fresh insertion. Fail before
            // touching the first if either switch has a different value.
            p.measured_start = Some(0.);
            trial.probes.push(p);
        }
        Ok(trial)
    }
}
