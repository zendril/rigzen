//! Make a variation from one unique saved program. The archive stays
//! private. Nothing here opens the working buffer or changes the source.
use super::*;
use crate::h90::models::SettingDomain;

const TEMPO: &str = "tempo_bpm";
const THRU: &str = "thru_b";

fn pin(slot: u8, side: char, sha256: &str) -> Pin {
    Pin {
        program: slot.into(),
        side,
        sha256: sha256.to_owned(),
    }
}

fn settings(program: &NativeProgram, slot: u8, sha256: &str, thru_b: bool) -> Result<Overrides> {
    let mut out = Overrides::new();
    for field in &BOOK.settings {
        let Some(index) = field.index(true) else {
            continue;
        };
        let scalar = &program
            .program
            .get(&index)
            .context("missing saved program property")?
            .scalar;
        if *scalar == field.encode(&field.default)? {
            continue;
        }
        let value = match (&field.domain, scalar) {
            (SettingDomain::Number { step, min, max, .. }, PropertyValue::Float(v)) => {
                let n = f64::from(*v);
                let rounded = json!((n / step).round() * step);
                // A saved tempo can lie between the legal entry steps. The
                // decimal is a display and integrity check, never an input
                // to the encoder. Only the bound archive supplies its value.
                if field.key == TEMPO && field.encode(&rounded)? != *scalar {
                    ensure!((*min..=*max).contains(&n), "saved tempo outside H90 range");
                    out.insert(
                        field.key.to_owned(),
                        json!({"inherit_saved":slot, "sha256":sha256, "bpm":v.to_string()}),
                    );
                    continue;
                }
                rounded
            }
            (SettingDomain::Boolean, PropertyValue::Integer(v)) => json!(*v == 1),
            (SettingDomain::Choice { choices }, PropertyValue::Integer(v)) => {
                json!(choices.get(*v as usize).context("unknown saved choice")?)
            }
            _ => anyhow::bail!("unknown saved program domain"),
        };
        ensure!(
            field.encode(&value)? == *scalar,
            "saved property has no exact draft value"
        );
        out.insert(field.key.to_owned(), value);
    }
    // Omitted B normally builds a default Thru. Preserve its saved Kill
    // Dry choice separately from the program-level choice of the same name.
    if thru_b {
        let field = BOOK
            .settings
            .iter()
            .find(|s| s.key == "kill_dry")
            .context("missing Kill Dry field")?;
        let id = field
            .index(false)
            .context("missing effect Kill Dry field")?;
        let effect = &program.effects[1];
        let scalar = effect
            .properties
            .get(&id)
            .context("missing Thru Kill Dry")?
            .scalar;
        if scalar != field.encode(&field.default)? {
            let (SettingDomain::Choice { choices }, PropertyValue::Integer(index)) =
                (&field.domain, scalar)
            else {
                bail!("invalid Thru Kill Dry domain");
            };
            let choice = choices
                .get(index as usize)
                .context("unknown Thru Kill Dry choice")?;
            let values = Overrides::from([(field.key.to_owned(), json!(choice))]);
            ensure!(
                properties(false, &values)? == effect.properties,
                "unsupported H90 Thru settings"
            );
            out.insert(
                THRU.to_owned(),
                json!({"inherit_saved":slot,"sha256":sha256,"kill_dry":choice}),
            );
        }
    }
    Ok(out)
}

impl NativeLibrary {
    pub fn accepts_saved_programs(&self) -> bool {
        self.playlist.is_some()
    }

    /// Resolve inheritance before example selection can fill in numeric
    /// references. The normal editor and ordinary drafts still use the
    /// profile's numeric entry rules and default Thru settings.
    pub(super) fn program_properties(&self, doc: &Tone) -> Result<(Properties, Overrides)> {
        let tempo = doc.program.get(TEMPO).filter(|v| v.is_object());
        let thru = doc.program.get(THRU);
        if tempo.is_none() && thru.is_none() {
            return Ok((properties(true, &doc.program)?, Overrides::new()));
        }
        let Some(Reference::Pinned(a)) = &doc.a.reference else {
            bail!("inherited H90 settings require the pinned saved program");
        };
        let slot = u8::try_from(a.program)?;
        let (raw, [name_a, name_b]) = self
            .playlist
            .as_deref()
            .context("inherited H90 settings require its verified playlist")?
            .adoption_source(slot)?
            .context("inherited H90 settings require a unique saved program")?;
        let sha256 = digest(raw);
        ensure!(
            a == &pin(slot, 'A', &sha256)
                && doc.a.algorithm == name_a
                && match &doc.b {
                    Some(b) =>
                        b.algorithm == name_b
                            && b.reference == Some(Reference::Pinned(pin(slot, 'B', &sha256))),
                    None => name_b == BOOK.thru.name,
                },
            "inherited H90 settings require both original sides"
        );
        let saved = NativeProgram::decode(raw)?;
        let mut original = settings(&saved, slot, &sha256, name_b == BOOK.thru.name)?;
        ensure!(
            tempo.is_none() || original.get(TEMPO) == tempo,
            "H90 inherited tempo changed. Set a numeric BPM on the supported grid"
        );
        ensure!(
            original.remove(THRU).as_ref() == thru,
            "H90 inherited Thru settings changed"
        );
        let mut thru_values = Overrides::new();
        if let Some(marker) = thru {
            thru_values.insert("kill_dry".to_owned(), marker["kill_dry"].clone());
        }
        let index = BOOK
            .settings
            .iter()
            .find(|f| f.key == TEMPO)
            .and_then(|f| f.index(true))
            .context("missing H90 tempo field")?;
        let restore = |mut values: Overrides| -> Result<Properties> {
            if !values.get(TEMPO).is_some_and(Value::is_object) {
                return properties(true, &values);
            }
            values.remove(TEMPO);
            let mut out = properties(true, &values)?;
            out.get_mut(&index)
                .context("missing H90 tempo property")?
                .scalar = saved.program[&index].scalar;
            Ok(out)
        };
        ensure!(
            restore(original)? == saved.program && saved.targets == targets(),
            "unsupported saved H90 program settings"
        );
        let mut values = doc.program.clone();
        values.remove(THRU);
        Ok((restore(values)?, thru_values))
    }

    /// Reconstruct an existing file by side and bind its original name.
    /// This supplies an ordinary selection reference, never a new setting.
    pub(in crate::h90) fn saved_reference(&self, slot: u8) -> Result<NativeDraft> {
        let playlist = self
            .playlist
            .as_deref()
            .context("preload a verified H90 playlist as the private library")?;
        let (raw, [a, b]) = playlist
            .adoption_source(slot)?
            .context("expected a unique rebuildable saved H90 program")?;
        let saved = NativeProgram::decode(raw)?;
        let sha256 = digest(raw);
        let mut doc = json!({"format":draft::FORMAT,"version":1,"name":saved.name,"routing":saved.routing,
            "program":settings(&saved,slot,&sha256,b==BOOK.thru.name)?,"a":{"algorithm":a,"reference":pin(slot,'A',&sha256)}});
        if b != BOOK.thru.name {
            doc["b"] = json!({"algorithm":b,"reference":pin(slot,'B',&sha256)});
        }
        let first = self.compile(&serde_json::to_vec(&doc)?, None)?;
        ensure!(
            first.program == saved,
            "unsupported saved H90 settings or controller data"
        );
        first.verify_saved_for(playlist, slot)?;
        Ok(first)
    }

    /// Accept no raw payloads from the caller. Reconstruct the original by
    /// side, prove the complete saved file, then change only its name.
    pub fn adopt(&self, slot: u8, name: &str) -> Result<Value> {
        ensure!(
            self.playlist
                .as_deref()
                .context("preload a verified H90 playlist as the private library")?
                .available_name(name),
            "reserved or existing H90 program name"
        );
        let first = self.saved_reference(slot)?;
        let mut saved = first.program;
        let mut doc = first.report["definition"].clone();
        doc["name"] = name.into();
        saved.name = name.to_owned();
        let named = self.compile(&serde_json::to_vec(&doc)?, None)?;
        ensure!(named.program == saved, "renaming changed H90 program data");
        let mut report = named.report;
        report["source"] = "verified_saved_program".into();
        report["adoption"] = json!({"slot":slot,"original_verified":true,"rename_only":true,
            "working_edits_included":false,"in_place_write":false,"requires_separate_create":true});
        Ok(report)
    }
}
