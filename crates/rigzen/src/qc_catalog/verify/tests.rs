use super::*;
use clap::Parser;

#[derive(Parser)]
struct Verify {
    #[command(flatten)]
    options: Options,
}

#[test]
fn factory_exchange_and_hidden_room_require_distinct_clean_trials() {
    let base = ["verify", "--capture", "blank", "--spare", "7"];
    for (flag, other) in [
        ("--mic-exchange", "--hidden-room"),
        ("--hidden-room", "--mic-exchange"),
    ] {
        let parse = |args: &[&str]| {
            Verify::try_parse_from(base.into_iter().chain([flag]).chain(args.iter().copied()))
        };
        assert!(parse(&[]).is_err());
        let o = parse(&["--id", "12003,12004"]).unwrap().options;
        assert!(!o.execute && o.mic_exchange != o.hidden_room);
        for arg in [
            other,
            "--hidden-effects",
            "--cabinet",
            "--mic-bypass",
            "--extended",
            "--execute",
            "--discard-existing",
        ] {
            assert!(parse(&["--id", "12003", arg]).is_err());
        }
        assert!(parse(&["--id", "12003", "--mic-map", "map"]).is_err());
        assert!(parse(&["--id", "12003", "--evidence", "old"]).is_err());
    }
}

#[test]
fn measured_mic_requires_prior_evidence_and_separate_scope() {
    let parse = |args: &[&str]| {
        Verify::try_parse_from(
            [
                "verify",
                "--capture",
                "clean",
                "--spare",
                "5",
                "--measured-mic-exchange",
                "--id",
                "12001",
            ]
            .into_iter()
            .chain(args.iter().copied()),
        )
    };
    assert!(parse(&[]).is_err());
    let options = parse(&["--evidence", "bypass", "--evidence", "cabinet"])
        .unwrap()
        .options;
    assert!(options.measured_mic_exchange && !options.execute);
    for flag in [
        "--mic-exchange",
        "--mic-bypass",
        "--hidden-room",
        "--extended",
        "--cabinet",
        "--discard-existing",
        "--execute",
    ] {
        assert!(parse(&["--evidence", "a", flag]).is_err());
    }
    for flag in [
        "--scene-batch",
        "--catalog",
        "--library",
        "--revision",
        "--restore-retained",
        "--mic-map",
    ] {
        assert!(parse(&["--evidence", "a", flag, "sync"]).is_err());
    }
}

#[test]
fn cabinet_is_an_explicit_clean_trial() {
    let base = ["verify", "--capture", "blank", "--spare", "7", "--cabinet"];
    let parse =
        |args: &[&str]| Verify::try_parse_from(base.into_iter().chain(args.iter().copied()));
    assert!(parse(&[]).is_err());
    let options = parse(&["--id", "12001,12025"]).unwrap().options;
    assert!(options.cabinet && !options.execute);
    assert_eq!(options.id, [12001, 12025]);
    for arg in [
        "--mic-bypass",
        "--inserted-bypass",
        "--extended",
        "--discard-existing",
        "--unverified",
        "--execute",
    ] {
        assert!(parse(&["--id", "12025", arg]).is_err());
    }
    assert!(parse(&["--id", "12025", "--per-model", "1"]).is_err());
}

#[test]
fn hidden_effects_have_their_own_clean_review() {
    let parse = |extra: &[&str]| {
        Verify::try_parse_from(
            [
                "verify",
                "--capture",
                "blank",
                "--spare",
                "7",
                "--hidden-effects",
            ]
            .into_iter()
            .chain(extra.iter().copied()),
        )
    };
    assert!(parse(&[]).is_err());
    let options = parse(&["--id", "6001,8016"]).unwrap().options;
    assert!(options.hidden_effects && !options.execute);
    for extra in [
        &["--cabinet"][..],
        &["--extended"],
        &["--discard-existing"],
        &["--scene-batch", "numeric"],
        &["--per-model", "1"],
        &["--evidence", "previous"],
        &["--execute"],
    ] {
        assert!(parse(&[&["--id", "6001"][..], extra].concat()).is_err());
    }
}

#[test]
fn inserted_and_measured_scene_trials_are_explicit() {
    let base = ["verify", "--capture", "blank", "--spare", "7", "--id", "37"];
    let parse =
        |flags: &[&str]| Verify::try_parse_from(base.into_iter().chain(flags.iter().copied()));
    assert!(
        parse(&["--inserted-bypass"])
            .unwrap()
            .options
            .inserted_bypass
    );
    for arg in [
        "--discard-existing",
        "--mic-bypass",
        "--extended",
        "--execute",
    ] {
        assert!(parse(&["--inserted-bypass", arg]).is_err());
    }
    for kind in [
        "shared-bypass",
        "shared",
        "activated",
        "sync",
        "sync-group",
        "parent-switch",
        "alternate-parent",
        "fixed-parents",
        "cabinet-phi",
        "hidden-room",
        "hidden-effects",
    ] {
        assert!(parse(&["--scene-batch", kind]).is_err());
        assert!(parse(&["--scene-batch", kind, "--evidence", "shared"]).is_ok());
        for flag in ["--library", "--catalog", "--revision", "--restore-retained"] {
            assert!(
                parse(&[
                    "--scene-batch",
                    kind,
                    "--evidence",
                    "shared",
                    flag,
                    "ignored"
                ])
                .is_err(),
                "{flag}"
            );
        }
        assert!(
            parse(&[
                "--scene-batch",
                kind,
                "--evidence",
                "shared",
                "--inserted-bypass"
            ])
            .is_err()
        );
    }
}

#[test]
fn bypass_only_has_its_own_scope() {
    let args = [
        "verify",
        "--capture",
        "blank",
        "--spare",
        "7",
        "--bypass-only",
    ];
    let parse =
        |other: &[&str]| Verify::try_parse_from(args.into_iter().chain(other.iter().copied()));
    assert!(parse(&[]).is_err());
    assert!(parse(&["--id", "5007"]).unwrap().options.bypass_only);
    for incompatible in [
        &["--unverified"][..],
        &["--mic-bypass"],
        &["--cabinet"],
        &["--inserted-bypass"],
        &["--extended"],
        &["--clear-only"],
        &["--per-model", "1"],
        &["--scene-batch", "numeric"],
        &["--discard-existing"],
        &["--evidence", "prior"],
    ] {
        assert!(parse(&[&["--id", "5007"][..], incompatible].concat()).is_err());
    }
}

#[test]
fn scene_bypass_is_separate_from_shared_bypass_and_ordinary_scene_groups() {
    let args = [
        "verify",
        "--capture",
        "blank",
        "--spare",
        "7",
        "--scene-batch",
        "bypass",
    ];
    let parse =
        |extra: &[&str]| Verify::try_parse_from(args.into_iter().chain(extra.iter().copied()));
    assert!(parse(&[]).is_err());
    let options = parse(&["--id", "5007,4000,4001"]).unwrap().options;
    assert_eq!(options.scene_batch.as_deref(), Some("bypass"));
    assert_eq!(options.id, [5007, 4000, 4001]);
    assert!(!options.bypass_only && !options.execute);
    for extra in [
        "--bypass-only",
        "--mic-bypass",
        "--cabinet",
        "--discard-existing",
        "--unverified",
        "--execute",
    ] {
        assert!(parse(&["--id", "5007", extra]).is_err());
    }
}

#[test]
fn measured_scene_batch_is_separate_and_requires_shared_proof() {
    let args = [
        "verify",
        "--capture",
        "blank",
        "--spare",
        "7",
        "--scene-batch",
        "measured",
        "--id",
        "1",
    ];
    assert!(Verify::try_parse_from(args).is_err());
    let parse = |extra: &[&str]| {
        Verify::try_parse_from(
            args.into_iter()
                .chain(["--evidence", "numeric"])
                .chain(extra.iter().copied()),
        )
    };
    assert_eq!(
        parse(&[]).unwrap().options.scene_batch.as_deref(),
        Some("measured")
    );
    assert!(parse(&["--unverified"]).is_err());
    assert!(parse(&["--scene-key", "Tone"]).is_err());
    assert!(parse(&["--discard-existing"]).is_err());
}

#[test]
fn dependent_scene_batch_needs_evidence_and_separate_approval() {
    let parse = |extras: &[&str]| {
        Verify::try_parse_from(
            [
                "verify",
                "--capture",
                "blank",
                "--spare",
                "7",
                "--scene-batch",
                "dependent",
                "--id",
                "1",
            ]
            .into_iter()
            .chain(extras.iter().copied()),
        )
    };
    assert!(parse(&[]).is_err());
    let valid = parse(&["--evidence", "shared"]).unwrap().options;
    assert_eq!(valid.scene_batch.as_deref(), Some("dependent"));
    assert!(!valid.execute);
    for option in [
        &["--extended"][..],
        &["--unverified"],
        &["--scene-key", "GAIN"],
        &["--coupled-selector", "VOICING"],
        &["--discard-existing"],
        &["--clear-only"],
        &["--execute"],
    ] {
        assert!(parse(&[&["--evidence", "shared"][..], option].concat()).is_err());
    }
}

#[test]
fn scene_batch_is_an_explicit_isolated_trial() {
    let parse = |more: &[&str]| {
        Verify::try_parse_from(
            [
                "verify",
                "--capture",
                "blank",
                "--spare",
                "7",
                "--scene-batch",
                "all",
            ]
            .into_iter()
            .chain(more.iter().copied()),
        )
    };
    let ok = parse(&["--id", "1,2"]).unwrap().options;
    assert!(!ok.execute);
    assert_eq!(ok.id, [1, 2]);
    assert!(parse(&[]).is_err());
    for extra in [
        "--extended",
        "--discard-existing",
        "--unverified",
        "--execute",
    ] {
        assert!(parse(&["--id", "1", extra]).is_err());
    }
    assert!(parse(&["--id", "1", "--scene-key", "GAIN"]).is_err());
    assert!(parse(&["--id", "1", "--looper-menu", "PRE ROLL"]).is_err());
}

#[test]
fn coupled_selector_has_a_separate_review_and_no_discard_or_batch_mode() {
    let parse = |args: &[&str]| {
        Verify::try_parse_from(
            [
                "verify",
                "--capture",
                "blank",
                "--spare",
                "8",
                "--coupled-selector",
            ]
            .into_iter()
            .chain(args.iter().copied()),
        )
    };
    for selector in ["VOICING", "MIDI CH"] {
        let valid = parse(&[selector, "--id", "18012"]).unwrap().options;
        assert_eq!(valid.coupled_selector.as_deref(), Some(selector));
        assert!(!valid.execute);
    }
    assert!(parse(&["VOICING"]).is_err());
    assert!(parse(&["VOICING", "--id", "18012", "--restore-retained", "prior"]).is_ok());
    assert!(parse(&["VOICING", "--id", "18012", "--restore-retained"]).is_err());
    assert!(parse(&["V1 ACTIVE", "--id", "18012"]).is_err());
    for option in [
        &["--extended"][..],
        &["--looper-menu", "PRE ROLL"],
        &["--scene-batch", "all"],
        &["--scene-key", "GAIN"],
        &["--evidence", "old"],
        &["--discard-existing"],
        &["--execute"],
        &["--coupled-selector", "MIDI CH"],
    ] {
        assert!(parse(&[&["VOICING", "--id", "18012"][..], option].concat()).is_err());
    }
}

#[test]
fn looper_menu_requires_an_explicit_id_and_a_separate_approval() {
    // Parse only. No archive is opened and no command is run.
    let args = [
        "verify",
        "--capture",
        "blank",
        "--spare",
        "7",
        "--looper-menu",
        "RECORD MODE",
    ];
    assert!(Verify::try_parse_from(args).is_err());
    let parse = |extras: &[&str]| {
        Verify::try_parse_from(
            args.into_iter()
                .chain(["--id", "27000"])
                .chain(extras.iter().copied()),
        )
    };
    let valid = parse(&[]).unwrap().options;
    assert_eq!(valid.looper_menu.as_deref(), Some("RECORD MODE"));
    assert!(!valid.execute);
    for other in [
        &["--extended"][..],
        &["--unverified"],
        &["--per-model", "1"],
        &["--evidence", "earlier"],
        &["--tone", "tone.yaml"],
        &["--structure", "remove"],
        &["--mic-map", "map.yaml"],
        &["--scene-key", "RECORD MODE"],
        &["--discard-existing"],
        &["--clear-only"],
        &["--looper-menu", "PUNCH MODE"],
        &["--execute"],
        &["--approve", "old"],
    ] {
        assert!(
            parse(other).is_err(),
            "accepted conflicting option {other:?}"
        );
    }
}

#[test]
fn two_switch_trials_require_one_kind_and_prior_evidence() {
    let args = ["verify", "--capture", "test", "--spare", "7", "--id", "37"];
    for (mode, other) in [
        ("--two-switch-shared", "--two-switch-scene"),
        ("--two-switch-scene", "--two-switch-shared"),
    ] {
        let parse = |extras: &[&str]| {
            Verify::try_parse_from(
                args.into_iter()
                    .chain([mode, "Note"])
                    .chain(extras.iter().copied()),
            )
        };
        assert!(parse(&[]).is_err());
        assert!(!parse(&["--evidence", "prior"]).unwrap().options.execute);
        for extras in [
            &[other, "Time"][..],
            &["--scene-batch", "activated"],
            &["--inserted-bypass"],
            &["--cabinet"],
            &["--extended"],
            &["--execute"],
            &["--unverified"],
            &["--discard-existing"],
        ] {
            assert!(parse(&[&["--evidence", "prior"][..], extras].concat()).is_err());
        }
    }
}
