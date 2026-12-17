//! Optional simulation-only projection. Exact native fields in independent
//! sources, settings replay permissions and historical captures stay intact.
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
    pub(super) fn offline_levels(&self) -> impl Iterator<Item = (&str, u32, usize, Range, &Value)> {
        self.0.blocks.iter().flat_map(|(at, b)| {
            b.controls.iter().filter_map(move |(name, v)| {
                let (i, scale) = find(b.id, name)?;
                Some((at.as_str(), b.id, i, scale, v))
            })
        })
    }

    pub(super) fn project_levels(&self, grid: &mut Definition) -> Result<()> {
        for (at, id, i, scale, v) in self.offline_levels() {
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
        let fields = self.offline_levels().map(|(at,id,i,_,v)| {
            json!({"at":at,"control":key(id,i),"value":v,"unit":"dB","status":"offline_candidate","hardware_verified":false})
        }).collect::<Vec<_>>();
        if !fields.is_empty() {
            result["offline_only"] = true.into();
            result["offline_controls"] = json!(fields);
            result["device_write_allowed"] = false.into();
        }
    }

    /// Refuse unverified conversions before *any* hardware observation,
    /// placement, session update or save, including a mixed document.
    pub fn require_device_controls(&self) -> Result<()> {
        ensure!(
            self.microphones().next().is_none(),
            "microphone selectors are dependencies only. No QC access"
        );
        ensure!(
            self.offline_levels().next().is_none(),
            "cabinet microphone dB controls are offline candidates only. No QC access"
        );
        Ok(())
    }

    /// Validate both levels and selector dependencies against the archived
    /// declaration, once per distinct cabinet, without trusting its defaults.
    pub fn check_catalog(&self, catalog: &[u8]) -> Result<()> {
        let ids = self
            .offline_levels()
            .map(|(_, id, ..)| id)
            .chain(self.microphones().map(|(_, id, ..)| id))
            .collect::<BTreeSet<_>>();
        if ids.is_empty() {
            return Ok(());
        }
        let repo = crate::qc::source::repository::Repository::read(catalog);
        for id in ids {
            let target = &repo.discover(Some(id))?["models"][0];
            for (_, m, i, scale, _) in self.offline_levels() {
                ensure!(
                    m != id || compatible(target, i, scale),
                    "unverified target microphone scale for model {id} control {i}"
                );
            }
            for (_, m, i, _) in self.microphones() {
                ensure!(
                    m != id || mics::compatible(target, i),
                    "incompatible microphone selector on model {id} control {i}"
                );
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
