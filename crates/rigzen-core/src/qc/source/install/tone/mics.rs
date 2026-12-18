//! Resolve optional operator-supplied cabinet dependencies. A factory
//! string is meaningful only for its own model and channel. A separate
//! check against an insertion and the QC declarations gates live changes.
use super::*;
use std::sync::Arc;

#[path = "catalog_mic.rs"]
pub(in crate::qc) mod catalog_mic;
#[path = "factory.rs"]
mod factory;
#[path = "observed_mics.rs"]
mod observed_mics;
pub(in crate::qc::source::install) use factory::FactoryMic;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Catalog {
    format: String,
    version: u8,
    firmware: String,
    cabinets: Vec<Cabinet>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Cabinet {
    id: u32,
    model: String,
    selectors: BTreeMap<String, Vec<Mic>>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Mic {
    label: String,
    key: String,
}

type Choices = BTreeMap<(u32, usize), Vec<Mic>>;

#[derive(Clone, Default)]
pub struct MicMap(Arc<Choices>);

pub(super) fn name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 256
        && s.trim() == s
        && !s.chars().any(char::is_control)
        && !s.contains(['/', '\\', ':'])
        && !s.contains("..")
        && s != "."
        && !s.to_ascii_lowercase().ends_with(".wav")
        && !s.eq_ignore_ascii_case("CustomIR")
        && s.parse::<f64>().is_err()
}

pub(super) fn selector(id: u32, key: &str) -> Option<usize> {
    [1, 9]
        .into_iter()
        .find(|&i| models::mic_level(id, i + 1).is_some() && setting_key(id, i) == key)
}

pub(super) fn compatible(target: &Value, index: usize) -> bool {
    let field = &target["controls"][index];
    target["status"] == "checked_declarations"
        && field["index"] == index
        && field["type"] == "string"
        && field["status"] == "reviewed"
}

impl MicMap {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let doc: Catalog = crate::source::change_document(bytes)?;
        ensure!(
            doc.format == "rigzen.mics"
                && doc.version == 1
                && doc.firmware == models::BOOK.firmware
                && !doc.cabinets.is_empty(),
            "expected a compatible rigzen.mics version 1 catalog"
        );
        let mut choices = BTreeMap::new();
        let mut seen = BTreeSet::new();
        for cab in doc.cabinets {
            ensure!(
                seen.insert(cab.id)
                    && models::model(cab.id).is_some_and(|m| m.name == cab.model)
                    && models::factory_cabinet(cab.id)
                    && !cab.selectors.is_empty(),
                "expected a unique registered factory cabinet and its exact name"
            );
            for (s, list) in cab.selectors {
                let i = selector(cab.id, &s).context("unknown microphone channel")?;
                let mut keys = BTreeSet::new();
                ensure!(
                    !list.is_empty()
                        && list
                            .iter()
                            .all(|v| name(&v.key) && name(&v.label) && keys.insert(&v.key)),
                    "invalid or duplicate factory key, path, ordinal or custom IR in microphone list"
                );
                choices.insert((cab.id, i), list);
            }
        }
        Ok(Self(Arc::new(choices)))
    }

    pub(super) fn discovery(&self, id: u32, index: usize, target: Option<&Value>) -> Value {
        if target.is_some_and(|t| !compatible(t, index)) {
            return json!({"status":"incompatible_metadata","device_write_allowed":false});
        }
        let choices = self.0.get(&(id, index));
        if self.eligible(id, index, target) {
            return json!({"status":"factory_menu","choices":choices,"scope":"shared","scenes":false,
                "requires_catalog_default":true,"requires_operator_menu":true,"hardware_verified":false,
                "by":"exact key or unique label within this cabinet and selector"});
        }
        let status = if !models::factory_cabinet(id) {
            "unsupported_cabinet"
        } else if choices.is_some() {
            "offline_candidates"
        } else {
            "no_matching_catalog"
        };
        json!({"status":status,"choices":choices,"scope":"dependency_only",
            "by":"exact key or unique label within this cabinet and selector",
            "custom_ir":"separate_asset_required","device_write_allowed":false,"hardware_verified":false})
    }

    /// Normalize a label once. The canonical document and its hash bind
    /// the exact factory key, even when a later catalog reuses the label.
    pub(super) fn bind(&self, at: &str, block: &mut Block) -> Result<()> {
        for (name, v) in &mut block.controls {
            if let Some(i) = selector(block.id, name) {
                let hit = self
                    .resolve(block.id, i, v)
                    .with_context(|| format!("{at}.{name}"))?;
                if let Some(key) = hit.get("key") {
                    *v = json!({"key":key});
                }
            }
        }
        Ok(())
    }

    fn resolve(&self, id: u32, i: usize, value: &Value) -> Result<Value> {
        let entry = value
            .as_object()
            .filter(|o| o.len() == 1)
            .context("a microphone needs exactly one key, label or custom_ir dependency")?;
        let (kind, v) = entry.iter().next().unwrap();
        let s = v.as_str().filter(|s| name(s)).context(
            "expected a microphone name, never an ordinal, path or CustomIR placeholder",
        )?;
        if kind == "custom_ir" {
            return Ok(json!({"status":"external_asset_required","custom_ir":s}));
        }
        ensure!(
            matches!(kind.as_str(), "label" | "key"),
            "expected a microphone key or label"
        );
        let list = self
            .0
            .get(&(id, i))
            .context("no exact cabinet/channel match in the operator's microphone catalog")?;
        let mut hits = list.iter().filter(|m| {
            if kind == "key" {
                m.key == s
            } else {
                m.label == s
            }
        });
        let hit = hits
            .next()
            .context("no such microphone on this cabinet and channel")?;
        ensure!(
            hits.next().is_none(),
            "ambiguous microphone label on this channel. Use its exact key"
        );
        Ok(json!({"status":"offline_candidate","key":hit.key,"label":hit.label}))
    }
}

impl Tone {
    pub(super) fn microphones(&self) -> impl Iterator<Item = (&str, u32, usize, &Value)> {
        self.0.blocks.iter().flat_map(|(at, b)| {
            b.controls.iter().filter_map(move |(name, v)| {
                let i = selector(b.id, name)?;
                Some((at.as_str(), b.id, i, v))
            })
        })
    }

    pub(super) fn mic_requirements(
        &self,
        result: &mut Value,
        actual: Option<&Definition>,
    ) -> Result<()> {
        let mut requirements = vec![];
        for (at, id, i, v) in self.microphones() {
            let mut item = self
                .1
                .resolve(id, i, v)
                .with_context(|| format!("{at}.{}", setting_key(id, i)))?;
            item["at"] = at.into();
            item["model_id"] = id.into();
            item["control"] = setting_key(id, i).into();
            if self.factory_key(id, i, v).is_some() {
                item["status"] = "factory_selection".into();
                item["scope"] = "shared".into();
                item["requires_catalog_default"] = true.into();
            } else {
                item["device_write_allowed"] = false.into();
            }
            item["hardware_verified"] = false.into();
            if let Some(d) = actual
                && let Some(key) = item["key"].as_str()
            {
                let (r, c) = grid_address(at)?;
                let m = &d.rows[r].cells[c]
                    .as_ref()
                    .context("missing cabinet")?
                    .model;
                ensure!(m.id == id, "cabinet changed");
                item["matches_working_key"] =
                    json!(matches!(&m.parameters[i].values,States::Shared(s) if s==key));
            }
            requirements.push(item);
        }
        if !requirements.is_empty() {
            let unresolved = requirements
                .iter()
                .any(|v| v["status"] != "factory_selection");
            result["microphone_dependencies"] = json!(requirements);
            if !unresolved {
                return Ok(());
            }
            result["offline_only"] = true.into();
            result["device_write_allowed"] = false.into();
            if actual.is_some() {
                result["can_apply"] = false.into();
                result["blocked"] = json!("selector_dependency_only");
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> Value {
        json!({"format":"rigzen.mics","version":1,"firmware":"4.1.0","cabinets":[
            {"id":12079,"model":models::model(12079).unwrap().name,"selectors":{
                "IR SELECTOR [1]":[{"key":"A_D","label":"Blue"},{"key":"A_R","label":"Red"},{"key":"A_R2","label":"Red"}],
                "IR SELECTOR [9]":[{"key":"A_D2","label":"Blue"}]
            }},
            {"id":12081,"model":models::model(12081).unwrap().name,"selectors":{
                "IR SELECTOR [1]":[{"key":"B_D","label":"Blue"}]
            }}
        ]})
    }

    fn tone(id: u32, i: usize, request: Value) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(
            &json!({"format":"rigzen.tone","version":1,"name":"Test",
            "blocks":{"R1C1":{"id":id,"controls":{(setting_key(id,i)):request}}}}),
        )?)
    }

    #[test]
    fn resolve_only_exact_cabinet_and_channel_never_a_write() -> Result<()> {
        let map = MicMap::parse(&serde_json::to_vec(&catalog())?)?;
        let wrong = json!({"status":"checked_declarations","controls":[null,{"index":1,"type":"float","status":"reviewed"}]});
        let unknown = map.discovery(12079, 1, Some(&wrong));
        assert_eq!(unknown["status"], "incompatible_metadata");
        assert!(unknown.get("choices").is_none());
        for (id, i, expected) in [(12079, 1, "A_D"), (12079, 9, "A_D2"), (12081, 1, "B_D")] {
            let doc = tone(id, i, json!({"label":"Blue"}))?;
            assert!(Tone::parse(&doc).is_err());
            let t = Tone::parse_with_mics(&doc, &map)?;
            assert_eq!(t.check()?["microphone_dependencies"][0]["key"], expected);
            assert!(t.require_device_controls().is_err());
            let yaml = t.yaml()?;
            assert!(!yaml.contains("A_R2"));
            assert!(yaml.contains(expected));
            let mut changed = catalog();
            changed["cabinets"][usize::from(id == 12081)]["selectors"][setting_key(id, i)][0]["key"] =
                "Reassigned".into();
            let changed = MicMap::parse(&serde_json::to_vec(&changed)?)?;
            assert!(Tone::parse_with_mics(yaml.as_bytes(), &changed).is_err());
            assert_ne!(Tone::parse_with_mics(&doc, &changed)?.id()?, t.id()?);
            let mut sim = Simulation::default();
            let r = sim.preview(&t)?;
            assert_eq!(r["can_apply"], false);
            assert_eq!(r["blocked"], "selector_dependency_only");
            assert_eq!(r["changes"], json!([]));
            assert!(sim.apply(&t, None).is_err());
            assert_eq!(sim.snapshot()?["revision"], 0);
            let same = Tone::parse_with_mics(&tone(id, i, json!({"key":expected}))?, &map)?;
            assert_eq!(
                same.check()?["microphone_dependencies"],
                t.check()?["microphone_dependencies"]
            );
        }
        for (id, i, v) in [
            (12079, 1, json!({"key":"B_D"})),
            (12079, 9, json!({"key":"A_D"})),
            (12081, 9, json!({"label":"Blue"})),
            (12079, 1, json!({"label":"Red"})),
            (32078, 1, json!({"key":"A_D"})),
            (12079, 1, json!({"key":"A_D","label":"Blue"})),
            (12079, 1, json!("Blue")),
            (12079, 1, json!(0)),
            (12079, 1, json!({"key":"CustomIR"})),
            (12079, 1, json!({"custom_ir":"../a.wav"})),
        ] {
            assert!(Tone::parse_with_mics(&tone(id, i, v)?, &map).is_err());
        }
        let dep = Tone::parse(&tone(12079, 9, json!({"custom_ir":"Demo asset"}))?)?;
        assert_eq!(
            dep.check()?["microphone_dependencies"][0]["status"],
            "external_asset_required"
        );
        assert!(dep.require_device_controls().is_err());
        assert_eq!(
            discover_with_mics(Some(32078), None, &map)?["models"][0]["controls"][1]["selector"]["status"],
            "no_matching_catalog"
        );
        Ok(())
    }

    #[test]
    fn map_cannot_expand_capabilities_or_supply_paths() {
        for (pointer, v) in [
            ("/firmware", json!("5.0.0")),
            ("/cabinets/0/model", json!("Other")),
            ("/cabinets/0/selectors/IR SELECTOR [1]/0/key", json!("A_R")),
            ("/cabinets/0/selectors/IR SELECTOR [1]/0/label", json!("3")),
            (
                "/cabinets/0/selectors/IR SELECTOR [1]/0/key",
                json!("C:\\asset"),
            ),
            (
                "/cabinets/0/selectors/IR SELECTOR [1]/0/key",
                json!("CustomIR"),
            ),
        ] {
            let mut bad = catalog();
            *bad.pointer_mut(pointer).unwrap() = v;
            assert!(MicMap::parse(&serde_json::to_vec(&bad).unwrap()).is_err());
        }
        let mut bad = catalog();
        bad["cabinets"][0]["id"] = json!(32078);
        assert!(MicMap::parse(&serde_json::to_vec(&bad).unwrap()).is_err());
        bad["cabinets"][0]["id"] = json!(16005);
        bad["cabinets"][0]["model"] = json!(models::model(16005).unwrap().name);
        assert!(MicMap::parse(&serde_json::to_vec(&bad).unwrap()).is_err());
    }
}
