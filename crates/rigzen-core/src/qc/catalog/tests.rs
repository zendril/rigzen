use super::*;

const DB: Range = Range {
    name: "LEVEL",
    unit: "dB",
    min: -12.,
    max: 12.,
    skew: 1.,
    linear_points: None,
    step_size: None,
};

#[test]
fn standard_scales_round_trip_endpoints_and_center() {
    for (skew, midpoint) in [(1., 0.5), (2., 0.25)] {
        let scale = Range { skew, ..DB };
        for (value, raw) in [(-12., 0.), (0., midpoint), (12., 1.)] {
            assert!(scale.accepts(value, "dB"));
            assert_eq!(scale.normalize(value), Some(raw));
            assert_eq!(scale.display(raw), Some(value));
        }
        assert!(!scale.accepts(0., "%"));
        for x in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -12.01, 12.01] {
            assert!(!scale.accepts(x, "dB"));
            assert_eq!(scale.normalize(x), None);
            assert_eq!(scale.display(x), None);
        }
    }
}

#[test]
fn explicit_decimal_step_applies_to_authored_values_only() {
    let scale = Range {
        step_size: Some(0.1),
        ..DB
    };
    for value in [-12., -11.9, -0.3, 0., 0.1, 11.9, 12.] {
        assert!(scale.accepts(value, "dB"));
    }
    for value in [-11.95, -0.300001, 0.00001, 12.00001] {
        assert!(!scale.accepts(value, "dB"));
    }
    // A manual value must round-trip even if it falls between input steps.
    let raw = 0.5123457f32;
    let value = scale.display(raw.into()).unwrap();
    assert!(!scale.accepts(value, "dB"));
    assert_eq!(scale.normalize(value).unwrap() as f32, raw);
}

#[test]
fn invalid_scales_fail_both_ways() {
    for scale in [
        Range { min: 12., ..DB },
        Range { min: 13., ..DB },
        Range {
            min: f64::NEG_INFINITY,
            ..DB
        },
        Range {
            max: f64::NAN,
            ..DB
        },
        Range {
            min: -f64::MAX,
            max: f64::MAX,
            ..DB
        },
        Range { unit: "", ..DB },
        Range { skew: -1., ..DB },
        Range { skew: 0., ..DB },
        Range {
            skew: f64::NAN,
            ..DB
        },
        Range {
            skew: f64::INFINITY,
            ..DB
        },
        Range {
            step_size: Some(0.),
            ..DB
        },
        Range {
            step_size: Some(-1.),
            ..DB
        },
        Range {
            step_size: Some(5.),
            ..DB
        },
        Range {
            step_size: Some(f64::NAN),
            ..DB
        },
    ] {
        assert!(!scale.accepts(0., "dB"));
        assert_eq!(scale.normalize(0.), None);
        assert_eq!(scale.display(0.5), None);
    }
}

#[test]
fn point_table_uses_one_interpolation_in_either_direction() {
    let scale = Range {
        linear_points: Some(&[[-12., 0.], [0., 0.25], [12., 1.]]),
        ..DB
    };
    for (value, raw) in [(-12., 0.), (-6., 0.125), (0., 0.25), (6., 0.625), (12., 1.)] {
        assert_eq!(scale.normalize(value), Some(raw));
        assert_eq!(scale.display(raw), Some(value));
    }
    for x in [-13., 13., f64::NAN, f64::INFINITY] {
        assert_eq!(scale.normalize(x), None);
        assert_eq!(scale.display(x), None);
    }
    let partial = Range {
        linear_points: Some(&[[-12., 0.1], [12., 0.9]]),
        ..DB
    };
    assert_eq!(partial.display(0.), None);
    assert_eq!(partial.display(1.), None);
    assert_eq!(partial.normalize(12.), Some(0.9));
    assert!(!Range { skew: 2., ..scale }.valid());
}

#[test]
fn malformed_tables_fail_even_at_an_exact_point() {
    let invalid: &[&[[f64; 2]]] = &[
        &[],
        &[[-12., 0.]],
        &[[-12., 0.], [0., 0.5], [0., 0.75], [12., 1.]],
        &[[-12., 0.], [0., 0.5], [12., 0.5]],
        &[[-12., 0.], [8., 0.25], [7., 0.5], [12., 1.]],
        &[[-12., 0.], [0., 0.5], [12., 0.25]],
        &[[-12., 0.], [f64::NAN, 0.5], [12., 1.]],
        &[[-12., 0.], [12., f64::INFINITY]],
        &[[-12., 0.], [12., 1.01]],
        &[[-12., 0.], [13., 1.]],
    ];
    for points in invalid {
        let scale = Scale {
            linear_points: Some(points),
            ..DB
        };
        assert_eq!(scale.normalize(-12.), None);
        assert_eq!(scale.display(0.), None);
    }
}

#[test]
fn constants_require_a_reviewed_token_and_firmware() {
    assert_eq!(constant("4.1.0", "LIN_SKEW"), Some(1.));
    assert_eq!(constant("4.1.0", "MAX_MIXER_DB"), Some(12.));
    assert_eq!(constant("4.1.0", "MAX_CABSIM_DB"), Some(6.));
    assert_eq!(constant("4.1.0", "UNKNOWN"), None);
    assert_eq!(constant("4.1", "LIN_SKEW"), None);
    assert_eq!(constant("4.2.0", "MAX_CABSIM_DB"), None);
}
