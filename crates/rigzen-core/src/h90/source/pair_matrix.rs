//! Optional offline Cartesian-pair regression. Existing mappings are preferred.
//! Only an explicit, validated copy may fill a missing opposite side.
use super::*;

impl NativeLibrary {
    fn pairing_choices(&self, side: char) -> BTreeMap<&str, Value> {
        self.examples
            .iter()
            .filter_map(|(name, examples)| {
                let mut bank = json!({"algorithm":name});
                if !examples.iter().any(|e| e.usable(side)) {
                    let ex = examples.iter().find(|e| {
                        e.reference.side != side && e.without_controllers(name).is_ok()
                    })?;
                    bank["reference"] = json!({"without_controllers":ex.reference});
                }
                Some((name.as_str(), bank))
            })
            .collect()
    }

    /// One checked source per algorithm and side. This does not test
    /// physical routing, controller response or the programs on the device.
    pub fn pair_matrix(&self, expected: Option<usize>) -> Result<Value> {
        let a = self.pairing_choices('A');
        let b = self.pairing_choices('B');
        ensure!(
            !a.is_empty() && !b.is_empty(),
            "no pair of H90 library examples"
        );
        if let Some(n) = expected {
            ensure!(
                a.len() == n && b.len() == n && a.keys().eq(b.keys()),
                "expected {n} algorithms on both sides, found {} on A and {} on B",
                a.len(),
                b.len()
            );
        }
        let mut pairs = 0usize;
        let mut detached = 0usize;
        let mut portable = 0usize;
        let edits =
            Adjustment::parse_list(br#"[{"at":"layout","control":"routing","value":"parallel"}]"#)?;
        let scope = self
            .simulation_scope
            .as_deref()
            .context("missing H90 identity scope")?;
        for (&left, bank_a) in &a {
            for (&right, bank_b) in &b {
                let doc = json!({"format":draft::FORMAT,"version":1,"name":"Pair trial",
                    "routing":"series","a":bank_a,"b":bank_b});
                let series = self
                    .compile(&serde_json::to_vec(&doc)?, None)
                    .with_context(|| format!("H90 series draft {left} and {right}"))?;
                let revise = |source: &NativeDraft| {
                    self.compile(
                        source.report["yaml"]
                            .as_str()
                            .context("no H90 pair definition")?
                            .as_bytes(),
                        Some(&edits),
                    )
                };
                let parallel = revise(&series)?;
                let repeat = revise(&parallel)?;
                let mut target = series.program.clone();
                target.routing = "parallel".into();
                ensure!(
                    series.names == [left, right]
                        && series.program.routing == "series"
                        && parallel.program == target
                        && repeat.program == target
                        && parallel.report["native_changed"] == true
                        && repeat.report["native_changed"] == false
                        && parallel.report["native_sha256"] == repeat.report["native_sha256"],
                    "H90 routing changed the pair or repeated unexpectedly"
                );
                let mut without = false;
                for (index, bank) in [bank_a, bank_b].into_iter().enumerate() {
                    if bank["reference"]["without_controllers"].is_object() {
                        ensure!(
                            series.program.effects[index].assignments.is_empty()
                                && series.report["assignment_actions"][index]["removed"]
                                    .as_u64()
                                    .is_some_and(|n| n > 0),
                            "missing explicit H90 assignment removal"
                        );
                        without = true;
                    } else {
                        ensure!(
                            series.report["changed_assignments"][index] == 0,
                            "unexpected H90 assignment change"
                        );
                    }
                }
                series.simulate_reassignment(scope)?;
                parallel.simulate_reassignment(scope)?;
                // A checked library arrangement may still rely on its original
                // example. Report that distinction without changing eligibility.
                let independent = series.portable().is_ok();
                ensure!(
                    independent == parallel.portable().is_ok(),
                    "H90 independent construction changed with routing"
                );
                portable += usize::from(independent);
                detached += usize::from(without);
                pairs += 1;
            }
        }
        Ok(
            json!({"position_a":a.len(),"position_b":b.len(),"ordered_pairs":pairs,
            "pairs_retaining_controllers":pairs-detached,"pairs_requiring_unmapped_copy":detached,
            "independently_rebuildable_pairs":portable,"example_dependent_pairs":pairs-portable,
            "series_roundtrips":pairs,"parallel_roundtrips":pairs,"unchanged_repeats":pairs,
            "simulated_identity_reassignments":2*pairs,
            "device_writes":0,"hardware_verified":false,"saved":false}),
        )
    }
}
