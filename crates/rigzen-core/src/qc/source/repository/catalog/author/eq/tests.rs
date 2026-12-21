use super::super::*;
use crate::{
    qc::source::repository::{
        Measurement,
        tests::{parametric_xml, synthetic_repo},
    },
    tone::{Draft, catalog_session},
};

const GAIN: &str = "1 GAIN (dB)";

#[test]
fn parametric_band_gains_roundtrip_every_display_step() -> Result<()> {
    for (id, bands) in [(4000, 8), (4001, 3)] {
        let book = Catalog::from_target(&synthetic_repo(&parametric_xml(id, bands)))?;
        let row = &book.tone_models(Some(id))?["models"][0];
        assert_eq!(row["catalog_session"]["requires_model_trial"], true);
        let trial = book.trial(id)?;
        let scope = book.session_controls(&trial)?;
        for band in 0..bands {
            let field = &row["controls"][band];
            let key = format!("{} GAIN (dB)", band + 1);
            assert_eq!(field["key"], key);
            assert_eq!(field["index"], 5 * band);
            assert_eq!(field["catalog_default"], "0.0");
            assert_eq!(field["scenes"], false);
            assert_eq!(
                field["domain"],
                json!({"kind":"continuous","min":-12.0,"max":12.0,
                "integer":false,"steps":241,"unit":"dB","increment":0.1,"curve":"power","skew":1.0})
            );
            let probe = &trial.probes[band];
            assert_eq!(probe.key, key);
            assert_eq!(probe.expected, 0.5);
            assert_eq!(probe.display, -0.1);
        }
        let scale = &scope.numeric[GAIN];
        for tenth in -120..=120 {
            let value = f64::from(tenth) / 10.;
            let requested =
                book.requested_trial(id, &[(GAIN.into(), json!(value))].into(), None)?;
            let raw = requested.probes[0].target;
            assert_eq!(raw, (tenth + 120) as f32 / 240.);
            assert_eq!(scale.display(raw), Some(value));
            let step = scale.measured_step(raw)?;
            book.requested_trial(id, &[(GAIN.into(), step)].into(), None)?;
        }
        assert_eq!(scale.display(0.501), None);
        assert!(scale.measured_step(0.501).is_err());
        let draft = Draft::parse(
            format!(
                "format: rigzen.tone\nversion: 1\nname: Test\nblocks:\n  R1C1:\n    id: {id}\n"
            )
            .as_bytes(),
            &book,
        )?;
        let revised = draft.revise(&book, "R1C1", GAIN, None, json!(-1.4))?;
        let raw = revised.check()?["signal_chain"][0]["estimated_positions"][GAIN]
            .as_f64()
            .unwrap();
        assert!((raw - 106. / 240.).abs() < 1e-6);
        for value in [
            json!(-12.1),
            json!(12.1),
            json!(-0.01),
            json!(1.25),
            json!(true),
            json!("2"),
        ] {
            assert!(
                draft
                    .revise(&book, "R1C1", GAIN, None, value.clone())
                    .is_err()
            );
            assert!(
                book.requested_trial(id, &[(GAIN.into(), value)].into(), None)
                    .is_err()
            );
        }
    }
    Ok(())
}

#[test]
fn parametric_symbols_require_the_exact_block_and_declaration() -> Result<()> {
    let xml = parametric_xml(4001, 3);
    for drift in [
        xml.replace("Parametric-3", "Other"),
        xml.replace("MIN_EQ_DB", "MIN"),
        xml.replace("MAX_EQ_DB", "12.0"),
        xml.replace("steps=\"241\"", "steps=\"240\""),
        xml.replace("units=\"dB\"", "units=\"Hz\""),
        xml.replace("1 GAIN", "1 LEVEL"),
        xml.replace("defaultValue=\"0.0\"", "defaultValue=\"1.0\""),
        xml.replace("steps=\"241\"", "skew=\"2\" steps=\"241\""),
        xml.replace("max=\"MAX_EQ_DB\"", "hidden=\"true\" max=\"MAX_EQ_DB\""),
        xml.replace("id=\"4\"", "id=\"5\""),
        parametric_xml(4001, 8),
    ] {
        let book = Catalog::from_target(&synthetic_repo(&drift))?;
        assert!(
            book.spec(4001)?
                .fields
                .unwrap()
                .iter()
                .all(|f| f.index != 0)
        );
        assert!(book.trial(4001)?.probes.iter().all(|p| p.index != 0));
    }
    let other = Catalog::from_target(&synthetic_repo(&parametric_xml(4099, 3)))?;
    assert_eq!(other.trial(4099)?.probes.len(), 1);
    let global = parametric_xml(4004, 3)
        .replace("Parametric-3", "Output Equalizer")
        .replace("MIN_EQ_DB", "-12")
        .replace("MAX_EQ_DB", "12");
    assert!(
        Catalog::from_target(&synthetic_repo(&global))?
            .trial(4004)
            .is_err()
    );
    assert!(
        Catalog::import(&synthetic_repo(&xml), "4.1.1")?
            .trial(4001)
            .is_err()
    );
    Ok(())
}

#[test]
fn parametric_session_requires_per_band_shared_and_scene_receipts() -> Result<()> {
    let mut book = Catalog::from_target(&synthetic_repo(&parametric_xml(4001, 3)))?;
    let digest = book.target_sha()?;
    let device = crate::digest(b"synthetic parametric test");
    let trial = book.trial(4001)?;
    for verified in [15, 0] {
        let mut m = Measurement::default();
        for p in &trial.probes {
            m.defaults.insert(
                p.key.clone(),
                json!({"index":p.index,"insertion_normalized":p.expected}),
            );
            if p.index == verified {
                m.settings.insert(
                    p.key.clone(),
                    json!({"index":p.index,"tested_normalized":p.target}),
                );
            }
        }
        book.add_observations(&digest, &device, [(4001, m)].into())?;
        let pending = book.unverified_numeric_keys(4001)?;
        assert_eq!(pending.contains(&GAIN.to_owned()), verified != 0);
        assert_eq!(
            book.session_summary(4001, true)?["pending_band_gain_keys"],
            json!(pending)
        );
        let report = book.regression(1, true)?;
        assert_eq!(
            report["numeric_coverage"]["pending_band_gains"],
            pending.len()
        );
        let initial = Draft::parse(
            br#"{"format":"rigzen.tone","version":1,"name":"Test","blocks":{"R1C1":{"id":4001}}}"#,
            &book,
        )?;
        let revised = initial.revise(&book, "R1C1", GAIN, None, json!(-1.4))?;
        let check = catalog_session::rehearse(&book, &initial, &revised);
        if verified == 15 {
            assert!(check.is_err());
            continue;
        }
        let check = check?;
        assert_eq!(check["revision_requests"], 1);
        assert_eq!(check["repeat_requests"], 0);
        assert_eq!(check["device_writes"], 0);
        assert_eq!(book.session_summary(4001, true)?["scene_numeric"], 0);
    }
    book.record_scene_trial(&digest, &device, 4001, 0)?;
    assert_eq!(
        book.session_summary(4001, true)?["scene_numeric_keys"],
        json!([GAIN])
    );
    Ok(())
}
