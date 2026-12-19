//! Read-only journal replay. A verified return supplies the entire baseline
//! for the next creation. Neither a receipt nor a later snapshot can fill a
//! missing step. Only the core's fresh comparison feeds knob diagnostics.
use crate::{archive, h90_factory, h90_library_create, rig_install};
use anyhow::{Context, Result, ensure};
use clap::Args;
use rigzen_core::{
    digest,
    h90::{
        factory::Library,
        install::{LibraryCreation, Playlist, RecallObservation},
        tone::NativeLibrary,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Args)]
pub(crate) struct Audit {
    /// Complete, verified H90 target immediately before the first creation.
    #[arg(long)]
    playlist: PathBuf,
    /// Private example library for the same pedal and firmware.
    #[arg(long)]
    library: PathBuf,
    /// Folder containing 01.yaml, 01-create, 01-select, 01-return and so on.
    #[arg(long)]
    series: PathBuf,
    /// Number of consecutive complete records to replay, starting with 01.
    #[arg(long, value_parser=clap::value_parser!(u8).range(1..=99))]
    count: u8,
    /// Require exactly this many distinct algorithms, excluding Thru.
    #[arg(long, value_parser=clap::value_parser!(u16).range(1..=198))]
    expect_algorithms: Option<u16>,
}

struct Input {
    source: Vec<u8>,
    candidate: Vec<u8>,
    slot: u8,
}

// Identify the candidate to recompile before reading several full archives.
// Only the fixed ordinal determines paths. No paths come from a journal.
fn input(root: &Path, index: u8, baseline: &Value) -> Result<Input> {
    let create = root.join(format!("{index:02}-create"));
    ensure!(
        create.symlink_metadata()?.is_dir(),
        "missing creation journal"
    );
    let source = archive::member(root, &format!("{index:02}.yaml"))?;
    let candidate = archive::member(&create, "candidate.pgm90")?;
    let review: Value = serde_json::from_slice(&archive::member(&create, "create.json")?)?;
    let slot = serde_json::from_value(review["slot"].clone())?;
    ensure!(
        (1..=99).contains(&slot)
            && review["target_sha256"] == baseline["playlist_sha256"]
            && review["source_sha256"] == digest(&source)
            && review["candidate_sha256"] == digest(&candidate),
        "H90 library draft, candidate or order changed"
    );
    Ok(Input {
        source,
        candidate,
        slot,
    })
}

fn with_notifications((log, feedback): (RecallObservation, Value)) -> Result<RecallObservation> {
    ensure!(
        feedback["working_body_match"] == true && feedback["property_value_match"] == true,
        "missing matching H90 selection notification pair"
    );
    Ok(log)
}

struct Replay {
    after: Playlist,
    working: Value,
    recovery: Recovery,
}

struct Recovery {
    creation: bool,
    outward: bool,
}

fn replay(
    root: &Path,
    index: u8,
    prior: &Playlist,
    library: &Library,
    drafts: &NativeLibrary,
    original: u8,
) -> Result<Replay> {
    let Input {
        source,
        candidate,
        slot,
    } = input(root, index, &prior.inventory()?)
        .map_err(|_| anyhow::anyhow!("missing, changed or out-of-order H90 draft or candidate"))?;
    let review = LibraryCreation::prepare(prior, library, &source, slot, Some(candidate))?;
    let (receipt, saved) =
        h90_library_create::replay(&review, &root.join(format!("{index:02}-create")), None)
            .context("invalid H90 creation journal")?;
    // Creation replay requires the exact review, candidate, intent, both
    // complete archives and the matching notification with or without a receipt.
    ensure!(
        receipt["saved_readback_verified"] == true
            && receipt["notification_matches"] == true
            && receipt["saved_file_matches"] == true
            && receipt["other_slots_unchanged"] == 98
            && review.preview()["working_slot"] == original,
        "incomplete H90 save or changed original selection"
    );
    let draft = drafts.compile(&source, None)?;
    let outward = draft.library_selection(&saved, slot)?;
    // Verify the original literal receipts separately from the evolving
    // knob diagnostics. A return always requires its completed receipt.
    let dir = root.join(format!("{index:02}-select"));
    let recovery = Recovery {
        creation: receipt["reconstructed_from_observations"] == true,
        outward: !h90_library_create::result_recorded(&dir)?,
    };
    let first = with_notifications(
        rig_install::recorded_library(&dir, slot).context("invalid outward H90 selection")?,
    )?;
    let mut selected = outward.verify(&first)?;
    let back = draft.library_return(&saved, &first, original)?;
    let last = with_notifications(
        rig_install::recorded_recall(&root.join(format!("{index:02}-return")), original)
            .context("invalid H90 return")?,
    )?;
    let returned = back.verify(&last)?;
    ensure!(
        selected["saved_positions_compared"] == 99
            && returned["saved_positions_compared"] == 99
            && returned["slot"] == original,
        "incomplete H90 playlist verification"
    );
    Ok(Replay {
        after: last.after,
        working: selected["working"].take(),
        recovery,
    })
}

#[derive(Default, Serialize, Deserialize)]
struct Counts {
    exact: usize,
    precision: usize,
    normalized: usize,
    mismatches: usize,
    unmapped: usize,
}

impl Counts {
    fn add(&mut self, other: &Self) {
        self.exact += other.exact;
        self.precision += other.precision;
        self.normalized += other.normalized;
        self.mismatches += other.mismatches;
        self.unmapped += other.unmapped;
    }
}

#[derive(Default, Serialize)]
struct Algorithm {
    occurrences: usize,
    knobs: Counts,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    issues: Vec<Value>,
}

// Count matching native records independently of the performance
// decoder's interpretation of their controller assignments.
#[derive(Clone, Serialize, Deserialize)]
struct ControllerRecords {
    saved: usize,
    working: usize,
    matched: usize,
    unresolved: usize,
    all_match: bool,
    assignment_semantics_verified: bool,
}

impl ControllerRecords {
    fn add(&mut self, other: &Self) {
        self.saved += other.saved;
        self.working += other.working;
        self.matched += other.matched;
        self.unresolved += other.unresolved;
        self.all_match &= other.all_match;
        self.assignment_semantics_verified &= other.assignment_semantics_verified;
    }
}

#[derive(Default)]
struct Summary {
    scalar_matches: usize,
    scalar_mismatches: usize,
    linked_mismatches: usize,
    linked_unmapped: usize,
    algorithms: BTreeMap<String, Algorithm>,
    records: Vec<Value>,
    knobs: Counts,
    complete_knobs: usize,
    performance_matches: usize,
    properties_matched: usize,
    targets_matched: usize,
    performance_differences: usize,
    unresolved_fields: usize,
    controller_records: Option<ControllerRecords>,
    reconstructed_creates: usize,
    reconstructed_outward: usize,
}

impl Summary {
    fn record(&mut self, working: &Value, recovery: Recovery) -> Result<()> {
        let index = self.records.len() + 1;
        let mut names = Vec::new();
        let mut counts = Counts::default();
        for side in ["A", "B"] {
            let data = &working["knobs"]["sides"][side];
            let name = data["algorithm"]
                .as_str()
                .context("missing H90 algorithm")?;
            names.push(name);
            let sides: Counts = serde_json::from_value(data["counts"].clone())?;
            counts.add(&sides);
            if name == "Thru" {
                continue;
            }
            let entry = self.algorithms.entry(name.to_owned()).or_default();
            entry.occurrences += 1;
            entry.knobs.add(&sides);
            for knob in data["controls"]
                .as_array()
                .context("missing knob comparison")?
            {
                if matches!(knob["status"].as_str(), Some("mismatch" | "unmapped")) {
                    // Keys come from the core's comparison profiles. Never
                    // copy preset labels, native values or raw control rows.
                    entry.issues.push(json!({"record":index,"side":side,
                        "index":knob["address"][2],"key":knob["key"],
                        "status":knob["status"],"reason":knob["reason"],
                        "scalar_status":knob["scalar_status"],
                        "position_status":knob["linked"]["position"]["status"],
                        "subdivision_status":knob["linked"]["subdivision"]["status"]}));
                }
            }
        }
        let controllers: ControllerRecords =
            serde_json::from_value(working["controller_records"].clone())?;
        match &mut self.controller_records {
            Some(total) => total.add(&controllers),
            None => self.controller_records = Some(controllers.clone()),
        }
        let p = &working["performance"];
        let mut assignments = BTreeMap::<&str, usize>::new();
        for status in p["assignments"]
            .as_object()
            .context("missing assignment comparison")?
            .values()
        {
            *assignments
                .entry(status.as_str().context("invalid assignment status")?)
                .or_default() += 1;
        }
        let differences = p["differences"]
            .as_array()
            .context("missing performance differences")?
            .len();
        let unresolved = p["unresolved"]
            .as_array()
            .context("missing unresolved fields")?
            .len();
        self.complete_knobs += usize::from(working["knobs"]["complete"] == true);
        self.performance_matches += usize::from(p["supported_fields_match"] == true);
        self.properties_matched +=
            serde_json::from_value::<usize>(p["properties_matched"].clone())?;
        self.targets_matched +=
            serde_json::from_value::<usize>(p["controller_targets_matched"].clone())?;
        self.performance_differences += differences;
        self.unresolved_fields += unresolved;
        self.reconstructed_creates += usize::from(recovery.creation);
        self.reconstructed_outward += usize::from(recovery.outward);
        self.knobs.add(&counts);
        let k = &working["knobs"];
        let scalar_matches = serde_json::from_value::<usize>(k["scalar_matches"].clone())?;
        let scalar_mismatches = serde_json::from_value::<usize>(k["scalar_mismatches"].clone())?;
        let linked_mismatches = serde_json::from_value::<usize>(k["linked_mismatches"].clone())?;
        let linked_unmapped = serde_json::from_value::<usize>(k["linked_unmapped"].clone())?;
        self.scalar_matches += scalar_matches;
        self.scalar_mismatches += scalar_mismatches;
        self.linked_mismatches += linked_mismatches;
        self.linked_unmapped += linked_unmapped;
        self.records.push(
            json!({"record":index,"algorithms":names,"routing":working["routing"],
            "saved_file_matches":true,"reconstructed_create_observation":recovery.creation,
            "reconstructed_outward_observation":recovery.outward,
            "scalar_matches":scalar_matches,"scalar_mismatches":scalar_mismatches,
            "linked_mismatches":linked_mismatches,"linked_unmapped":linked_unmapped,
            "knobs":counts,"controller_records":controllers,"performance":{
                "properties_matched":p["properties_matched"],
                "controller_targets_matched":p["controller_targets_matched"],
                "assignments":assignments,"differences":differences,"unresolved":unresolved,
                "supported_fields_match":p["supported_fields_match"]}}),
        );
        Ok(())
    }

    fn report(self, expected: Option<u16>) -> Result<Value> {
        let count = self.records.len();
        let algorithms = self.algorithms.len();
        if let Some(wanted) = expected {
            ensure!(
                algorithms == usize::from(wanted),
                "expected {wanted} distinct H90 algorithms, verified {algorithms}"
            );
        }
        Ok(
            json!({"format":"rigzen.h90-library-audit","version":1,"offline_only":true,
            "programs":count,"algorithms":algorithms,"saved_readbacks_verified":count,
            "other_slots_unchanged_per_save":98,"saved_positions_compared_per_selection":99,
            "selections_verified":count,"returns_verified":count,"notification_pairs_verified":2*count,
            "recorded_create_receipts":count-self.reconstructed_creates,
            "reconstructed_create_observations":self.reconstructed_creates,
            "recorded_outward_receipts":count-self.reconstructed_outward,
            "reconstructed_outward_observations":self.reconstructed_outward,
            "recorded_return_receipts":count,
            "records_with_complete_knob_match":self.complete_knobs,
            "records_with_supported_performance_match":self.performance_matches,
            "performance":{"properties_matched":self.properties_matched,
                "controller_targets_matched":self.targets_matched,
                "differences":self.performance_differences,"unresolved":self.unresolved_fields},
            "controller_records":self.controller_records,
            "matched_knobs":self.knobs.exact+self.knobs.precision+self.knobs.normalized,
            "scalar_matches":self.scalar_matches,"scalar_mismatches":self.scalar_mismatches,
            "linked_mismatches":self.linked_mismatches,"linked_unmapped":self.linked_unmapped,
            "knobs":self.knobs,"by_algorithm":self.algorithms,"records":self.records,
            "device_access":false,"device_write_proven":false,"delivery_proven":false,"freshness_proven":false,
            "physical_recall_proven":false,"listening_verified":false}),
        )
    }
}

impl Audit {
    pub(crate) fn run(self) -> Result<Value> {
        ensure!(
            self.series.symlink_metadata()?.is_dir(),
            "expected H90 journal series"
        );
        let mut prior = archive::checked(&self.playlist)?.installation_playlist()?;
        let original: u8 = serde_json::from_value(prior.inventory()?["working_slot"].clone())?;
        let library = h90_factory::load(&self.library, prior.device_profile()?)?;
        let drafts = NativeLibrary::new(&library)?;
        let mut result = Summary::default();
        for index in 1..=self.count {
            let checked = replay(&self.series, index, &prior, &library, &drafts, original)
                .with_context(|| format!("checking H90 library record {index:02}"))?;
            result.record(&checked.working, checked.recovery)?;
            prior = checked.after;
        }
        result.report(self.expect_algorithms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };

    #[test]
    fn audit_has_no_device_or_mutation_options() {
        let parse = |args: &[&str]| {
            crate::Cli::try_parse_from(
                [
                    "rigzen",
                    "h90-library-audit",
                    "--playlist",
                    "prior",
                    "--library",
                    "examples",
                    "--series",
                    "runs",
                ]
                .into_iter()
                .chain(args.iter().copied()),
            )
        };
        assert!(parse(&["--count", "2", "--expect-algorithms", "3"]).is_ok());
        assert!(parse(&[]).is_err());
        for invalid in [
            &["--count", "0"][..],
            &["--count", "100"],
            &["--count", "2", "--expect-algorithms", "0"],
            &["--count", "2", "--execute"],
            &["--count", "2", "--device"],
            &["--count", "2", "--out", "output"],
        ] {
            assert!(parse(invalid).is_err());
        }
    }

    #[test]
    fn numbered_inputs_pin_order_and_both_files() -> Result<()> {
        let dir = std::env::temp_dir().join(format!(
            "rigzen-library-audit-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
        ));
        fs::create_dir(&dir)?;
        let initial = json!({"playlist_sha256":digest(b"original")});
        let next = json!({"playlist_sha256":digest(b"first return")});
        for (index, baseline) in [(1, &initial), (2, &next)] {
            let create = dir.join(format!("{index:02}-create"));
            let source = dir.join(format!("{index:02}.yaml"));
            let candidate = create.join("candidate.pgm90");
            fs::create_dir(&create)?;
            let record = json!({"slot":index+5,"target_sha256":baseline["playlist_sha256"],
                "source_sha256":digest(&[index,0]),"candidate_sha256":digest(&[index,1])});
            crate::write_new(
                &create.join("create.json"),
                &serde_json::to_vec_pretty(&record)?,
            )?;
            assert!(input(&dir, index, baseline).is_err());
            crate::write_new(&source, &[index, 0])?;
            assert!(input(&dir, index, baseline).is_err());
            crate::write_new(&candidate, &[index, 1])?;
            assert_eq!(input(&dir, index, baseline)?.slot, index + 5);
        }
        assert!(input(&dir, 1, &next).is_err());
        assert!(input(&dir, 2, &initial).is_err());
        assert!(input(&dir, 3, &next).is_err());
        fs::write(dir.join("01.yaml"), [2, 0])?;
        fs::write(dir.join("02-create/candidate.pgm90"), [1, 1])?;
        assert!(input(&dir, 1, &initial).is_err());
        assert!(input(&dir, 2, &next).is_err());
        for i in 1..=2 {
            let create = dir.join(format!("{i:02}-create"));
            fs::remove_file(dir.join(format!("{i:02}.yaml")))?;
            fs::remove_file(create.join("candidate.pgm90"))?;
            fs::remove_file(create.join("create.json"))?;
            fs::remove_dir(create)?;
        }
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn diagnostic_coverage_keeps_mismatches_and_unmapped_knobs_separate() -> Result<()> {
        let side = |name, exact, mismatches, unmapped, controls: Value| {
            json!({
            "algorithm":name,"counts":{"exact":exact,"precision":0,"normalized":0,
            "mismatches":mismatches,"unmapped":unmapped},"controls":controls})
        };
        let working = json!({"name":"private label","routing":"parallel",
        "controller_records":{"saved":2,"working":2,"matched":2,"unresolved":0,
            "all_match":true,"assignment_semantics_verified":false},
        "performance":{"supported_fields_match":false,"properties_matched":38,
            "controller_targets_matched":12,"differences":["general.A.1"],
            "unresolved":["private label"],"assignments":{"private label":"matched"}},
        "knobs":{"complete":false,"scalar_matches":1,"scalar_mismatches":1,
            "linked_mismatches":0,"linked_unmapped":0,"sides":{
            "A":side("Hall",1,1,0,json!([
                {"address":[0,6,0],"status":"exact","key":"mix"},
                {"address":[0,6,1],"status":"mismatch","key":"size","saved":12.345,"working":45.67}
            ])),
            "B":side("Thru",0,0,0,json!([]))
        }}});
        let mut other = working.clone();
        other["knobs"]["scalar_matches"] = 2.into();
        other["knobs"]["scalar_mismatches"] = 0.into();
        other["knobs"]["linked_mismatches"] = 1.into();
        other["knobs"]["sides"]["A"]["controls"][1] = json!({
            "address":[0,6,1],"status":"mismatch","key":"size","scalar_status":"exact",
            "linked":{"position":{"status":"mismatch","working":45.67}}
        });
        other["controller_records"]["matched"] = 1.into();
        other["controller_records"]["unresolved"] = 1.into();
        other["controller_records"]["all_match"] = false.into();
        other["knobs"]["sides"]["B"] = side(
            "Delay",
            0,
            0,
            1,
            json!([
                {"address":[1,6,3],"status":"unmapped","reason":"wrong_key_or_object"}
            ]),
        );
        let summary = || -> Result<Summary> {
            let mut data = Summary::default();
            data.record(
                &working,
                Recovery {
                    creation: true,
                    outward: false,
                },
            )?;
            data.record(
                &other,
                Recovery {
                    creation: false,
                    outward: true,
                },
            )?;
            Ok(data)
        };
        assert!(summary()?.report(Some(3)).is_err());
        let report = summary()?.report(Some(2))?;
        assert_eq!(report["programs"], 2);
        assert_eq!(report["reconstructed_create_observations"], 1);
        assert_eq!(report["recorded_create_receipts"], 1);
        assert_eq!(report["recorded_outward_receipts"], 1);
        assert_eq!(report["recorded_return_receipts"], 2);
        assert_eq!(
            report["records"][0]["reconstructed_create_observation"],
            true
        );
        assert_eq!(
            report["records"][1]["reconstructed_create_observation"],
            false
        );
        assert_eq!(report["reconstructed_outward_observations"], 1);
        assert_eq!(
            report["records"][1]["reconstructed_outward_observation"],
            true
        );
        assert_eq!(report["matched_knobs"], 2);
        assert_eq!(report["knobs"]["mismatches"], 2);
        assert_eq!(report["knobs"]["unmapped"], 1);
        assert_eq!(report["performance"]["properties_matched"], 76);
        assert_eq!(report["scalar_matches"], 3);
        assert_eq!(report["scalar_mismatches"], 1);
        assert_eq!(report["linked_mismatches"], 1);
        assert_eq!(
            report["by_algorithm"]["Hall"]["issues"][1]["position_status"],
            "mismatch"
        );
        assert_eq!(report["performance"]["controller_targets_matched"], 24);
        assert_eq!(report["performance"]["differences"], 2);
        assert_eq!(report["performance"]["unresolved"], 2);
        assert_eq!(report["controller_records"]["matched"], 3);
        assert_eq!(report["controller_records"]["unresolved"], 1);
        assert_eq!(report["controller_records"]["all_match"], false);
        assert_eq!(
            report["controller_records"]["assignment_semantics_verified"],
            false
        );
        assert_eq!(
            report["records"][0]["controller_records"]["all_match"],
            true
        );
        assert_eq!(report["by_algorithm"]["Hall"]["issues"][1]["record"], 2);
        assert_eq!(report["by_algorithm"]["Delay"]["issues"][0]["index"], 3);
        assert_eq!(
            report["records"][0]["performance"]["properties_matched"],
            38
        );
        assert_eq!(
            report["records"][1]["performance"]["assignments"]["matched"],
            1
        );
        assert_eq!(report["records_with_complete_knob_match"], 0);
        assert_eq!(report["device_write_proven"], false);
        assert!(!report.to_string().contains("private label"));
        assert!(!report.to_string().contains("12.345"));
        Ok(())
    }
}
