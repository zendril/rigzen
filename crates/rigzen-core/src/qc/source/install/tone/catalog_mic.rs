//! Resolve a private menu or an exact pair of declared channel defaults
//! against a specific cabinet. These menus can drive an isolated trial. Only
//! completed device evidence makes choices available to catalog sessions.
use super::*;
use crate::qc::{Catalog as ModelCatalog, preset::ParamValue, wire::catalog_compare};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(in crate::qc) struct Menu {
    pub model: u32,
    pub index: usize,
    pub default_key: String,
    pub choices: BTreeMap<String, String>,
    // Operator maps cannot assert a generated layout. Only the declaration
    // resolver below can create a pair for the exchange trial.
    #[serde(skip_serializing_if = "Option::is_none", skip_deserializing)]
    exchange_parameters: Option<usize>,
}

pub(in crate::qc) fn menus(
    catalog: &ModelCatalog,
    id: u32,
    raw: &[u8],
) -> Result<BTreeMap<usize, Menu>> {
    ensure!(
        models::factory_cabinet(id),
        "expected a reviewed QC factory cabinet"
    );
    let map = MicMap::parse(raw)?;
    let details = catalog.query(Some(id), None, None)?;
    let target = &details["model"];
    let mut channels = BTreeMap::new();
    for index in [1, 9] {
        ensure!(
            map.eligible(id, index, Some(target)),
            "expected both QC microphone menus for the exact cabinet, speaker group and catalog defaults"
        );
        let default_key = target["controls"][index]["default"]
            .as_str()
            .context("missing microphone default")?
            .to_owned();
        let entries = map
            .0
            .get(&(id, index))
            .context("missing QC microphone menu")?;
        ensure!(
            (2..=64).contains(&entries.len()),
            "provide the default and at least one alternate per microphone, at most 64 per channel"
        );
        let menu = Menu {
            model: id,
            index,
            default_key,
            exchange_parameters: None,
            choices: entries
                .iter()
                .map(|m| (m.key.clone(), m.label.clone()))
                .collect(),
        };
        // Check both directions before the first selection, including
        // transitions from an unusually long factory default.
        for key in menu.choices.keys().filter(|k| **k != menu.default_key) {
            menu.packet(u64::MAX, 2, 0, &menu.default_key, key)?;
            menu.packet(u64::MAX, 2, 0, key, &menu.default_key)?;
        }
        channels.insert(index, menu);
    }
    Ok(channels)
}

pub(in crate::qc) fn key(index: usize) -> String {
    format!("IR SELECTOR [{index}]")
}

pub(in crate::qc) fn selector(id: u32, name: &str) -> Option<usize> {
    if models::model(id).is_some() {
        mics::selector(id, name)
    } else if matches!(id / 1000, 12 | 32) {
        [1, 9].into_iter().find(|&i| name == key(i))
    } else {
        None
    }
}

pub(in crate::qc) fn exchange(
    model: u32,
    parameters: usize,
    defaults: [&str; 2],
) -> Result<BTreeMap<usize, Menu>> {
    let group = factory::group(defaults[0]).context("invalid first QC microphone default")?;
    ensure!(
        matches!(model / 1000, 12 | 32)
            && matches!(parameters, 21 | 28 | 31)
            && defaults[0] != defaults[1]
            && factory::group(defaults[1]) == Some(group),
        "expected two distinct QC factory defaults on one speaker"
    );
    let choices: BTreeMap<_, _> = defaults
        .iter()
        .map(|key| (key.to_string(), key[group.len() + 1..].to_owned()))
        .collect();
    Ok([1, 9]
        .into_iter()
        .zip(defaults)
        .map(|(index, key)| {
            (
                index,
                Menu {
                    model,
                    index,
                    default_key: key.to_owned(),
                    choices: choices.clone(),
                    exchange_parameters: Some(parameters),
                },
            )
        })
        .collect())
}

impl Menu {
    pub fn exchange_only(&self) -> bool {
        self.exchange_parameters.is_some()
    }

    pub(in crate::qc::source::install) fn generated_pair(&self) -> bool {
        self.exchange_only()
            && models::model(self.model).is_none()
            && matches!(self.model / 1000, 12 | 32)
            && matches!(self.index, 1 | 9)
            && self.choices.len() == 2
            && self.choices.contains_key(&self.default_key)
    }

    pub fn resolve(&self, value: &Value) -> Result<String> {
        let entry = value
            .as_object()
            .filter(|x| x.len() == 1)
            .context("use one factory key or microphone label")?;
        if let Some(key) = entry.get("key").and_then(Value::as_str) {
            ensure!(
                self.choices.contains_key(key),
                "unknown microphone key on this cabinet and channel"
            );
            return Ok(key.into());
        }
        let label = entry
            .get("label")
            .and_then(Value::as_str)
            .context("use an exact microphone key or label")?;
        let mut matches = self.choices.iter().filter(|(_, v)| *v == label);
        let (key, _) = matches
            .next()
            .context("unknown microphone label on this cabinet and channel")?;
        ensure!(
            matches.next().is_none(),
            "ambiguous microphone label, supply its exact key"
        );
        Ok(key.clone())
    }

    pub fn packet(&self, id: u64, row: u8, column: u8, from: &str, to: &str) -> Result<Vec<u8>> {
        ensure!(id != 0, "invalid microphone request ID");
        if self.generated_pair() {
            return sparse::declared_mic(id, self, row, column, from, to);
        }
        let selection = FactoryMic::catalog(self, row, column, from, to)?;
        sparse::factory_mic(id, &selection)
    }

    pub fn project(&self, grid: &[u8], row: u8, column: u8, to: &str) -> Result<(String, Vec<u8>)> {
        ensure!(
            matches!(row, 0 | 2 | 3)
                && column < 8
                && matches!(self.index, 1 | 9)
                && (models::factory_cabinet(self.model) || self.generated_pair())
                && self.choices.contains_key(to),
            "invalid QC microphone destination"
        );
        let preset = crate::qc::decode_binary(grid)?;
        let parameter = preset
            .chains
            .get(row as usize)
            .and_then(|lane| lane.models.get(column as usize))
            .filter(|model| {
                self.exchange_parameters
                    .is_none_or(|n| model.params.len() == n + 1)
            })
            .and_then(|model| model.params.get(self.index))
            .context("missing QC microphone parameter")?;
        ensure!(
            parameter.dynamic_steps.is_empty()
                && parameter.dynamic_icons.is_empty()
                && parameter.dynamic_metadata.is_empty(),
            "unsupported dynamic QC selector"
        );
        let (before, after) = catalog_compare::project_selector(
            grid,
            row as usize,
            column,
            self.model,
            self.index,
            ParamValue::from_text(to.into()),
            false,
        )?;
        ensure!(
            self.choices.contains_key(&before),
            "unrecognized microphone currently selected on this channel"
        );
        Ok((before, after))
    }
}

#[cfg(test)]
pub(in crate::qc) fn fixture() -> Result<(Vec<u8>, Vec<u8>)> {
    let (tone, _, mut definition) = factory::tests::fixture()?;
    definition.rows[0].cells[1]
        .as_mut()
        .unwrap()
        .model
        .parameters[9]
        .values = States::Shared(json!("Series_Example_A"));
    let cabinet = json!({"id":12079,"model":models::model(12079).unwrap().name,"selectors":{
        "IR SELECTOR [1]":tone.1.0[&(12079,1)],"IR SELECTOR [9]":tone.1.0[&(12079,9)]
    }});
    let menu = json!({"format":"rigzen.mics","version":1,"firmware":models::BOOK.firmware,"cabinets":[cabinet]});
    Ok((definition.encode()?, serde_json::to_vec(&menu)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::qc::source::repository::tests::example_for;
    use prost::Message;

    #[test]
    fn only_uniform_selectors_from_the_right_cabinet_and_channel() -> Result<()> {
        let (grid, raw) = fixture()?;
        let catalog = ModelCatalog::from_target(&example_for(&grid, "token", false))?;
        let channels = menus(&catalog, 12079, &raw)?;
        let first = &channels[&1];
        let last = &channels[&9];
        let target = first.resolve(&json!({"label":"C"}))?;
        let (prior, changed) = first.project(&grid, 0, 1, &target)?;
        assert_eq!(prior, first.default_key);
        assert_eq!(first.project(&changed, 0, 1, &prior)?.1, grid);
        assert_eq!(last.project(&changed, 0, 1, &last.default_key)?.1, changed);
        assert!(last.resolve(&json!({"key":target})).is_err());
        assert!(last.packet(7, 0, 1, &prior, &target).is_err());
        assert!(first.packet(7, 0, 1, &prior, &prior).is_err());
        assert!(first.resolve(&json!({"label":"A","key":prior})).is_err());
        assert!(first.resolve(&json!({"custom_ir":"a"})).is_err());
        assert!(menus(&catalog, 12081, &raw).is_err());
        for wrong in 0..4 {
            let mut invalid = crate::qc::decode_binary(&grid)?;
            let control = &mut invalid.chains[0].models[1].params[1];
            match wrong {
                0 => control.scene_mode = true,
                1 => control.expression = Some(1),
                2 => control.param_values[1] = ParamValue::from_text(target.clone()),
                _ => control
                    .param_values
                    .fill(ParamValue::from_text("Different_Speaker_X".into())),
            }
            assert!(
                first
                    .project(&invalid.encode_to_vec(), 0, 1, &target)
                    .is_err()
            );
        }
        Ok(())
    }
}
