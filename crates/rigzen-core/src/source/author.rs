//! A standalone authoring document. Only typed values cross this boundary.
//! There is no import path, native template, capture reference or command list.
use super::*;
use crate::{h90::source::author::ProgramView, qc::source::author::Preset};
use serde_saphyr::{Budget, DuplicateKeyPolicy, MergeKeyPolicy, NonFiniteFloatPolicy, Options};

const RIG: &str = "rigzen.rig";
const LIMIT: usize = 2 * 1024 * 1024;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Recall {
    slot: u8,
    channel: u8,
    first_pc: u8,
    midi_index: usize,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Document {
    format: String,
    version: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    on_load: Option<Recall>,
    #[serde(skip_serializing_if = "Option::is_none")]
    manual: Option<Manual>,
    #[serde(skip_serializing_if = "Option::is_none")]
    qc: Option<Preset>,
    #[serde(skip_serializing_if = "Option::is_none")]
    h90: Option<ProgramView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    manual_h90: Option<ProgramView>,
    preserved_sha256: String,
}

fn options() -> Options {
    let mut b = Budget::default();
    b.max_documents = 1;
    b.max_depth = 32;
    b.flow_nesting_limit = 32;
    b.max_anchors = 0;
    b.max_aliases = 0;
    b.max_merge_keys = 0;
    b.max_nodes = 100_000;
    b.max_total_scalar_bytes = LIMIT;
    let mut o = Options::default();
    o.budget = Some(b);
    o.duplicate_keys = DuplicateKeyPolicy::Error;
    o.merge_keys = MergeKeyPolicy::Error;
    o.non_finite_float_policy = NonFiniteFloatPolicy::RejectAlways;
    o.reject_unsupported_tags = true;
    o.reject_tagged_field_names = true;
    o.strict_booleans = true;
    o.with_snippet = false;
    o
}

fn non_null(v: &Value) -> bool {
    match v {
        Value::Object(values) => values.values().all(non_null),
        Value::Array(values) => values.iter().all(non_null),
        Value::Null => false,
        _ => true,
    }
}

pub(crate) fn change_document<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    ensure!(bytes.len() <= 128 * 1024, "oversized change document");
    let strict::Unique(data) =
        serde_saphyr::from_str_with_options(std::str::from_utf8(bytes)?, options())
            .context("invalid change YAML")?;
    ensure!(non_null(&data), "omit unused change fields instead of null");
    serde_json::from_value(data).context("invalid change document")
}

impl Document {
    fn take(s: &Source) -> Result<Self> {
        let mut preset = s.qc.clone();
        let mut on_load = None;
        if let Some(links) = &s.pairings {
            let load = links.on_preset_load;
            preset
                .as_mut()
                .context("missing paired QC")?
                .midi
                .on_load
                .clear();
            on_load = Some(Recall {
                slot: load.slot,
                channel: load.channel,
                first_pc: load.first_pc,
                midi_index: links.midi_index,
            });
        }
        Ok(Self {
            format: RIG.into(),
            version: 1,
            on_load,
            manual: s.pairings.as_ref().and_then(|p| p.manual),
            qc: preset.map(Preset::take).transpose()?,
            h90: s.h90.clone().map(ProgramView::take).transpose()?,
            manual_h90: s.manual_h90.clone().map(ProgramView::take).transpose()?,
            preserved_sha256: s.author_guard()?,
        })
    }

    fn parse(bytes: &[u8]) -> Result<Self> {
        ensure!(bytes.len() <= LIMIT, "oversized Rigzen YAML");
        let input = std::str::from_utf8(bytes)?;
        let strict::Unique(map) =
            serde_saphyr::from_str_with_options(input, options()).context("invalid Rigzen YAML")?;
        ensure!(
            map["format"] == RIG && map["version"] == 1,
            "expected a rigzen.rig YAML version 1"
        );
        let document: Self =
            serde_json::from_value(map.clone()).context("invalid rig definition")?;
        strict::check_keys(&map, &serde_json::to_value(&document)?)?;
        Ok(document)
    }

    fn compile(self) -> Result<Source> {
        let mut qc = self.qc.map(Preset::expand).transpose()?;
        let mut load = None;
        if let Some(r) = self.on_load {
            ensure!(r.midi_index < 12, "invalid H90 load mapping");
            let q = qc.as_mut().context("on_load needs a QC preset")?;
            ensure!(
                q.midi.on_load.is_empty(),
                "on_load already defines the QC MIDI message"
            );
            let address = Load {
                slot: r.slot,
                channel: r.channel,
                first_pc: r.first_pc,
            };
            q.midi.on_load.insert(r.midi_index, address.message()?);
            load = Some(address);
        }
        let s = Source::assemble(
            qc,
            self.h90.map(ProgramView::expand).transpose()?,
            self.manual_h90.map(ProgramView::expand).transpose()?,
            load,
            self.manual,
        )?;
        ensure!(
            s.author_guard()? == self.preserved_sha256,
            "protected rig settings changed. Preserve the layout, native values, unsupported modes and assignments"
        );
        s.build()
            .context("compiled rig failed independent readback")?;
        Ok(s)
    }
}

impl Source {
    // Guard the non-editable portion independently of the compiled JSON
    // manifest. This prevents unintended edits. It is not a signature.
    fn author_guard(&self) -> Result<String> {
        let data = json!({"format":RIG,"version":1,"midi_index":self.pairings.as_ref().map(|p|p.midi_index),
            "qc":self.qc.as_ref().map(|q|q.author_guard(self.pairings.is_some())).transpose()?,
            "h90":self.h90.as_ref().map(|h|h.author_guard()).transpose()?,
            "manual_h90":self.manual_h90.as_ref().map(|h|h.author_guard()).transpose()?});
        Ok(digest(&serde_json::to_vec(&data)?))
    }
    pub fn from_yaml(bytes: &[u8]) -> Result<Self> {
        Document::parse(bytes)?.compile()
    }

    /// Export only after recompiling the actual text and comparing both
    /// the typed definitions and every generated native file.
    pub fn yaml(&self) -> Result<String> {
        let built = self.build()?;
        let doc = Document::take(self)?;
        let text = serde_saphyr::to_string(&doc)?;
        let check = Self::from_yaml(text.as_bytes())?;
        ensure!(
            serde_json::to_vec(self)? == serde_json::to_vec(&check)?
                && built.files == check.build()?.files,
            "rig YAML changed a setting or numeric representation"
        );
        Ok(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example() -> Result<Source> {
        let qc = qc::source::example_preset()?;
        let a = h90::source::example_room(false, None);
        let b = h90::source::example_room(true, Some(20));
        Source::assemble(
            Some(qc),
            Some(a),
            Some(b),
            Some(Load {
                channel: 6,
                first_pc: 0,
                slot: 1,
            }),
            Some(Manual {
                scene: 'F',
                slot: 12,
            }),
        )
    }
    #[test]
    fn both_roles_decimal_controls_and_pc_zero_survive_and_remap() -> Result<()> {
        let original = example()?;
        let text = original.yaml()?;
        let compiled = Source::parse(text.as_bytes())?;
        assert_eq!(original.json()?, compiled.json()?);
        assert_eq!(compiled.pairings.as_ref().unwrap().program_change, 0);
        assert!(!text.contains("protected_sha256") && !text.contains("dependencies:"));
        let mut d = Document::parse(text.as_bytes())?;
        d.on_load.as_mut().unwrap().slot = 23;
        let result = d.compile()?;
        assert_eq!(
            result
                .qc
                .as_ref()
                .unwrap()
                .midi
                .on_load
                .values()
                .next()
                .unwrap()
                .param3,
            22
        );
        assert_eq!(result.pairings.unwrap().manual.unwrap().slot, 12);
        Ok(())
    }
    #[test]
    fn typed_controls_can_change_on_both_devices_without_replacing_protected_values() -> Result<()>
    {
        let original = example()?;
        let mut value = serde_json::to_value(Document::take(&original)?)?;
        for (path, setting) in [
            ("/qc/name", json!("Night")),
            ("/qc/scenes/F/label", json!("Solo")),
            ("/qc/blocks/R1C2/controls/GAIN", json!(4.5)),
            ("/qc/blocks/R1C2/bypass/A", json!(false)),
            ("/qc/blocks/R3C3/controls/BRIGHT/E", json!(true)),
            ("/qc/blocks/R3C3/controls/OUTPUT (dB)", json!(-9.5)),
            ("/h90/a/algorithm/controls/Decay (s) [dcay]", json!(2.5)),
            ("/h90/a/algorithm/assignments/0/end", json!(0.5)),
            (
                "/manual_h90/a/algorithm/controls/Decay (s) [dcay]",
                json!(3.25),
            ),
            ("/manual_h90/a/algorithm/assignments/2/cc", json!(21)),
        ] {
            *value
                .pointer_mut(path)
                .with_context(|| format!("missing editable {path}"))? = setting;
        }
        let yaml = serde_saphyr::to_string(&value)?;
        let result = Source::from_yaml(yaml.as_bytes())?;
        assert_eq!(serde_json::to_value(Document::take(&result)?)?, value);
        let compiled = result.build()?;
        for (name, bytes) in original.build()?.files {
            assert_ne!(compiled.files[&name], bytes);
        }
        for (path, change) in [
            (
                "/qc/blocks/R1C2/controls/native [4]/float_value",
                json!(0.1),
            ),
            ("/qc/blocks/R1C2/controls/GAIN", json!(999.)),
            ("/qc/blocks/R3C3/controls/BRIGHT", json!(false)),
            ("/qc/blocks/R3C3/controls/BRIGHT/E", json!(1)),
            ("/h90/a/algorithm/assignments/0/knob", json!(3)),
            ("/manual_h90/a/algorithm/assignments/2/cc", json!(42)),
            ("/manual_h90/a/algorithm/assignments/2/cc", json!(128)),
        ] {
            let mut bad = value.clone();
            *bad.pointer_mut(path).context("missing protected field")? = change;
            assert!(
                Source::from_yaml(serde_saphyr::to_string(&bad)?.as_bytes()).is_err(),
                "accepted {path}"
            );
        }
        Ok(())
    }
    #[test]
    fn no_ambiguous_sources_or_loss_of_manual_settings() -> Result<()> {
        let text = example()?.yaml()?;
        for bad in [
            format!("{text}\nformat: rigzen.rig\n"),
            format!("{text}\n---\nsecond: true\n"),
            format!("{text}\nfile: backup\n"),
            text.replacen("format: rigzen.rig", "format: &a rigzen.rig", 1),
            text.replacen("version: 1", "version: .nan", 1),
            text.replacen("version: 1", "version: !bad 1", 1),
            text.replacen("version: 1", "<<: {version: 1}", 1),
        ] {
            assert!(
                Source::from_yaml(bad.as_bytes()).is_err(),
                "unexpected YAML acceptance"
            );
        }
        let mut v = serde_json::to_value(Document::parse(text.as_bytes())?)?;
        for (at, value) in [
            ("/manual/slot", json!(1)),
            ("/on_load/first_pc", json!(128)),
            ("/manual_h90", Value::Null),
            ("/qc/layout_codes/0", json!(256)),
            ("/qc/midi/on_load", json!({"0":{"type":3}})),
            ("/h90/a/algorithm/version", json!("wrong")),
            ("/preserved_sha256", json!("changed")),
        ] {
            let field = v.pointer_mut(at).context("fixture field")?;
            let old = std::mem::replace(field, value);
            assert!(
                Source::from_yaml(&serde_json::to_vec(&v)?).is_err(),
                "accepted {at}"
            );
            *v.pointer_mut(at).unwrap() = old;
        }
        Ok(())
    }
}
