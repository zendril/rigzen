//! Build a private factory microphone menu from exact channel observations.
//! A name, similar speaker group or a key on the other channel is insufficient.
use super::*;
use crate::qc::{Catalog as ModelCatalog, preset::Param};
use prost::Message;
use std::collections::{BTreeMap, BTreeSet};

fn observed(default: &str, parameter: &Param) -> Option<String> {
    let keys = &parameter.param_values;
    if parameter.scene_mode
        || !matches!(parameter.expression, None | Some(0))
        || !parameter.dynamic_steps.is_empty()
        || !parameter.dynamic_icons.is_empty()
        || !parameter.dynamic_metadata.is_empty()
        || keys.len() != 8
        || !keys
            .iter()
            .all(|v| v.encode_to_vec() == keys[0].encode_to_vec())
    {
        return None;
    }
    let value = keys[0].clone().into_raw().ok()?;
    let key = value["string_value"].as_str()?;
    let group = factory::group(default)?;
    (factory::group(key) == Some(group)).then(|| key.to_owned())
}

impl MicMap {
    /// Only observed uniform native keys enter the channel-specific menu.
    /// The caller stores the document privately. The report has counts only.
    pub fn from_grids(
        catalog: &ModelCatalog,
        grids: impl IntoIterator<Item = Result<Vec<u8>>>,
    ) -> Result<(Value, Vec<u8>)> {
        catalog.target_sha()?;
        let mut declarations = BTreeMap::new();
        let mut collected: BTreeMap<(u32, usize), BTreeSet<String>> = BTreeMap::new();
        let mut seen = BTreeSet::new();
        let mut rejected = 0;
        for (i, grid) in grids.into_iter().enumerate() {
            ensure!(i < 4096, "too many QC microphone observations");
            let bytes = grid?;
            if !seen.insert(crate::digest(&bytes)) {
                continue;
            }
            let preset = crate::qc::decode_binary(&bytes)?;
            ensure!(
                preset.modified_version == [crate::firmware::COROS],
                "QC microphone grid and target firmware differ"
            );
            ensure!(
                preset.chains.len() == 4 && preset.chains.iter().all(|r| r.models.len() == 8),
                "expected a complete QC microphone grid"
            );
            for cell in preset.chains.iter().flat_map(|c| &c.models) {
                let id = cell.hash;
                if !models::factory_cabinet(id) {
                    continue;
                }
                ensure!(
                    catalog.native_parameter_count(id)? == cell.params.len(),
                    "unexpected factory cabinet layout"
                );
                if let std::collections::btree_map::Entry::Vacant(entry) = declarations.entry(id) {
                    let row = catalog.query(Some(id), None, None)?;
                    entry.insert(row["model"].clone());
                }
                let target = &declarations[&id];
                for index in [1, 9] {
                    ensure!(
                        compatible(target, index),
                        "unreviewed QC microphone channel"
                    );
                    let Some(key) = target["controls"][index]["default"]
                        .as_str()
                        .and_then(|default| observed(default, &cell.params[index]))
                    else {
                        rejected += 1;
                        continue;
                    };
                    collected.entry((id, index)).or_default().insert(key);
                }
            }
        }
        let mut cabinets = BTreeMap::new();
        let mut selectors = 0;
        let mut keys = 0;
        let mut alternatives = 0;
        for ((id, index), choices) in collected {
            let default = declarations[&id]["controls"][index]["default"]
                .as_str()
                .context("missing QC microphone default")?;
            if !choices.contains(default) {
                rejected += 1;
                continue;
            }
            let menu = cabinets.entry(id).or_insert_with(|| {
                json!({"id":id,
                "model":declarations[&id]["name"],"selectors":{}})
            });
            selectors += 1;
            keys += choices.len();
            alternatives += choices.len() - 1;
            menu["selectors"][setting_key(id, index)] = json!(
                choices
                    .into_iter()
                    .map(|key| {
                        let label = key.rsplit_once('_').unwrap().1;
                        json!({"label":label,"key":key})
                    })
                    .collect::<Vec<_>>()
            );
        }
        ensure!(
            !cabinets.is_empty(),
            "no reviewed factory microphone channel with an observed catalog default"
        );
        let summary = json!({"format":"rigzen.qc.microphones","version":1,"unique_grids":seen.len(),
            "cabinets":cabinets.len(),"channels":selectors,"keys":keys,"alternatives":alternatives,
            "rejected_observations":rejected,"hardware_verified":false,"device_access":false});
        let bytes = serde_json::to_vec_pretty(&json!({"format":"rigzen.mics","version":1,
            "firmware":models::BOOK.firmware,"cabinets":cabinets.into_values().collect::<Vec<_>>() }))?;
        Self::parse(&bytes)?;
        Ok((summary, bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::qc::preset::ParamValue;

    #[test]
    fn require_same_group_and_eight_uniform_shared_factory_keys() {
        let default = "Example_Cab_Blue";
        let choice = "Example_Cab_Green";
        let key = |s: &str| ParamValue::from_text(s.to_owned());
        let mut p = Param {
            param_values: vec![key(choice); 8],
            ..Default::default()
        };
        assert_eq!(observed(default, &p).as_deref(), Some(choice));
        for bad in [
            "Else_Cab_Blue",
            "Example_Different_Blue",
            "path/to/file",
            "CustomIR",
            "",
        ] {
            assert!(observed(bad, &p).is_none());
        }
        p.expression = Some(1);
        assert!(observed(default, &p).is_none());
        p.expression = None;
        p.scene_mode = true;
        assert!(observed(default, &p).is_none());
        p.scene_mode = false;
        p.param_values[7] = key(default);
        assert!(observed(default, &p).is_none());
        p.param_values.pop();
        assert!(observed(default, &p).is_none());
        p.param_values = vec![ParamValue::from_float(0.5); 8];
        assert!(observed(default, &p).is_none());
    }
}
