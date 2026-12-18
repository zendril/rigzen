//! Recreate legacy private evidence using the pre-v6 three-event measurement
//! format. These records never represent an active-mode verification.
use super::*;
use crate::qc::{
    Catalog,
    preset::Preset,
    source::{
        repository::tests::{extended_catalog, verification_catalog},
        tests::neutral_grid,
    },
};

fn original(catalog: &[u8]) -> Result<VacantGrid> {
    let mut listing = vec![10, 5];
    listing.extend_from_slice(b"local");
    for _ in 0..256 {
        listing.extend_from_slice(&[58, 0]);
    }
    let mut grid = Preset::decode(neutral_grid()?.as_slice())?;
    grid.name.clear();
    VacantGrid::example(1, 7, false, listing, catalog, grid.encode_to_vec())
}

#[test]
fn archived_scalar_journals_keep_their_versions_without_authorizing_gate_writes() -> Result<()> {
    let active = VerificationPlan::extended(
        original(&extended_catalog())?,
        8,
        &[37],
        0,
        Isolation::default(),
    )?;
    for version in 1..=5 {
        let repo = if version == 5 {
            extended_catalog()
        } else {
            verification_catalog()
        };
        let old = VerificationPlan::for_schema(
            original(&repo)?,
            8,
            &[37],
            0,
            false,
            Isolation::default(),
            version,
        )?;
        assert_ne!(old.approval, active.approval);
        assert!(old.review().get("max_gate_activations").is_none());
        let trial = &old.trials[0];
        assert_eq!(old.review()["max_parameter_writes"], 2 * trial.probes.len());
        let mut grid = Preset::decode(old.source.working_grid())?;
        grid.chains[2].models[0] = rehearse::synthetic(trial);
        let grid = grid.encode_to_vec();
        let hash = digest(&grid);
        let mut events = vec![
            json!({"observed":"before","sha256":digest(old.source.working_grid())}),
            json!({"intent":"insert","model":37,"position":7,"before":digest(old.source.working_grid())}),
            json!({"observed":"insertion_readback","model":37,"sha256":hash}),
        ];
        for p in &trial.probes {
            let probe = serde_json::to_value(p)?;
            assert!(probe.get("gate").is_none());
            assert_eq!(probe.get("extended").is_some(), version == 5);
            let (from, edited) = compare::scalar(&grid, 37, p.index, p.target)?;
            events.extend([
                json!({"intent":"probe","model":37,"probe":probe,"from_bits":from.to_bits()}),
                json!({"intent":"restore","model":37,"index":p.index,"observed_sha256":digest(&edited)}),
                json!({"verified":"shared_scalar","model":37,"probe":probe,"insertion_bits":from.to_bits(),"restored_sha256":hash}),
            ]);
        }
        events.extend([
            json!({"verified":"model","model":37,"tested":trial.probes.len()}),
            json!({"intent":"select_verified_blank","from_sha256":hash,"position":8,"dirty":true}),
            json!({"observed":"clean_blank","position":8,"sha256":digest(old.source.working_grid())}),
        ]);
        let mut log = vec![];
        for (index, mut event) in events.into_iter().enumerate() {
            event["sequence"] = (index + 1).into();
            serde_json::to_writer(&mut log, &event)?;
            log.push(b'\n');
        }
        let catalog = Catalog::from_target(&repo)?.with_trials(
            original(&repo)?,
            &serde_json::to_vec(old.review())?,
            &log,
            |n| {
                assert_eq!(n, 3);
                Ok(grid.clone())
            },
        )?;
        assert_eq!(
            catalog.summary()["isolated_tests"]["shared_parameters_verified"],
            trial.probes.len()
        );
        assert!(old.approve(&active.approval).is_err());
    }
    Ok(())
}
