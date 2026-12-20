use super::*;
use clap::Parser;

#[derive(Parser)]
struct Verify {
    #[command(flatten)]
    options: Options,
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
