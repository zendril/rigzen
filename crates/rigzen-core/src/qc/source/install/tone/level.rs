//! Separate the full simulation scale from shared working adjustments.
//! Exact native fields in sources and historical captures stay intact.
use super::*;
use crate::qc::catalog::Range;

pub(super) const INDICES: [usize; 2] = [2, 10];

pub(super) fn key(id: u32, index: usize) -> String {
    format!("{} (dB)", setting_key(id, index))
}

pub(super) fn find(id: u32, name: &str) -> Option<(usize, Range)> {
    INDICES.into_iter().find_map(|i| {
        let scale = models::mic_level(id, i)?;
        (name == key(id, i)).then_some((i, scale))
    })
}

fn compatible(target: &Value, index: usize, scale: Range) -> bool {
    let p = &target["controls"][index];
    let d = &p["declaration"];
    target["status"] == "checked_declarations"
        && p["index"] == index
        && p["type"] == "float"
        && p["label"] == scale.name
        && p["status"] == "protected"
        && d["min"] == "MIN_CABSIM_DB"
        && d["max"] == "MAX_CABSIM_DB"
        && d["units"] == scale.unit
        && d["skew"].as_str().and_then(|v| v.parse::<f64>().ok()) == Some(scale.skew)
        && d.get("steps").is_none()
}

pub(super) fn discovery(id: u32, i: usize, target: Option<&Value>) -> Option<Value> {
    let scale = models::mic_level(id, i)?;
    if target.is_some_and(|t| !compatible(t, i, scale)) {
        return Some(
            json!({"status":"incompatible_metadata","shared":false,"device_write_allowed":false}),
        );
    }
    Some(
        json!({"status":"offline_candidate","key":key(id, i),"range":scale,
        "shared":true,"scenes":false,"hardware_verified":false,"device_write_allowed":false}),
    )
}

fn raw(v: &Value) -> Option<f64> {
    let f = v.get("float_value")?.as_f64()?;
    (v.as_object()?.len() == 1 && (0.0..=1.).contains(&f)).then_some(f)
}

pub(super) fn display(scale: Range, v: &Value) -> Option<Value> {
    let db = scale.display(raw(v)?)?;
    Some(short_number(scale, db))
}

pub(super) fn normalize(scale: Range, v: &Value) -> Result<f32> {
    let db = v
        .as_f64()
        .context("expected a shared numeric cabinet mic level in dB")?;
    let raw = scale
        .normalize(db)
        .context("cabinet mic level outside -40..=6 dB")? as f32;
    ensure!(
        (0.0..=1.).contains(&raw),
        "invalid normalized microphone level"
    );
    Ok(raw)
}

pub(super) fn working_level(id: u32, value: &Value) -> bool {
    models::model(id)
        .and_then(|m| m.tone_mic_db)
        .is_some_and(|[lo, hi]| {
            value
                .as_f64()
                .is_some_and(|db| (f64::from(lo)..=f64::from(hi)).contains(&db))
        })
}

pub(super) fn exact_preview(id: u32) -> bool {
    models::model(id).is_some_and(|m| m.tone_mic_db.is_some() && !m.tone_mic_session)
}

fn set(model: &mut Model, index: usize, scale: Range, v: &Value) -> Result<()> {
    let p = &mut model.parameters[index];
    ensure!(
        p.index == index && p.unit == "native" && p.expression.is_none(),
        "protected microphone assignment"
    );
    let States::Shared(current) = &mut p.values else {
        anyhow::bail!("scene-assigned microphone level");
    };
    let desired = normalize(scale, v)?;
    let original = raw(current).context("expected a shared normalized microphone float")?;
    let db = scale
        .display(original)
        .context("invalid microphone level")?;
    // Re-entering a two-decimal preview of an insertion value must not
    // quantize it. This is an authoring convention, not a firmware step.
    if desired != original as f32 && Some((db * 100.).round() / 100.) != v.as_f64() {
        *current = json!({"float_value":desired});
    }
    Ok(())
}

impl Tone {
    pub(super) fn levels(&self) -> impl Iterator<Item = (&str, u32, usize, Range, &Value)> {
        self.0.blocks.iter().flat_map(|(at, b)| {
            b.controls.iter().filter_map(move |(name, v)| {
                let (i, scale) = find(b.id, name)?;
                Some((at.as_str(), b.id, i, scale, v))
            })
        })
    }

    pub(super) fn project_levels(&self, grid: &mut Definition) -> Result<()> {
        for (at, id, i, scale, v) in self.levels() {
            ensure!(
                grid.firmware.modified == models::BOOK.firmware,
                "unverified cabinet level firmware"
            );
            let (r, c) = grid_address(at)?;
            let model = &mut grid.rows[r].cells[c]
                .as_mut()
                .context("missing cabinet")?
                .model;
            ensure!(model.id == id, "cabinet identity changed");
            set(model, i, scale, v).with_context(|| format!("{at}.{}", key(id, i)))?;
        }
        Ok(())
    }

    pub(super) fn annotate(&self, result: &mut Value) {
        let mut working = vec![];
        let mut offline = vec![];
        for (at, id, i, _, v) in self.levels() {
            if working_level(id, v) {
                let mut info = json!({"at":at,"control":key(id,i),"value":v,"unit":"dB",
                    "scope":"shared","requires_catalog_match":true,"persistence_verified":false});
                if exact_preview(id) {
                    info["requires_exact_preview"] = true.into();
                    info["hardware_verified"] = false.into();
                }
                working.push(info);
            } else {
                offline.push(json!({"at":at,"control":key(id,i),"value":v,"unit":"dB",
                    "status":"offline_candidate","hardware_verified":false}));
            }
        }
        if !working.is_empty() {
            result["working_mic_levels"] = json!(working);
        }
        if !offline.is_empty() {
            result["offline_only"] = true.into();
            result["offline_controls"] = json!(offline);
            result["device_write_allowed"] = false.into();
        }
    }

    pub(in crate::qc::source::install) fn has_mic_controls(&self) -> bool {
        self.has_mic_selection() || self.levels().next().is_some()
    }

    /// Only a registered model's shared interval can reach a device. The
    /// session separately checks the active firmware and live metadata.
    pub fn require_device_controls(&self) -> Result<()> {
        ensure!(
            self.microphones()
                .all(|(_, id, i, v)| self.factory_key(id, i, v).is_some()),
            "a QC selector needs a verified single-group factory menu. No QC access"
        );
        for (at, id, i, _, v) in self.levels() {
            ensure!(
                working_level(id, v),
                "{at}.{} outside the model's reviewed working range. No QC access",
                key(id, i)
            );
        }
        Ok(())
    }

    /// Keep the original review bytes for experimental sessions that
    /// predate the registry permission. This is only used during replay.
    pub(in crate::qc::source::install) fn replay_level_report(
        &self,
        report: &mut Value,
    ) -> Result<()> {
        let fields = report.as_object_mut().context("expected a tone review")?;
        fields.remove("working_mic_levels");
        fields.remove("offline_only");
        fields.remove("offline_controls");
        fields.remove("device_write_allowed");
        let levels=self.levels().map(|(at,id,i,_,v)| {
            json!({"at":at,"control":key(id,i),"value":v,"unit":"dB","status":"offline_candidate","hardware_verified":false})
        }).collect::<Vec<_>>();
        if !levels.is_empty() {
            report["candidate_levels"] = json!(levels);
        }
        for row in report["changes"]
            .as_array_mut()
            .context("missing changes")?
        {
            row.as_object_mut()
                .context("invalid historical level change")?
                .remove("mic_preview_required");
            row["status"] = "offline_candidate".into();
            row["hardware_verified"] = false.into();
        }
        report["mic_level_trial"] = true.into();
        report["display_verified"] = false.into();
        report["working_only"] = true.into();
        Ok(())
    }

    /// Both directions of a trial use the same authored sound and defaults.
    /// Remove an override to restore its original float without rounding.
    pub(in crate::qc::source::install) fn check_mic_revision(&self, next: &Self) -> Result<()> {
        self.require_continuation(next)?;
        let mut sites = BTreeSet::new();
        let mut rest = Vec::new();
        for doc in [self, next] {
            ensure!(
                doc.microphones().next().is_none(),
                "no microphone selection in a level trial"
            );
            let mut unchanged = doc.0.clone();
            for (at, id, i, _, v) in doc.levels() {
                ensure!(
                    v.as_f64().is_some_and(|db| db <= 0.0),
                    "trial levels must be cuts or unity"
                );
                sites.insert(at);
                unchanged
                    .blocks
                    .get_mut(at)
                    .context("missing tone cabinet")?
                    .controls
                    .remove(&key(id, i));
            }
            rest.push(serde_json::to_vec(&unchanged)?);
        }
        ensure!(
            sites.len() == 1 && rest[0] == rest[1],
            "a level trial can only revise the two shared levels on one existing cabinet"
        );
        Ok(())
    }

    /// Validate both levels and selector dependencies against the archived
    /// declaration, once per distinct cabinet, without trusting its defaults.
    pub fn check_catalog(&self, catalog: &[u8]) -> Result<()> {
        if !self.has_mic_controls() {
            return Ok(());
        }
        self.check_mic_catalog(&crate::qc::source::repository::Repository::read(catalog))
    }

    pub(in crate::qc::source::install) fn check_mic_catalog(
        &self,
        repo: &crate::qc::source::repository::Repository,
    ) -> Result<()> {
        let ids = self
            .levels()
            .map(|(_, id, ..)| id)
            .chain(self.microphones().map(|(_, id, ..)| id))
            .collect::<BTreeSet<_>>();
        for id in ids {
            let target = &repo.discover(Some(id))?["models"][0];
            for (_, m, i, scale, _) in self.levels() {
                ensure!(
                    m != id || compatible(target, i, scale),
                    "unverified target microphone scale for model {id} control {i}"
                );
            }
            for (_, m, i, v) in self.microphones().filter(|(_, m, ..)| *m == id) {
                ensure!(
                    mics::compatible(target, i),
                    "incompatible microphone selector on model {id} control {i}"
                );
                if self.factory_key(m, i, v).is_some() {
                    ensure!(
                        target["controls"][i]["default"]
                            .as_str()
                            .is_some_and(|default| self.1.contains(id, i, default)),
                        "operator microphone menu lacks the target default for model {id} control {i}"
                    );
                }
            }
        }
        Ok(())
    }

    /// Only show estimates for exact target matches. Bad optional metadata
    /// must never prevent a player from inspecting an existing session.
    pub(in crate::qc::source::install) fn observed_values(
        &self,
        defaults: &Definition,
        current: &Definition,
        catalog: &[u8],
    ) -> [Value; 2] {
        let mut output = [self.values(defaults), self.values(current)];
        let mut targets = BTreeMap::new();
        let mut repo = None;
        for (at, block) in &self.0.blocks {
            let id = block.id;
            if models::mic_level(id, 2).is_none() {
                continue;
            }
            let target = targets.entry(id).or_insert_with(|| {
                let r = repo.get_or_insert_with(|| {
                    crate::qc::source::repository::Repository::read(catalog)
                });
                r.discover(Some(id))
                    .map(|d| d["models"][0].clone())
                    .unwrap_or_default()
            });
            for view in &mut output {
                if let Some(obj) = view[at]
                    .get_mut("offline_estimates")
                    .and_then(Value::as_object_mut)
                {
                    obj.retain(|name, _| {
                        find(id, name).is_some_and(|(i, scale)| compatible(target, i, scale))
                    });
                    // Retain the old estimate view for archive clients. Also
                    // surface checked, editable values with the usual knobs.
                    let editable = obj
                        .iter()
                        .filter(|(_, v)| working_level(id, v))
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect::<Vec<_>>();
                    if let Some(controls) = view[at]["controls"].as_object_mut() {
                        controls.extend(editable);
                    }
                }
            }
        }
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_metadata_and_only_the_two_mic_fields() -> Result<()> {
        let mut found = BTreeSet::new();
        for m in models::all() {
            for i in 0..models::fields(m.id).unwrap().len() {
                if models::mic_level(m.id, i).is_some() {
                    assert!(matches!(i, 2 | 10));
                    assert!(crate::qc::catalog::range(m.id, i).is_none());
                    found.insert(m.id);
                }
            }
        }
        assert_eq!(
            found,
            BTreeSet::from([12025, 12033, 12036, 12079, 12081, 32078])
        );
        let target = json!({"status":"checked_declarations","controls":[null,null,{"index":2,"type":"float","label":"LEVEL","status":"protected",
            "declaration":{"min":"MIN_CABSIM_DB","max":"MAX_CABSIM_DB","units":"dB","skew":"4.9594844"}}]});
        let scale = models::mic_level(12079, 2).unwrap();
        assert!(compatible(&target, 2, scale));
        for (field, bad) in [
            ("min", json!("-40")),
            ("max", json!("OTHER")),
            ("units", json!("")),
            ("skew", json!("4.95")),
            ("steps", json!("10")),
        ] {
            let mut altered = target.clone();
            altered["controls"][2]["declaration"][field] = bad;
            assert!(!compatible(&altered, 2, scale));
        }
        for i in INDICES {
            let data = discover(Some(32078), None)?;
            let doc = &data["models"][0]["controls"][i];
            assert_eq!(doc["shared"], false);
            assert_eq!(doc["offline"]["key"], key(32078, i));
            assert_eq!(doc["offline"]["range"]["unit"], "dB");
            assert_eq!(doc["offline"]["device_write_allowed"], false);
        }
        Ok(())
    }

    #[test]
    fn candidate_curve_is_monotone_and_bounded_after_quantization() -> Result<()> {
        let scale = models::mic_level(12025, 10).unwrap();
        for (db, expected) in [
            (-40, 0.),
            (-12, 0.08525820),
            (-6, 0.22331828),
            (0, 0.5),
            (3, 0.71571445),
            (6, 1.),
        ] {
            assert!((normalize(scale, &json!(db))? as f64 - expected).abs() < 1e-7);
        }
        let mut prior = -1.;
        for n in -4000..=600 {
            let db = f64::from(n) / 100.;
            let raw = f64::from(normalize(scale, &json!(db))?);
            assert!(raw > prior && (scale.display(raw).unwrap() - db).abs() < 1e-6);
            prior = raw;
        }
        for x in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -40.01, 6.01] {
            assert!(scale.normalize(x).is_none() && scale.display(x).is_none());
        }
        for v in [json!(1.01), json!(-0.001), json!("0.5")] {
            assert!(display(scale, &json!({"float_value":v})).is_none());
        }
        Ok(())
    }

    fn cabinet(d: &mut Definition) -> &mut Model {
        &mut d.rows[0].cells[0].as_mut().unwrap().model
    }

    #[test]
    fn revise_one_mic_preserves_selectors_native_precision_and_other_controls() -> Result<()> {
        let base = Tone::parse(
            br#"format: rigzen.tone
version: 1
name: Pencil
blocks:
  R1C1: {id: 12079}
"#,
        )?;
        let mut defaults = simulation::placement(&base)?;
        let fields = &mut cabinet(&mut defaults).parameters;
        fields[1].values = States::Shared(json!("Synthetic Cone A"));
        fields[9].values = States::Shared(json!("Synthetic Cone B"));
        fields[2].values = States::Shared(json!({"float_value":0.50001_f32}));
        fields[10].values = States::Shared(json!({"float_value":0.75_f32}));
        let defaults = Definition::read(&defaults.encode()?)?;
        let rounded = base.revise("R1C1", "LEVEL [2] (dB)", None, json!(0.))?;
        let keep = rounded.diff(Some(&base), &defaults, &defaults)?;
        assert!(keep.steps.is_empty());
        assert_eq!(keep.goal.encode()?, defaults.encode()?);
        let revised = rounded.revise("R1C1", "LEVEL [10] (dB)", None, json!(-6))?;
        assert!(revised.require_device_controls().is_err());
        for invalid in [
            vec![],
            crate::qc::source::repository::tests::example("missing_cabinet", false),
        ] {
            assert!(revised.check_catalog(&invalid).is_err());
            let [a, b] = base.observed_values(&defaults, &defaults, &invalid);
            assert_eq!(a, b);
            assert_eq!(a["R1C1"]["offline_estimates"], json!({}));
        }
        let delta = revised.diff(Some(&rounded), &defaults, &defaults)?;
        assert_eq!(delta.steps.len(), 1);
        assert_eq!(delta.report["changes"][0]["control"], "LEVEL [10] (dB)");
        assert_eq!(delta.report["changes"][0]["value"], -6.);
        let mut wanted = defaults.clone();
        cabinet(&mut wanted).parameters[10].values =
            States::Shared(json!({"float_value":0.22331828_f32}));
        assert_eq!(wanted.encode()?, delta.goal.encode()?);
        assert!(
            revised
                .diff(Some(&revised), &defaults, &delta.goal)?
                .steps
                .is_empty()
        );
        assert!(
            revised
                .diff(Some(&base), &defaults, &keep.goal)?
                .ready()
                .is_ok()
        );

        let mut qc = Simulation::default();
        qc.apply(&base, None)?;
        let once = qc.apply(&rounded, None)?;
        assert_eq!(once["request_count"], 1);
        assert_eq!(once["insertions"], 0);
        let next = qc.apply(&revised, None)?;
        assert_eq!(next["request_count"], 1);
        assert_eq!(next["unchanged_outside_plan"], true);
        let mut restored = Simulation::restore(&qc.snapshot()?)?;
        let unchanged = restored.apply(&Tone::parse(revised.yaml()?.as_bytes())?, None)?;
        assert_eq!(unchanged["request_count"], 0);
        assert_eq!(unchanged["working_sha256"], next["working_sha256"]);
        Ok(())
    }

    #[test]
    fn shared_audition_checks_model_scope_limits_and_mixed_edits() -> Result<()> {
        let t=Tone::parse(br#"{"format":"rigzen.tone","version":1,"name":"Lantern","blocks":{"R1C2":{"id":1139},"R1C4":{"id":12025}}}"#)?;
        let first = "LEVEL [2] (dB)";
        let second = "LEVEL [10] (dB)";
        let data = discover(Some(12025), None)?;
        for i in INDICES {
            let c = &data["models"][0]["controls"][i];
            assert_eq!(c["working_level"]["key"], key(12025, i));
            assert_eq!(c["working_level"]["min"], -6);
            assert_eq!(c["working_level"]["max"], 0);
            assert_eq!(c["working_level"]["scenes"], false);
            assert_eq!(c["shared"], false);
        }
        let other = discover(Some(12033), None)?;
        assert!(
            other["models"][0]["controls"][2]
                .get("working_level")
                .is_none()
        );
        let cab =
            t.revise("R1C4", first, None, json!(-3))?
                .revise("R1C4", second, None, json!(-6))?;
        cab.require_device_controls()?;
        assert_eq!(
            cab.check()?["working_mic_levels"].as_array().unwrap().len(),
            2
        );
        assert!(cab.check_catalog(&[]).is_err());
        for outside in [-40., -6.01, 0.01, 6.] {
            let o = cab.revise("R1C4", first, None, json!(outside))?;
            assert!(o.require_device_controls().is_err());
            assert_eq!(o.check()?["offline_only"], true);
        }
        assert!(cab.revise("R1C4", second, Some('B'), json!(-5)).is_err());
        let mut sim = Simulation::default();
        sim.apply(&cab, None)?;
        let next = cab.revise("R1C4", first, None, json!(-4.5))?.revise(
            "R1C2",
            "GAIN",
            None,
            json!(3.75),
        )?;
        let update = sim.apply(&next, None)?;
        assert_eq!(update["request_count"], 2);
        assert_eq!(update["insertions"], 0);
        assert_eq!(sim.apply(&next, None)?["request_count"], 0);
        Ok(())
    }

    #[test]
    fn only_reviewed_cabinets_get_working_db_and_new_scopes_require_exact_previews() -> Result<()> {
        for id in [12025, 12033, 12036, 12079, 12081, 32078] {
            let tone = Tone::parse(&serde_json::to_vec(
                &json!({"format":"rigzen.tone","version":1,
                "name":"Pair","blocks":{"R1C1":{"id":id}}}),
            )?)?;
            let d = simulation::placement(&tone)?;
            let doc = discover(Some(id), None)?;
            for (i, point) in [(2, -3), (10, -6)] {
                let field = &doc["models"][0]["controls"][i];
                let target = tone.revise("R1C1", &key(id, i), None, json!(-4.25))?;
                if matches!(id, 12033 | 12079) {
                    assert!(target.require_device_controls().is_err());
                    assert!(field.get("working_level").is_none());
                    continue;
                }
                target.require_device_controls()?;
                assert!(target.check_catalog(&[]).is_err());
                let review = id != 12025;
                let level = &field["working_level"];
                assert_eq!(field["shared_write_observed"], true);
                assert_eq!(level["requires_exact_preview"], review);
                assert_eq!(level["hardware_range_verified"], false);
                assert_eq!(
                    level["observed_display_db"],
                    if review { Value::Null } else { json!(point) }
                );
                let delta = target.diff(Some(&tone), &d, &d)?;
                assert_eq!(delta.steps.len(), 1);
                assert_eq!(Tone::needs_mic_preview(&delta.report), review);
                assert!(!Tone::changes_mics(&delta.report));
                delta.steps[0].request(18, 'A')?;
                delta.steps[0].compare(&d.encode()?, &delta.goal.encode()?, &delta.goal)?;
                let again = target.diff(Some(&target), &d, &delta.goal)?;
                assert!(again.steps.is_empty() && !Tone::needs_mic_preview(&again.report));
                let restore = tone.diff(Some(&target), &d, &delta.goal)?;
                assert_eq!(Tone::needs_mic_preview(&restore.report), review);
                assert_eq!(restore.goal.encode()?, d.encode()?);
                let manual = tone
                    .revise("R1C1", &key(id, i), None, json!(-2.25))?
                    .resolve(&d)?;
                let conflict = target.diff(Some(&tone), &d, &manual)?;
                assert!(conflict.steps.is_empty() && conflict.ready().is_err());
                for outside in [-6.1, 0.1] {
                    assert!(
                        target
                            .revise("R1C1", &key(id, i), None, json!(outside))?
                            .require_device_controls()
                            .is_err()
                    );
                }
            }
        }
        Ok(())
    }

    #[test]
    fn manual_mic_adjustment_before_the_first_override_survives_other_edits() -> Result<()> {
        let base = Tone::parse(
            br#"format: rigzen.tone
version: 1
name: Soft Edge
blocks:
  R1C1: {id: 1139, controls: {GAIN: 3}}
  R1C3: {id: 12025}
  R1C5: {id: 12033}
"#,
        )?;
        let c = "LEVEL [10] (dB)";
        let defaults = simulation::placement(&base)?;
        let manual = base
            .revise("R1C3", c, None, json!(-4.5))?
            .resolve(&defaults)?;
        let amp = base.revise("R1C1", "GAIN", None, json!(4.0))?;
        let adjusted = amp.diff(Some(&base), &defaults, &manual)?;
        assert_eq!(adjusted.steps.len(), 1);
        assert_eq!(adjusted.report["changes"][0]["control"], "GAIN");
        assert_eq!(
            adjusted.report["pending_manual_changes"][0]["control"],
            "R1C3.LEVEL [10] (dB)"
        );
        let adopted = amp.revise("R1C3", c, None, json!(-4.5))?;
        let held = amp.diff(Some(&amp), &defaults, &adjusted.goal)?;
        assert_eq!(
            held.manual_revision(&amp, &defaults, &adjusted.goal)?
                .id()?,
            adopted.id()?
        );
        let outside = amp.revise("R1C3", c, None, json!(-9))?.resolve(&defaults)?;
        let out = amp.diff(Some(&amp), &defaults, &outside)?;
        assert!(out.manual_revision(&amp, &defaults, &outside).is_err());
        assert_eq!(
            adjusted.goal.encode()?,
            adopted.resolve(&defaults)?.encode()?
        );
        let adopt = adopted.diff(Some(&amp), &defaults, &adjusted.goal)?;
        assert!(adopt.steps.is_empty());
        assert_eq!(adopt.report["pending_manual_changes"], json!([]));
        let conflict =
            amp.revise("R1C3", c, None, json!(-2))?
                .diff(Some(&base), &defaults, &manual)?;
        assert!(conflict.steps.is_empty() && conflict.ready().is_err());
        let unsupported = base
            .revise("R1C5", c, None, json!(-4.5))?
            .resolve(&defaults)?;
        assert!(adopted.diff(Some(&base), &defaults, &unsupported).is_err());
        Ok(())
    }

    #[test]
    fn level_trial_is_reversible_and_cannot_include_other_edits() -> Result<()> {
        let base = Tone::parse(EXAMPLE.as_bytes())?;
        let a = base.revise("R1C3", "LEVEL [2] (dB)", None, json!(-3))?;
        let b = a.revise("R1C3", "LEVEL [10] (dB)", None, json!(-6))?;
        base.check_mic_revision(&b)?;
        b.check_mic_revision(&base)?;
        b.check_mic_revision(&b)?;
        assert!(base.check_mic_revision(&base).is_err());
        assert!(b.require_device_controls().is_err());
        for bad in [
            b.revise("R1C3", "HPF (Hz)", None, json!(90))?,
            b.revise("R1C3", "LEVEL [2] (dB)", None, json!(1))?,
            b.revise("R1C3", "bypass", None, json!(true))?,
            b.revise("R1C2", "GAIN", None, json!(4))?,
        ] {
            assert!(base.check_mic_revision(&bad).is_err());
        }
        let defaults = simulation::placement(&base)?;
        let original = base.resolve(&defaults)?;
        let change = b.diff(Some(&base), &defaults, &original)?;
        assert_eq!(change.steps.len(), 2);
        let undo = base.diff(Some(&b), &defaults, &change.goal)?;
        assert_eq!(undo.steps.len(), 2);
        assert_eq!(undo.goal.encode()?, original.encode()?);
        Ok(())
    }

    #[test]
    fn manual_conflict_and_unverified_scopes_do_not_produce_writes() -> Result<()> {
        let t = Tone::parse(EXAMPLE.as_bytes())?;
        let control = "LEVEL [2] (dB)";
        let defaults = simulation::placement(&t)?;
        for (at, scene, v) in [
            ("R1C3", None, json!(-40.01)),
            ("R1C3", None, json!(6.01)),
            ("R1C3", Some('C'), json!(-6)),
            ("R1C3", None, json!(true)),
            ("R1C2", None, json!(0)),
        ] {
            assert!(t.revise(at, control, scene, v).is_err());
        }
        let a = t.revise("R1C3", control, None, json!(-6))?;
        let manual = a
            .revise("R1C3", control, None, json!(-7))?
            .resolve(&defaults)?;
        let b = a.revise("R1C3", control, None, json!(-3))?;
        let conflict = b.diff(Some(&a), &defaults, &manual)?;
        assert!(conflict.steps.is_empty() && conflict.ready().is_err());
        assert_eq!(conflict.report["conflicts"][0]["working"], -7.);
        let mut assigned = defaults.clone();
        assigned.rows[0].cells[2].as_mut().unwrap().model.parameters[2].values =
            States::Scenes(BTreeMap::new());
        assert!(a.project_levels(&mut assigned).is_err());
        let mut other = defaults;
        other.firmware.modified = "5.0.0".into();
        assert!(a.project_levels(&mut other).is_err());
        Ok(())
    }
}
