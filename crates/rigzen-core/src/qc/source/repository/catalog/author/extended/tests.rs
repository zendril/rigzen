use super::*;
use crate::{
    qc::source::repository::{Measurement, tests::extended_catalog},
    tone::{Draft, catalog_session},
};

fn source(c: &Catalog) -> Result<Draft> {
    Draft::parse(
        br#"{"format":"rigzen.tone","version":1,"name":"Echo","blocks":{"R1C1":{"id":37}}}"#,
        c,
    )
}

fn evidence(c: &mut Catalog, keys: &[&str]) -> Result<()> {
    let settings = c
        .extended_trial(37)?
        .probes
        .into_iter()
        .filter(|p| keys.contains(&p.key.as_str()))
        .map(|p| {
            (
                p.key.clone(),
                json!({"index":p.index,"tested_display":p.tested_value(),
            "tested_normalized":p.target,"insertion_normalized":p.expected}),
            )
        })
        .collect();
    let target = c.target_sha()?;
    c.add_observations(
        &target,
        &crate::digest(b"isolated synthetic QC"),
        [(
            37,
            Measurement {
                settings,
                ..Default::default()
            },
        )]
        .into(),
    )
}

#[test]
fn choice_steps_require_exact_labels_bits_and_independent_receipts() -> Result<()> {
    let mut c = Catalog::from_target(&extended_catalog())?;
    let trial = c.extended_trial(37)?;
    assert_eq!(trial.probes.len(), 3);
    assert!(c.trial(37)?.probes.is_empty());
    let choice = trial.probes.iter().find(|p| p.key == "Note").unwrap();
    let ext = choice.extended.as_ref().unwrap();
    assert_eq!(choice.expected, 0.5);
    assert_eq!(choice.tested_value(), "1/8");
    assert_eq!(ext.encode(&json!("1/2"))?, 1.);
    assert!(ext.encode(&json!(9)).is_err());
    assert!(ext.encode(&json!("1/2 ")).is_err());
    let fraction = f32::from_bits(0.5f32.to_bits() + 1);
    assert!(!choice.matches_insertion(fraction));
    assert!(ext.decode(fraction).is_none());
    let draft = source(&c)?;
    let edit = draft.revise(&c, "R1C1", "Note", None, json!("1/2"))?;
    assert!(catalog_session::rehearse(&c, &draft, &edit).is_err());
    evidence(&mut c, &["Note"])?;
    assert_eq!(c.session_summary(37, true)?["shared_extended"], 0);
    assert!(catalog_session::rehearse(&c, &draft, &edit).is_err());
    evidence(&mut c, &["Sync", "Time (ms)"])?;
    let detail = c.session_summary(37, true)?;
    assert_eq!(detail["shared_extended"], 3);
    assert_eq!(detail["shared_numeric"], 0);
    assert_eq!(detail["scene_numeric"], 0);
    let report = catalog_session::rehearse(&c, &draft, &edit)?;
    assert_eq!(report["revision_requests"], 2);
    assert_eq!(report["repeat_requests"], 0);
    assert_eq!(report["hardware_verified"], false);
    assert!(edit.revise(&c, "R1C1", "Sync", None, json!(false)).is_err());
    let time = draft.revise(&c, "R1C1", "Time (ms)", None, json!(550))?;
    assert_eq!(
        catalog_session::rehearse(&c, &draft, &time)?["revision_requests"],
        1
    );
    assert!(
        draft
            .revise(&c, "R1C1", "Time (ms)", None, json!(1100))
            .is_err()
    );
    assert!(draft.revise(&c, "R1C1", "Sync", None, json!(1)).is_err());
    Ok(())
}
