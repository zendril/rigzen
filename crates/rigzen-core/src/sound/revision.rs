//! Decide who owns one setting after device-specific decoding and quantization.
//! A first request has no previous intent, so drift checks remain the
//! responsibility of the adapter that supplied its starting observation.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Decision {
    Matched,
    Apply,
    Preserve,
    Conflict,
}

pub(crate) fn compare<T: PartialEq>(previous: Option<&T>, working: &T, requested: &T) -> Decision {
    if requested == working {
        Decision::Matched
    } else if previous == Some(requested) {
        Decision::Preserve
    } else if previous.is_some_and(|value| value != working) {
        Decision::Conflict
    } else {
        Decision::Apply
    }
}

#[test]
fn intent_and_observation_cover_all_three_way_cases() {
    use Decision::*;
    for (prior, seen, goal, expected) in [
        (None, 1, 1, Matched),
        (None, 1, 2, Apply),
        (Some(1), 1, 1, Matched),
        (Some(1), 1, 2, Apply),
        (Some(1), 2, 2, Matched),
        (Some(1), 2, 1, Preserve),
        (Some(1), 2, 3, Conflict),
    ] {
        assert_eq!(compare(prior.as_ref(), &seen, &goal), expected);
    }
}
