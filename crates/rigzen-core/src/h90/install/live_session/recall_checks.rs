//! Re-encoding a program proves neither the working
//! precision after a selection nor the state of an unstored subdivision.
use super::*;

/// For this legacy scale, an integer can lose a bit after a normalized
/// position round trip. The calculation is a risk check, never an alternate
/// request, a prediction of the firmware, or a tolerance for readback.
pub(super) fn precision(t: &Target, value: f32) -> Option<Value> {
    if t.measured_time() {
        return timing::position_warning(t, value);
    }
    let domain = crate::h90::profile::LIVE.numeric(&t.algorithm, t.address[2])?;
    let risk = domain.position_rounding.as_ref()?;
    if t.control != domain.label
        || t.address[1] != 6
        || t.mode != "display"
        || (t.min, t.max) != (domain.min, domain.max)
        || value.fract() != 0.
        || !(t.min..=t.max).contains(&value)
    {
        return None;
    }
    let position = value / t.max;
    let scaled = position * t.max;
    (scaled != value).then(|| {
        let mut alternatives = Vec::new();
        for increment in [-1., 1.] {
            let mut v = value + increment;
            while (t.min..=t.max).contains(&v) {
                if v / t.max * t.max == v && t.validate_requested(f64::from(v)).is_ok() {
                    alternatives.push(json!({"operation":"change",
                        "changes":[{"side":t.side,"control":t.control,"value":v}]}));
                    break;
                }
                v += increment;
            }
        }
        // Distinguish an observed successful example from a neighbouring
        // integer that merely round trips mathematically. Neither replaces
        // the requested value or authorizes a change.
        let example = alternatives.iter().find(|r| {
            value == risk.failed
                && t.side == risk.observed_side
                && t.address[0] == u32::from(risk.observed_side == 'B')
                && r["changes"][0]["value"] == risk.exact_alternative
        });
        json!({
            "side":t.side, "control":t.control, "algorithm":t.algorithm,
            "check":"position_rounding", "requested":value, "position":position,
            "rescaled":scaled, "recall_verified":false,
            "alternative_requests":alternatives,"requires_new_audition":true,
            "prior_exact_example_request":example,"automatic_substitution":false,
            "known_nonexact_recall":value==risk.failed,"save_allowed":false
        })
    })
}

/// Reject new imports when the verified scale loses precision. Replaying
/// an old, independently captured failure never calls this guard.
pub(super) fn check_new_save(t: &Target, v: f32) -> Result<()> {
    let Some(warning) = precision(t, v) else {
        return Ok(());
    };
    if warning["check"] == "measured_position_mismatch" {
        anyhow::bail!(
            "{} {} at {v} recalled a different knob position. Restore the control before saving",
            t.algorithm,
            t.control
        );
    }
    anyhow::bail!(
        "{} {} {v} loses precision on the position scale. Audition a listed exact alternative before saving, or restore the control",
        t.algorithm,
        t.control
    )
}

/// A working time control with an independent scalar can have no saved
/// subdivision at all. Keep checking that field even when sync is off.
pub(super) fn subdivision(row: &Value) -> Option<Value> {
    (row["reason"] == "linked_time_or_rate"
        && row["tempo_sync"] == false
        && row["comparison"] == "exact"
        && row["saved"].is_number()
        && row["linked"]
            .as_object()
            .is_some_and(|v| !v.contains_key("subdivision")))
    .then(|| {
        let mut warning = json!({
            "side":row["side"], "control":row["control"], "algorithm":row["algorithm"],
            "check":"unstored_subdivision","tempo_sync":false,"recall_verified":false
        });
        // One re-selection differed and subsequent selections agreed. A
        // scalar edit cannot repair a property absent from the saved bytes.
        if row["algorithm"] == "VocalShift"
            && row["control"] == "Delay C"
            && row["address"][1] == 6
            && row["address"][2] == 14
        {
            warning["known_intermittent_recall"] = true.into();
            warning["automatic_trial"] = false.into();
            warning["saved_scalar"] = row["saved"].clone();
            warning["stored_correction_available"] = false.into();
            warning["requires_full_recall_comparison"] = true.into();
        }
        warning
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounding_advice_is_specific_to_the_bound_scale() {
        let mut target = Target {
            address: [1, 6, 7],
            side: 'B',
            algorithm: "Flanger".into(),
            control: "Speed Mod".into(),
            current: 60.,
            min: 0.,
            max: 99.,
            step: Some(1.),
            mode: "display".into(),
            position: None,
            default: None,
            points: None,
            unit: "raw".into(),
            draft_control: None,
        };
        let warning = precision(&target, 55.).unwrap();
        assert_eq!(
            warning["rescaled"].as_f64(),
            Some(f64::from(55_f32.next_up()))
        );
        assert_eq!(warning["recall_verified"], false);
        assert!(precision(&target, 54.).is_none());
        assert_eq!(
            warning["alternative_requests"][0]["changes"][0]["value"],
            54.
        );
        assert_eq!(warning["requested"], 55.);
        assert_eq!(
            warning["prior_exact_example_request"],
            warning["alternative_requests"][0]
        );
        assert_eq!(warning["automatic_substitution"], false);
        let mut opposite = target.clone();
        opposite.address[0] = 0;
        opposite.side = 'A';
        assert!(precision(&opposite, 55.).unwrap()["prior_exact_example_request"].is_null());
        assert!(check_new_save(&opposite, 55.).is_err());
        assert!(check_new_save(&target, 55.).is_err());
        check_new_save(&target, 54.).unwrap();
        for n in 0..=99 {
            let v = n as f32;
            let loses_precision = (v / 99.) * 99. != v;
            assert_eq!(precision(&target, v).is_some(), loses_precision);
            assert_eq!(check_new_save(&target, v).is_err(), loses_precision);
            if let Some(w) = precision(&target, v) {
                assert_eq!(w["save_allowed"], false);
                assert_eq!(w["known_nonexact_recall"], v == 55.);
                for alternate in w["alternative_requests"].as_array().unwrap() {
                    let value = alternate["changes"][0]["value"].as_f64().unwrap() as f32;
                    check_new_save(&target, value).unwrap();
                }
            }
        }
        target.algorithm = "Rotary".into();
        assert!(precision(&target, 55.).is_none());
        check_new_save(&target, 55.).unwrap();
    }

    #[test]
    fn unstored_time_advice_requires_an_explicit_comparison() {
        let row = json!({"side":"A","control":"Delay","algorithm":"Synthetic",
            "tempo_sync":false,"linked":{},"comparison":"exact","saved":34.,
            "reason":"linked_time_or_rate"});
        assert!(subdivision(&row).is_some());
        let mut affected = row.clone();
        affected["algorithm"] = "VocalShift".into();
        affected["control"] = "Delay C".into();
        affected["address"] = json!([0, 6, 14]);
        let warning = subdivision(&affected).unwrap();
        assert_eq!(warning["known_intermittent_recall"], true);
        assert_eq!(warning["automatic_trial"], false);
        assert_eq!(warning["stored_correction_available"], false);
        assert_eq!(warning["requires_full_recall_comparison"], true);
        assert_eq!(warning["recall_verified"], false);
        affected["address"][2] = json!(13);
        assert!(subdivision(&affected).unwrap()["automatic_trial"].is_null());
        affected["address"][2] = json!(14);
        affected["linked"]["subdivision"] = json!({"status":"exact"});
        assert!(subdivision(&affected).is_none());
        for (key, value) in [
            ("tempo_sync", json!(true)),
            ("linked", json!({"subdivision":0})),
            ("linked", Value::Null),
            ("comparison", json!("different")),
            ("saved", Value::Null),
        ] {
            let mut other = row.clone();
            other[key] = value;
            assert!(subdivision(&other).is_none());
        }
    }
}
