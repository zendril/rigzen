//! A synthetic QC interprets the exact insertion, scalar and selection messages.
use super::*;
use crate::qc::{
    source::repository::tests::verification_catalog,
    sweep::Isolation,
    wire::{GRID, VerificationPlan, verification_status, verify_models},
};
use serde_json::Value;
mod connected_tone;
mod coupled;
mod gated;
mod looper;
mod microphones;
mod scene_control;
mod structure;

#[derive(Default, PartialEq, Eq, Clone, Copy)]
enum Failure {
    #[default]
    None,
    Changed,
    LiveOutput,
    Unknown,
    WrongAddress,
    WrongDefault,
    Measured,
    BeforeBlank,
    AfterBlank,
    ChangedMetadata,
    SharedBypass,
    NumericBypass,
    BypassDrift,
}
struct Receiver {
    bus: Device,
    fault: Failure,
    position: u8,
    grid: Preset,
    dirty: bool,
    edits: usize,
    recalls: usize,
}

fn start(dirty: bool) -> Result<VacantGrid> {
    VacantGrid::new(
        Observation {
            device: device(),
            observed_us: 1,
            position: 7,
            active_scene: 0,
            dirty,
        },
        buffer(if dirty { 2 } else { 0 })?.encode_to_vec(),
        listing(),
        verification_catalog(),
    )
}
fn plan(dirty: bool) -> Result<VerificationPlan> {
    VerificationPlan::new(start(dirty)?, 8, &[37], 0, dirty, Isolation::default())
}

#[test]
fn loader_plan_pins_unit_library_and_replays_without_writes() -> Result<()> {
    use crate::qc::{
        assets::{Asset, AssetLibrary, Kind},
        source::repository::tests::loader_catalog,
    };
    use crate::tone::{Draft, DraftGrid};
    let raw = loader_catalog();
    let blank = || {
        VacantGrid::new(
            Observation {
                device: device(),
                observed_us: 1,
                position: 7,
                active_scene: 0,
                dirty: false,
            },
            buffer(0)?.encode_to_vec(),
            listing(),
            raw.clone(),
        )
    };
    let target = qc::Catalog::from_target(&raw)?;
    let library = |device: String, key: char| {
        AssetLibrary::new(
            device,
            target.draft_sha().into(),
            vec![
                Asset {
                    kind: Kind::CaptureV1,
                    name: "One".into(),
                    key: key.to_string().repeat(64),
                    factory: true,
                },
                Asset {
                    kind: Kind::CaptureV1,
                    name: "Two".into(),
                    key: "b".repeat(64),
                    factory: false,
                },
            ],
        )?
        .encode()
    };
    let session =
        |device, key| qc::Catalog::from_target(&raw)?.with_library(&library(device, key)?);
    let sound = |name: &str| {
        serde_json::to_vec(
            &json!({"format":"rigzen.tone","version":1,"name":"Test","blocks":{"R1C1":{"id":14000,"assets":[name]}}}),
        )
    };
    let docs = [sound("One")?, sound("Two")?, sound("Two")?];
    let plan = |c: &qc::Catalog| {
        VerificationPlan::for_tone(blank()?, 8, &docs, Default::default(), Some(c))
    };
    assert!(plan(&target).is_err());
    assert!(plan(&session("e".repeat(64), 'a')?).is_err());
    let c = session(device(), 'a')?;
    let test = plan(&c)?;
    let report = test.review();
    assert_eq!(report["rehearsal"]["selector_writes"], 2);
    assert_eq!(report["rehearsal"]["steps"][2]["changes"], 0);
    assert!(!report.to_string().contains(&"a".repeat(64)));
    assert_ne!(
        report["plan_id"],
        plan(&session(device(), 'c')?)?.review()["plan_id"]
    );
    assert!(Draft::parse(&sound("Unknown")?, &c).is_err());
    assert!(
        qc::Catalog::from_target(&verification_catalog())?
            .with_library(&library(device(), 'a')?)
            .is_err()
    );
    let mut grid = DraftGrid::default();
    let a = Draft::parse(&docs[0], &c)?;
    let b = Draft::parse(&docs[1], &c)?;
    assert_eq!(
        a.revise(&c, "R1C1", "assets", None, json!(["Two"]))?.id()?,
        b.id()?
    );
    assert!(
        a.revise(&c, "R1C1", "assets", Some('B'), json!(["Two"]))
            .is_err()
    );
    assert!(
        a.revise(&c, "R1C1", "assets", None, json!(["Missing"]))
            .is_err()
    );
    assert!(
        a.revise(&target, "R1C1", "assets", None, json!(["Two"]))
            .is_err()
    );
    assert!(!a.yaml()?.contains(&"a".repeat(64)));
    grid.apply(&a, None)?;
    assert!(DraftGrid::restore(&grid.snapshot()?, &session(device(), 'c')?).is_err());
    assert!(DraftGrid::restore(&grid.snapshot()?, &target).is_err());
    assert!(DraftGrid::restore(&grid.snapshot()?, &c).is_ok());
    assert_eq!(grid.apply(&b, None)?["change_count"], 1);
    assert_eq!(grid.apply(&b, None)?["change_count"], 0);
    Ok(())
}

impl Receiver {
    fn new(fault: Failure, dirty: bool) -> Result<Self> {
        let mut grid = buffer(if dirty { 2 } else { 0 })?;
        if fault == Failure::Changed {
            grid.scene_colors[0] += 1;
        }
        Ok(Self {
            bus: Device::default(),
            fault,
            position: 7,
            grid,
            dirty,
            edits: 0,
            recalls: 0,
        })
    }
    fn update(&mut self, body: &[u8]) -> Result<()> {
        self.edits += 1;
        self.dirty = true;
        if self.fault == Failure::Unknown {
            anyhow::bail!("delivery unknown");
        }
        if matches!(self.fault, Failure::SharedBypass | Failure::BypassDrift)
            || (self.fault == Failure::NumericBypass && self.edits > 1)
        {
            let mask = &mut self.grid.bypass[2].columns[0];
            if self.edits == 1 {
                assert_eq!(body, &[26, 10, 90, 8, 42, 4, 8, 38, 40, 0, 112, 2]);
                self.grid.chains[2].models[0] = Block {
                    hash: 38,
                    params: vec![Default::default(), Default::default()],
                    ..Default::default()
                };
                mask.scene_mode = Some(false);
                mask.scenes = vec![qc::preset::Flag { bypass: false }; 8];
            } else {
                let on = self.edits == 2;
                assert!(self.edits <= 3);
                let expected: &[u8] = if on {
                    &[26, 13, 146, 1, 10, 10, 6, 10, 2, 8, 1, 16, 0, 16, 2]
                } else {
                    &[26, 11, 146, 1, 8, 10, 4, 10, 0, 16, 0, 16, 2]
                };
                assert_eq!(body, expected);
                mask.scenes.fill(qc::preset::Flag { bypass: on });
                if self.fault == Failure::BypassDrift {
                    mask.scenes[7].bypass = false;
                }
            }
            return Ok(());
        }
        match self.edits {
            1 => {
                assert_eq!(body, &[26, 10, 90, 8, 42, 4, 8, 37, 40, 0, 112, 2]);
                let default = if matches!(self.fault, Failure::WrongDefault | Failure::Measured) {
                    0.1
                } else {
                    0.25
                };
                self.grid.chains[2].models[0] = Block {
                    hash: 37,
                    params: (0..3)
                        .map(|_| qc::preset::Param {
                            param_values: vec![ParamValue::from_float(default); 8],
                            ..Default::default()
                        })
                        .collect(),
                    ..Default::default()
                };
                if self.fault == Failure::NumericBypass {
                    let mask = &mut self.grid.bypass[2].columns[0];
                    mask.scene_mode = Some(false);
                    mask.scenes = vec![qc::preset::Flag { bypass: false }; 8];
                }
                if self.fault == Failure::ChangedMetadata {
                    self.grid.scene_labels[0] = "changed".into();
                }
            }
            2 | 3 => {
                let value: f32 = if self.edits == 2 && self.fault == Failure::Measured {
                    // Inverse skew 2, step down by 1% of the display span.
                    (f64::from(0.1_f32).sqrt() - 0.01).powi(2) as f32
                } else if self.edits == 2 {
                    0.2401
                } else if matches!(self.fault, Failure::WrongDefault | Failure::Measured) {
                    0.1
                } else {
                    0.25
                };
                // Independent inspection of the sparse payload. Protect
                // row/column, parameter and bits including explicit zero.
                let target = bytes(
                    26,
                    &[bytes(
                        90,
                        &[
                            bytes(
                                42,
                                &[
                                    bytes(
                                        18,
                                        &[
                                            bytes(
                                                42,
                                                &[vec![21], value.to_le_bytes().to_vec()].concat(),
                                            ),
                                            vec![48, 0],
                                        ]
                                        .concat(),
                                    ),
                                    vec![40, 0],
                                ]
                                .concat(),
                            ),
                            vec![112, 2],
                        ]
                        .concat(),
                    )]
                    .concat(),
                );
                assert_eq!(body, target);
                let index = usize::from(self.fault == Failure::WrongAddress);
                self.grid.chains[2].models[0].params[index]
                    .param_values
                    .fill(ParamValue::from_float(value));
            }
            _ => panic!("unplanned verification write"),
        }
        Ok(())
    }
}

impl Transport for Receiver {
    fn receive(&mut self, wait: Duration) -> Result<Option<[u8; 129]>> {
        self.bus.receive(wait)
    }
    fn send(&mut self, report: &[u8; 129]) -> Result<()> {
        let end = 3 + usize::from(report[1]) - 8;
        let cmd = u16::from_le_bytes([report[end], report[end + 1]]);
        let raw = &report[3..end];
        if (self.fault == Failure::BeforeBlank && self.edits == 3 && cmd == FILE)
            || (self.fault == Failure::AfterBlank && self.recalls == 1 && cmd == POSITION)
        {
            anyhow::bail!("simulated truncated reply")
        }
        if matches!(cmd, KEEP_ALIVE | CONNECTION | VERSION | FILE | SCENE) {
            return self.bus.send(report);
        }
        let head = Request::decode(raw)?;
        let mut reply = Request {
            action: UPDATE,
            id: head.id,
        }
        .encode_to_vec();
        if head.action == UPDATE {
            let body = &raw[reply.len()..];
            match cmd {
                GRID => return self.update(body),
                POSITION => {
                    let target = if self.position == 7 { 8 } else { 7 };
                    assert_eq!(
                        body,
                        [bytes(26, b"local"), vec![32, target, 40, 0]].concat()
                    );
                    self.position = target;
                    self.dirty = false;
                    self.grid = buffer(0)?;
                    self.recalls += 1;
                    return Ok(());
                }
                _ => panic!("unplanned QC update"),
            }
        }
        assert_eq!(head.action, READ);
        match cmd {
            MODEL_REPO => reply.extend(bytes(26, &verification_catalog())),
            POSITION => {
                reply.extend(bytes(26, b"local"));
                reply.extend([32, self.position]);
            }
            DIRTY => reply.extend([24, u8::from(self.dirty)]),
            PRESET => reply.extend(bytes(26, &self.grid.encode_to_vec())),
            3 => {
                let mut ports = bytes(26, &[24, 0]);
                for id in [1, 2, 4, 5, 6, 7, 8, 9] {
                    ports.extend(bytes(
                        18,
                        &[8, id, 32, u8::from(self.fault != Failure::LiveOutput)],
                    ));
                }
                reply.extend(bytes(26, &ports));
                reply.extend([32, 1, 40, 1]);
            }
            _ => panic!("unplanned QC request {cmd}"),
        }
        self.bus.reply(cmd, reply);
        Ok(())
    }
}

#[test]
fn paired_guard_starts_a_fresh_state_stream_before_reading_selection_and_outputs() -> Result<()> {
    use crate::qc::{
        sweep::{Outputs, Port},
        wire::SceneOutputs,
    };

    struct Reopened {
        device: Receiver,
        streaming: bool,
        output_reads: usize,
    }
    impl Transport for Reopened {
        fn receive(&mut self, wait: Duration) -> Result<Option<[u8; 129]>> {
            self.device.receive(wait)
        }
        fn send(&mut self, report: &[u8; 129]) -> Result<()> {
            let end = 3 + usize::from(report[1]) - 8;
            let cmd = u16::from_le_bytes([report[end], report[end + 1]]);
            match cmd {
                KEEP_ALIVE | CONNECTION | VERSION => (),
                MODEL_REPO => self.streaming = true,
                _ => assert!(self.streaming, "no state replies before ModelRepo"),
            }
            self.output_reads += usize::from(cmd == 3);
            self.device.send(report)
        }
    }
    let guard = SceneOutputs::new(
        Outputs {
            xlr_linked: Some(true),
            trs_linked: Some(true),
            headphones_plugged: Some(false),
            ports: [1, 2, 4, 5, 6, 7, 8, 9]
                .into_iter()
                .map(|id| Port {
                    id: Some(id),
                    muted: Some(true),
                    plugged: None,
                })
                .collect(),
        },
        Isolation::default(),
    )?;
    for fault in [Failure::None, Failure::LiveOutput] {
        let mut device = Receiver::new(fault, false)?;
        device.position = 0;
        device.grid = prior()?;
        let mut transport = Reopened {
            device,
            streaming: false,
            output_reads: 0,
        };
        let result = guard.observe(&mut transport);
        if fault == Failure::None {
            assert_eq!(result?.position, 0);
            assert_eq!(transport.output_reads, 2);
        } else {
            assert!(result.is_err());
            assert_eq!(transport.output_reads, 1);
        }
        assert_eq!((transport.device.edits, transport.device.recalls), (0, 0));
    }
    Ok(())
}

fn run(device: &mut Receiver) -> Result<Vec<Value>> {
    let p = plan(device.dirty)?;
    assert_eq!(p.review()["max_control_tests"], 1);
    assert_eq!(p.review()["rehearsal"]["request_encodings"], 3);
    assert_eq!(p.review()["trial"]["probes"][0]["unit"], "dB");
    let key = p.review()["plan_id"].as_str().unwrap().to_string();
    let mut log = vec![];
    let result = verify_models(device, p.approve(&key)?, |e, _| {
        log.push(e);
        Ok(())
    })?;
    assert_eq!(result["saved_preset_writes"], 0);
    assert_eq!(result["directory_unchanged"], true);
    Ok(log)
}

#[test]
fn clear_an_interrupted_test_requires_exact_backup_and_never_retries_edits() -> Result<()> {
    let clear = || VerificationPlan::clear_test(start(true)?, 8, Isolation::default());
    assert!(VerificationPlan::clear_test(start(false)?, 8, Isolation::default()).is_err());
    assert!(VerificationPlan::clear_test(start(true)?, 7, Isolation::default()).is_err());
    let key = clear()?.review()["plan_id"].as_str().unwrap().to_owned();
    assert!(clear()?.approve("other").is_err());
    for fault in [Failure::Changed, Failure::LiveOutput, Failure::None] {
        let mut r = Receiver::new(fault, true)?;
        let result = verify_models(&mut r, clear()?.approve(&key)?, |_, _| Ok(()));
        assert_eq!(r.edits, 0);
        if fault == Failure::None {
            assert_eq!(result?["position"], 8);
            assert_eq!(r.recalls, 1);
            assert!(!r.dirty);
        } else {
            assert!(result.is_err());
            assert_eq!(r.recalls, 0);
        }
    }
    Ok(())
}

#[test]
fn interrupted_blank_change_reports_the_stage_without_repeating_a_request() -> Result<()> {
    for (fault, recalls, message) in [
        (
            Failure::BeforeBlank,
            0,
            "before sending the position request",
        ),
        (Failure::AfterBlank, 1, "selection unconfirmed"),
    ] {
        let mut qc = Receiver::new(fault, false)?;
        let error = run(&mut qc).unwrap_err();
        assert!(format!("{error:#}").contains(message), "{error:#}");
        assert_eq!(qc.edits, 3);
        assert_eq!(qc.recalls, recalls);
        assert_eq!(qc.dirty, recalls == 0);
    }
    Ok(())
}

#[test]
fn reversible_probe_and_separate_discard_authority() -> Result<()> {
    assert!(plan(false)?.approve("stale").is_err());
    assert!(VerificationPlan::new(start(true)?, 8, &[37], 0, false, Default::default()).is_err());
    assert!(VerificationPlan::new(start(false)?, 0, &[37], 0, false, Default::default()).is_err());
    for dirty in [false, true] {
        let mut qc = Receiver::new(Failure::None, dirty)?;
        assert_eq!(verification_status(&mut qc)?["dirty"], dirty);
        assert_eq!((qc.edits, qc.recalls), (0, 0));
        let log = run(&mut qc)?;
        assert_eq!(
            log.iter()
                .filter(|r| r["verified"] == "shared_scalar")
                .count(),
            1
        );
        assert_eq!(qc.edits, 3);
        let entry = &log.last().unwrap()["models"][0];
        assert_eq!(entry["verified_shared_controls"][0]["probe"]["unit"], "dB");
        assert_eq!(entry["skipped"], serde_json::json!([]));
        assert_eq!((qc.position, qc.dirty, qc.recalls), (7, false, 2));
    }
    Ok(())
}

#[test]
fn numeric_bypass_needs_both_readbacks_and_clean_return() -> Result<()> {
    let build =
        |ids: &[u32]| VerificationPlan::bypass_only(start(false)?, 8, ids, Default::default());
    for invalid in [&[][..], &[38], &[37, 37]] {
        assert!(build(invalid).is_err());
    }
    assert!(VerificationPlan::bypass_only(start(true)?, 8, &[37], Default::default()).is_err());
    let plan = build(&[37])?;
    let review = plan.review().clone();
    assert_eq!(review["max_bypass_writes"], 2);
    assert_eq!(review["max_parameter_writes"], 0);
    let mut qc = Receiver::new(Failure::NumericBypass, false)?;
    let mut rows = vec![];
    let mut snapshots = std::collections::BTreeMap::new();
    let mut checks = vec![];
    verify_models(
        &mut qc,
        plan.approve(review["plan_id"].as_str().unwrap())?,
        |mut row, data| {
            let n = rows.len() + 1;
            row["sequence"] = n.into();
            if let Some(bytes) = data {
                snapshots.insert(n, bytes.to_vec());
                row["file"] = format!("grid-{n:06}.pb").into();
            }
            if row["observed"] == "shared_bypass" {
                checks.push(n);
            }
            rows.push(row);
            Ok(())
        },
    )?;
    assert_eq!((qc.edits, qc.recalls, checks.len()), (3, 2, 2));
    let replay = |events: &[Value], corrupt: Option<usize>| {
        let mut log = vec![];
        for e in events {
            serde_json::to_writer(&mut log, e)?;
            log.push(b'\n');
        }
        qc::Catalog::from_target(&verification_catalog())?.with_trials(
            start(false)?,
            &serde_json::to_vec(&review)?,
            &log,
            |n| {
                Ok(if Some(n) == corrupt {
                    vec![]
                } else {
                    snapshots[&n].clone()
                })
            },
        )
    };
    let book = replay(&rows, None)?;
    assert_eq!(
        book.summary()["isolated_tests"]["shared_bypass_verified"],
        1
    );
    assert_eq!(
        book.summary()["isolated_tests"]["shared_parameters_verified"],
        0
    );
    let model = &book.tone_models(Some(37))?["models"][0]["catalog_session"];
    assert_eq!(model["shared_bypass"], true);
    assert_eq!(model["shared_numeric"], 0);
    assert_eq!(model["requires_numeric_trial"], true);
    let keys = book.unverified_numeric_keys(37)?;
    assert!(!keys.is_empty());
    let values = [(keys[0].clone(), Value::from(0))].into();
    assert!(book.requested_trial(37, &values, None).is_err());
    assert!(
        book.requested_trial(37, &Default::default(), Some(true))
            .is_ok()
    );
    let mut unsafe_log = rows.clone();
    unsafe_log[0]["output_state"]["headphones_plugged"] = true.into();
    assert!(replay(&unsafe_log, None).is_err());
    unsafe_log[0]
        .as_object_mut()
        .unwrap()
        .remove("output_state");
    assert!(replay(&unsafe_log, None).is_err());
    assert!(replay(&rows[..rows.len() - 1], None).is_err());
    for n in checks {
        assert!(replay(&rows, Some(n)).is_err());
        let mut altered = rows.clone();
        altered[n - 1]["model"] = 38.into();
        assert!(replay(&altered, None).is_err());
    }
    Ok(())
}

#[test]
fn fallback_bypass_changes_all_eight_flags_or_stops() -> Result<()> {
    let p = || VerificationPlan::new(start(false)?, 8, &[38], 0, false, Default::default());
    let preview = p()?;
    assert_eq!(preview.review()["max_control_tests"], 0);
    assert_eq!(preview.review()["max_bypass_writes"], 2);
    assert_eq!(preview.review()["rehearsal"]["request_encodings"], 3);
    let id = preview.review()["plan_id"].as_str().unwrap();
    let mut qc = Receiver::new(Failure::SharedBypass, false)?;
    let summary = verify_models(&mut qc, p()?.approve(id)?, |_, _| Ok(()))?;
    assert_eq!(summary["shared_bypass_verified"], 1);
    assert_eq!(summary["shared_parameters_verified"], 0);
    assert_eq!((qc.edits, qc.recalls), (3, 2));
    let mut qc = Receiver::new(Failure::BypassDrift, false)?;
    assert!(verify_models(&mut qc, p()?.approve(id)?, |_, _| Ok(())).is_err());
    assert_eq!((qc.edits, qc.recalls), (2, 0));
    let doc=br#"{"format":"rigzen.tone","version":1,"name":"Test","blocks":{"R1C1":{"id":38,"bypass":true}}}"#.to_vec();
    let tone = VerificationPlan::for_tone(
        start(false)?,
        8,
        &[doc.clone(), doc],
        Default::default(),
        None,
    )?;
    let id = tone.review()["plan_id"].as_str().unwrap().to_owned();
    let mut qc = Receiver::new(Failure::SharedBypass, false)?;
    let result = verify_models(&mut qc, tone.approve(&id)?, |_, _| Ok(()))?;
    assert_eq!(result["tone"]["steps"][1]["changes"], 0);
    assert_eq!((qc.edits, qc.recalls), (3, 2));
    Ok(())
}

#[test]
fn verification_stops_without_retry_or_unsafe_cleanup() -> Result<()> {
    for (fault, edits) in [
        (Failure::Changed, 0),
        (Failure::LiveOutput, 0),
        (Failure::Unknown, 1),
        (Failure::ChangedMetadata, 1),
        (Failure::WrongAddress, 2),
    ] {
        let mut qc = Receiver::new(fault, false)?;
        assert!(run(&mut qc).is_err());
        assert_eq!((qc.edits, qc.recalls), (edits, 0));
    }
    let mut qc = Receiver::new(Failure::WrongDefault, false)?;
    let log = run(&mut qc)?;
    assert!(log.iter().any(|e| e["skipped"] == "default_mismatch"));
    assert_eq!(log.last().unwrap()["models_adjusted"], 0);
    assert_eq!(qc.edits, 1);
    Ok(())
}

#[test]
fn offline_rehearsal_checks_real_positions_and_excludes_assignments() -> Result<()> {
    let catalog = qc::Catalog::from_target(&verification_catalog())?;
    let mut grid = buffer(0)?;
    let cell = &mut grid.chains[3].models[7];
    cell.hash = 37;
    cell.params = (0..3)
        .map(|_| qc::preset::Param {
            param_values: vec![ParamValue::from_float(0.43); 8],
            ..Default::default()
        })
        .collect();
    let original = grid.encode_to_vec();
    grid.chains[3].models[7].params[0].scene_mode = true;
    let assigned = grid.encode_to_vec();
    grid.chains[3].models[7].params.pop();
    let mismatched = grid.encode_to_vec();
    let review = catalog.rehearse_grids([
        Ok(original.clone()),
        Ok(assigned),
        Ok(original),
        Ok(mismatched),
    ])?;
    assert_eq!(review["distinct_grids"], 3);
    assert_eq!(review["device_writes"], 0);
    assert_eq!(review["models"]["37"]["occurrences"], 3);
    assert_eq!(review["models"]["37"]["matching_counts"], 2);
    assert_eq!(review["models"]["37"]["shared_changes"], 1);
    assert_eq!(review["models"]["37"]["skipped_fields"], 1);
    assert_eq!(review["matching_parameter_counts"], 0);
    assert_eq!(review["distinct_control_keys"], 1);
    assert!(catalog.rehearse_grids([Ok(vec![])]).is_err());
    Ok(())
}

#[test]
fn catalog_tone_uses_one_chain_and_replays_without_writes() -> Result<()> {
    let doc = |db: f64| {
        serde_json::to_vec(&serde_json::json!({
            "format":"rigzen.tone","version":1,"name":"Test",
            "blocks":{"R1C1":{"id":37,"controls":{"Level (dB)":db}}}
        }))
    };
    let revision = doc(-0.24)?;
    let docs = vec![doc(0.)?, revision.clone(), revision];
    let check = |docs: &[Vec<u8>]| {
        VerificationPlan::for_tone(start(false)?, 8, docs, Isolation::default(), None)
    };
    assert!(check(&[doc(13.)?]).is_err());
    assert!(check(&[]).is_err());
    assert!(
        check(&[
            doc(0.)?,
            br#"{"format":"rigzen.tone","version":1,"name":"Test","blocks":{"R1C2":{"id":37}}}"#
                .to_vec()
        ])
        .is_err()
    );
    let p = check(&docs)?;
    let key = p.review()["plan_id"].as_str().unwrap().to_string();
    assert!(check(&docs[..1])?.approve(&key).is_err());
    let mut qc = Receiver::new(Failure::None, false)?;
    let result = verify_models(&mut qc, p.approve(&key)?, |_, _| Ok(()))?;
    assert_eq!(result["tone"]["steps"][0]["changes"], 0);
    assert_eq!(result["tone"]["steps"][1]["changes"], 1);
    assert_eq!(result["tone"]["steps"][2]["changes"], 0);
    assert_eq!(result["tone"]["restored_controls"], 1);
    assert_eq!(result["clean_blank"], true);
    assert_eq!((qc.edits, qc.recalls), (3, 2));
    let mut wrong = Receiver::new(Failure::WrongAddress, false)?;
    assert!(verify_models(&mut wrong, check(&docs)?.approve(&key)?, |_, _| Ok(())).is_err());
    assert_eq!((wrong.edits, wrong.recalls), (2, 0));
    Ok(())
}

#[test]
fn isolated_evidence_binds_backup_address_bits_and_reversal() -> Result<()> {
    use std::collections::BTreeMap;
    for dirty in [false, true] {
        let p = plan(dirty)?;
        let preview = serde_json::to_vec(p.review())?;
        let key = p.review()["plan_id"].as_str().unwrap().to_owned();
        let mut qc = Receiver::new(Failure::None, dirty)?;
        let mut files = BTreeMap::new();
        let mut events = vec![];
        verify_models(&mut qc, p.approve(&key)?, |mut e, grid| {
            let n = events.len() + 1;
            e["sequence"] = n.into();
            if let Some(data) = grid {
                files.insert(n, data.to_vec());
            }
            events.push(e);
            Ok(())
        })?;
        let attach = |events: &[Value], tamper: bool| {
            let mut log = vec![];
            for event in events {
                serde_json::to_writer(&mut log, event)?;
                log.push(b'\n');
            }
            qc::Catalog::from_target(&verification_catalog())?.with_trials(
                start(dirty)?,
                &preview,
                &log,
                |n| Ok(if tamper { vec![] } else { files[&n].clone() }),
            )
        };
        let book = attach(&events, false)?;
        assert_eq!(
            book.summary()["isolated_tests"]["shared_parameters_verified"],
            1
        );
        assert_eq!(book.summary()["isolated_tests"]["defaults_observed"], 1);
        assert_eq!(book.summary()["isolated_tests"]["default_disagreements"], 0);
        let detail = book.tone_models(Some(37))?;
        assert_eq!(
            detail["models"][0]["isolated_test"]["settings"]["Level (dB)"]["insertion_normalized"],
            0.25
        );
        assert_eq!(detail["device_write_allowed"], false);
        assert!(
            qc::Catalog::load(&book.encode()?)?
                .summary()
                .get("isolated_tests")
                .is_none()
        );
        assert!(attach(&events, true).is_err());
        let restore = events
            .iter_mut()
            .find(|e| e["intent"] == "restore")
            .unwrap();
        restore["observed_sha256"] = "wrong".into();
        assert!(attach(&events, false).is_err());
    }
    Ok(())
}

fn attach_trial(
    book: qc::Catalog,
    p: VerificationPlan,
    probe: &mut Receiver,
) -> Result<qc::Catalog> {
    let key = p.review()["plan_id"].as_str().unwrap().to_owned();
    let preview = serde_json::to_vec(p.review())?;
    let mut log = vec![];
    let mut files = std::collections::BTreeMap::new();
    let mut seq = 0;
    verify_models(probe, p.approve(&key)?, |mut e, grid| {
        seq += 1;
        e["sequence"] = seq.into();
        if let Some(g) = grid {
            files.insert(seq, g.to_vec());
        }
        serde_json::to_writer(&mut log, &e)?;
        log.push(b'\n');
        Ok(())
    })?;
    book.with_trials(start(false)?, &preview, &log, |n| Ok(files[&n].clone()))
}

#[test]
fn unverified_numeric_trials_pin_each_readback_and_do_not_repeat_finished_keys() -> Result<()> {
    let base = || qc::Catalog::from_target(&verification_catalog());
    let pending = |book: &qc::Catalog, ids: &[u32]| {
        VerificationPlan::unverified(start(false)?, 8, ids, Isolation::default(), book)
    };
    let catalog = base()?;
    for ids in [&[][..], &[37, 37], &[38]] {
        assert!(pending(&catalog, ids).is_err());
    }
    assert!(
        VerificationPlan::unverified(start(true)?, 8, &[37], Default::default(), &catalog).is_err()
    );
    let p = pending(&catalog, &[37, 38])?;
    assert_eq!(p.review()["version"], 7);
    assert_eq!(p.review()["model_ids"], serde_json::json!([37]));
    assert_eq!(
        p.review()["numeric_keys"]["37"],
        serde_json::json!(["Level (dB)"])
    );
    assert_eq!(p.review()["max_parameter_writes"], 2);
    assert_eq!(p.review()["max_bypass_writes"], 0);
    let preview = p.review().clone();
    let id = preview["plan_id"].as_str().unwrap();
    let mut log = vec![];
    let mut snapshots = std::collections::BTreeMap::new();
    let mut values = vec![];
    let mut seq = 0;
    let mut device = Receiver::new(Failure::None, false)?;
    verify_models(&mut device, p.approve(id)?, |mut e, bytes| {
        seq += 1;
        e["sequence"] = seq.into();
        if let Some(grid) = bytes {
            snapshots.insert(seq, grid.to_vec());
        }
        if e["observed"] == "scalar_readback" {
            values.push(seq);
        }
        serde_json::to_writer(&mut log, &e)?;
        log.push(b'\n');
        Ok(())
    })?;
    assert_eq!(values.len(), 2);
    let replay = |plan: &Value, tamper: Option<usize>| {
        base()?.with_trials(start(false)?, &serde_json::to_vec(plan)?, &log, |n| {
            if Some(n) == tamper {
                Ok(vec![])
            } else {
                Ok(snapshots[&n].clone())
            }
        })
    };
    for n in values {
        assert!(replay(&preview, Some(n)).is_err());
    }
    let book = replay(&preview, None)?;
    assert!(pending(&book, &[37]).is_err());
    let mut changed = preview;
    changed["numeric_keys"]["37"][0] = "Other".into();
    assert!(replay(&changed, None).is_err());
    Ok(())
}

#[test]
fn catalog_regression_requires_replayed_measurements_for_every_discovered_cell() -> Result<()> {
    let book = attach_trial(
        qc::Catalog::from_target(&verification_catalog())?,
        plan(false)?,
        &mut Receiver::new(Failure::None, false)?,
    )?;
    assert_eq!(book.regression(2, false)?["working_plans"], 0);
    assert!(book.regression(2, true).is_err());
    let book = attach_trial(
        book,
        VerificationPlan::new(start(false)?, 8, &[38], 0, false, Default::default())?,
        &mut Receiver::new(Failure::SharedBypass, false)?,
    )?;
    let report = book.regression(2, true)?;
    assert_eq!(report["working_plans"], 2);
    assert_eq!(report["working_mixed_grids"], 1);
    assert_eq!(report["numeric_working_revisions"], 1);
    assert_eq!(report["bypass_working_revisions"], 1);
    assert_eq!(report["device_writes"], 0);
    assert_eq!(report["hardware_verified"], false);
    // The exported declaration snapshot cannot substitute for the two journals.
    assert!(
        qc::Catalog::load(&book.encode()?)?
            .regression(2, true)
            .is_err()
    );
    Ok(())
}

#[test]
fn unverified_trial_uses_measured_default_only_on_an_exact_fresh_match() -> Result<()> {
    let base = || qc::Catalog::from_target(&verification_catalog());
    let book = attach_trial(
        base()?,
        plan(false)?,
        &mut Receiver::new(Failure::WrongDefault, false)?,
    )?;
    let pending =
        || VerificationPlan::unverified(start(false)?, 8, &[37], Default::default(), &book);
    let review = pending()?.review().clone();
    assert_eq!(
        review["measured_start_bits"]["37"]["Level (dB)"],
        0.1_f32.to_bits()
    );
    assert_eq!(review["max_parameter_writes"], 2);
    let mut drift = Receiver::new(Failure::None, false)?;
    assert!(attach_trial(base()?, pending()?, &mut drift).is_err());
    assert_eq!((drift.edits, drift.recalls), (1, 0));
    let mut exact = Receiver::new(Failure::Measured, false)?;
    // A new catalog, with no measurements attached, can verify the journal
    // against the new insertion and both independent scalar readbacks.
    let checked = attach_trial(base()?, pending()?, &mut exact)?;
    assert_eq!((exact.edits, exact.recalls), (3, 2));
    assert!(checked.unverified_numeric_keys(37)?.is_empty());
    assert_eq!(
        checked.summary()["isolated_tests"]["default_disagreements"],
        1
    );
    Ok(())
}

#[test]
fn measured_default_must_return_exactly_before_the_test_can_write() -> Result<()> {
    let mut probe = Receiver::new(Failure::WrongDefault, false)?;
    let book = attach_trial(
        qc::Catalog::from_target(&verification_catalog())?,
        plan(false)?,
        &mut probe,
    )?;
    assert_eq!(probe.edits, 1);
    assert_eq!(book.summary()["isolated_tests"]["default_disagreements"], 1);
    assert!(book.check_trial_device("different").is_err());
    let docs=[br#"{"format":"rigzen.tone","version":1,"name":"Test","blocks":{"R1C1":{"id":37,"controls":{"Level (dB)":-0.24}}}}"#.to_vec()];
    let check =
        || VerificationPlan::for_tone(start(false)?, 8, &docs, Default::default(), Some(&book));
    let approval = check()?.review()["plan_id"].as_str().unwrap().to_owned();
    let mut drift = Receiver::new(Failure::None, false)?;
    assert!(verify_models(&mut drift, check()?.approve(&approval)?, |_, _| Ok(())).is_err());
    assert_eq!((drift.edits, drift.recalls), (1, 0));
    let mut exact = Receiver::new(Failure::WrongDefault, false)?;
    let result = verify_models(&mut exact, check()?.approve(&approval)?, |_, _| Ok(()))?;
    assert_eq!(result["tone"]["restored_controls"], 1);
    assert_eq!((exact.edits, exact.recalls), (3, 2));
    Ok(())
}
