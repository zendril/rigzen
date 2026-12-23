use super::*;
use crate::h90::{
    builder,
    install::{self, CaptureStep, Delivery, Submission, guarded_target, packet},
    source::{Definition, tests::program},
};

const ORDER: [u8; 2] = [16, 2];

fn prepared(parallel: bool) -> Result<Pair> {
    let before = guarded_target()?;
    let mut manual = Definition::read(&program(parallel, Some(42)))?;
    manual.name = "Second".into();
    let programs = BTreeMap::from([(16, Definition::read(&program(false, None))?), (2, manual)]);
    let policy = Policy {
        allowed: ORDER.into(),
        init_sha256: Some(digest(&before.entries[&16].raw)),
    };
    let plan = before.plan("pair", &programs, &policy)?;
    let stage = plan.stage(&before, plan.report()["plan_id"].as_str().unwrap())?;
    plan.pair(
        ORDER,
        BTreeMap::from([(16, "load".into()), (2, "manual".into())]),
        PairInput::Joint(stage),
    )
}

// Deliver real staged requests to a detached receiver. It assigns new
// saved IDs and returns an independently encoded change notification.
struct Memory {
    current: Playlist,
    submitted: Vec<u8>,
    slot: u8,
    intent: Vec<u8>,
}
impl Delivery for Memory {
    fn observe(&mut self, _: CaptureStep) -> Result<Playlist> {
        Ok(self.current.clone())
    }
    fn journal(&mut self, intent: &Value) -> Result<()> {
        self.intent = serde_json::to_vec_pretty(intent)?;
        Ok(())
    }
    fn submit(&mut self, request: Submission<'_>) -> Result<Vec<u8>> {
        let s = self.slot;
        self.submitted.push(s);
        let old = self.current.entries[&s].clone();
        self.current.manifest = None;
        install::receive(&mut self.current, s, request.into_bytes(), &old)?;
        self.current.manifest = Some(digest(&[s]));
        packet::simulated_response(&self.current.list, s, &old, &self.current.entries[&s])
    }
}

impl Memory {
    fn start(pair: &Pair) -> Self {
        Self {
            current: pair.plan.before.clone(),
            submitted: Vec::new(),
            slot: 0,
            intent: Vec::new(),
        }
    }
    fn child(&mut self, slot: u8, permit: Permit) -> Result<PairObservation> {
        self.slot = slot;
        let before = self.current.clone();
        let preview = serde_json::to_vec_pretty(permit.record())?;
        permit.deliver(self)?;
        let after = self.current.clone();
        let response = packet::simulated_response(
            &before.list,
            slot,
            &before.entries[&slot],
            &after.entries[&slot],
        )?;
        Ok(PairObservation {
            before,
            preview,
            after,
            intent: self.intent.clone(),
            response: Some(response),
        })
    }
    fn active(&self, slot: u8) -> Result<Playlist> {
        let mut p = self.current.clone();
        p.working = Some(slot);
        p.working_performance = Some(builder::performance_example(&p.entries[&slot].raw, slot)?);
        p.working_sha256 = digest(&[slot, 3]);
        p.manifest = Some(digest(&[slot, 4]));
        Ok(p)
    }
}

struct Selector<'a> {
    device: &'a mut Memory,
    fault: &'static str,
    sent: &'a mut Vec<[u8; 2]>,
    intent: Vec<u8>,
}

impl install::RecallTransport for Selector<'_> {
    fn observe(&mut self, step: CaptureStep) -> Result<Playlist> {
        let mut now = self.device.current.clone();
        match (step, self.fault) {
            (CaptureStep::Before, "edit") => now.edit_marker = Some(1),
            (CaptureStep::Check, "race") => now.working_sha256 = digest(b"changed"),
            (CaptureStep::After, "other") => {
                now.entries.insert(5, now.entries[&16].clone());
            }
            (CaptureStep::After, "missing") => anyhow::bail!("no return"),
            (CaptureStep::After, "controls") => now.working_controls = None,
            _ => {}
        }
        Ok(now)
    }
    fn journal(&mut self, intent: &Value) -> Result<()> {
        ensure!(self.fault != "disk", "storage failed");
        self.intent = serde_json::to_vec_pretty(intent)?;
        Ok(())
    }
    fn select(&mut self, message: install::ProgramChange) -> Result<()> {
        let bytes = message.into_bytes();
        assert!(!self.intent.is_empty());
        self.sent.push(bytes);
        ensure!(self.fault != "error", "uncertain delivery");
        if self.fault != "ignored" {
            self.device.current = self.device.active(bytes[1] + 1)?;
        }
        Ok(())
    }
}

/// Exercise both the authorized path on the synthetic receiver and replay
/// from its journals. Replay never receives a transport or a permit.
pub(crate) fn paired_receiver(
    live: crate::source::RigPlan,
    replay: crate::source::RigPlan,
    fresh: &crate::capture::Qc,
) -> Result<(crate::source::CheckedPrograms, Playlist, Playlist, Playlist)> {
    use crate::{h90::install::RecallObservation, source::RigConfirmation};
    let id = live.review()["rig_id"].as_str().unwrap().to_owned();
    let memory = std::cell::RefCell::new(None::<Memory>);
    let mut imports = std::collections::VecDeque::new();
    let mut recalls = std::collections::VecDeque::new();
    let mut sent = vec![];
    let checked = live.deliver(
        RigConfirmation {
            rig_id: &id,
            muted: true,
            clean: true,
            confirmed_pc_map: true,
        },
        fresh,
        |pair, id| {
            let mut dev = Memory::start(&pair);
            let receipt = pair.deliver(id, true, |s, p| {
                let log = dev.child(s, p)?;
                imports.push_back(log.clone());
                Ok(log)
            })?;
            memory.replace(Some(dev));
            Ok(receipt)
        },
        |slot, permit| {
            let mut handle = memory.borrow_mut();
            let dev = handle.as_mut().unwrap();
            let before = dev.current.clone();
            let mut transport = Selector {
                device: dev,
                fault: "success",
                sent: &mut sent,
                intent: vec![],
            };
            let mut expected = permit.deliver(&mut transport)?;
            let intent = transport.intent;
            let log = RecallObservation {
                before,
                intent,
                after: dev.current.clone(),
            };
            expected["feedback"] = serde_json::Value::Null;
            assert_eq!(log.selection_receipt(slot, None)?, expected);
            assert!(log.selection_receipt(slot, Some((&[], &[]))).is_err());
            let mut stale = log.clone();
            stale.after = stale.before.clone();
            assert!(stale.selection_receipt(slot, None).is_err());
            recalls.push_back(log.clone());
            Ok(log)
        },
    )?;
    assert_eq!(sent, [[0xc0, 0], [0xc0, 2]]);
    let saved = imports[1].after.clone();
    let load = recalls[0].after.clone();
    let manual = recalls[1].after.clone();
    let recomputed = replay.verify(
        fresh,
        |pair| pair.verify(|_| Ok(imports.pop_front().unwrap())),
        |_| Ok(recalls.pop_front().unwrap()),
    )?;
    assert!(imports.is_empty() && recalls.is_empty());
    assert_eq!(
        recomputed.report()["program_observations"],
        checked.report()["program_observations"]
    );
    assert_eq!(recomputed.report()["offline_only"], true);
    Ok((checked, saved, load, manual))
}

#[test]
fn standalone_selection_needs_an_exact_stored_source_and_a_fresh_checked_state() -> Result<()> {
    let pair = prepared(false)?;
    let mut dev = Memory::start(&pair);
    let requested = pair.plan.create[&ORDER[0]].clone();
    let id = pair.review()["pair_id"].as_str().unwrap().to_owned();
    let saved = pair.deliver(&id, true, |s, p| dev.child(s, p))?;
    let baseline = saved.saved;
    let slot = ORDER[0];
    let select = |p: &Definition| install::Selection::new(&baseline, slot, p, "reviewed");
    let mut other = requested.clone();
    other.name = "Another".into();
    assert!(select(&other).is_err());
    assert!(install::Selection::new(&baseline, 1, &requested, "x").is_err());
    let id = select(&requested)?.preview()["selection_id"]
        .as_str()
        .unwrap()
        .to_string();
    for (review, muted, clean, mapped) in [
        ("wrong", true, true, true),
        (&id[..], false, true, true),
        (&id, true, false, true),
        (&id, true, true, false),
    ] {
        assert!(
            select(&requested)?
                .deliver(review, muted, clean, mapped, |_| panic!(
                    "must not open MIDI"
                ))
                .is_err()
        );
    }
    for fault in ["disk", "race", "ignored", "other", "controls", "success"] {
        dev.current = baseline.clone();
        let mut sent = vec![];
        let mut transport = Selector {
            device: &mut dev,
            fault,
            sent: &mut sent,
            intent: vec![],
        };
        let result =
            select(&requested)?.deliver(&id, true, true, true, |p| p.deliver(&mut transport));
        let intent = transport.intent;
        assert_eq!(
            sent.len(),
            if matches!(fault, "disk" | "race") {
                0
            } else {
                1
            }
        );
        if fault == "success" {
            assert_eq!(sent, [[0xc0, slot - 1]]);
            let mut log = install::RecallObservation {
                before: baseline.clone(),
                intent,
                after: dev.current.clone(),
            };
            let verified = select(&requested)?.verify(&log)?;
            assert_eq!(verified["working_controls_matched"], 10);
            assert_eq!(verified["saved_positions_compared"], 99);
            assert_eq!(result?["slot"], slot);
            log.intent.push(b' ');
            assert!(select(&requested)?.verify(&log).is_err());
        } else {
            assert!(result.is_err())
        }
    }
    Ok(())
}

#[test]
fn independent_init_files_require_both_position_specific_digests() -> Result<()> {
    let mut before = guarded_target()?;
    let programs = prepared(false)?.plan.create;
    // Two prior direct initializations can return distinct program identities.
    for slot in ORDER {
        let mut ids = before.entries[&slot].ids.clone();
        ids.program = install::synthetic(&format!("saved-{slot}"));
        let saved =
            install::Entry::decode_target(builder::empty(&ids)?.into(), before.device_profile()?)?;
        before.entries.insert(slot, saved);
    }
    let left = before.init_digest(2)?;
    let right = before.init_digest(16)?;
    assert_ne!(left, right);
    let mut declarations = (1..=98)
        .filter(|n| !ORDER.contains(n))
        .map(|n| (n, programs[&2].clone()))
        .collect::<BTreeMap<_, _>>();
    let (report, eligible) = before.survey_slots(&declarations)?;
    assert!(eligible);
    assert_eq!(report["has_same_template_pair"], false);
    declarations.insert(2, programs[&2].clone());
    assert!(!before.survey_slots(&declarations)?.1);

    let plan_for = |pin: String| {
        before.plan(
            "pair",
            &programs,
            &Policy {
                allowed: ORDER.into(),
                init_sha256: Some(pin),
            },
        )
    };
    for pin in [
        left.clone(),
        right.clone(),
        format!("2={right},16={left}"),
        format!("2={left},16={left}"),
        format!("2={left},2={right}"),
        format!("16={right},2={left}"),
        format!("2={left},16={right},23={left}"),
    ] {
        let blocked = plan_for(pin)?;
        assert_eq!(blocked.report()["can_stage"], false);
        assert!(
            blocked
                .stage(&before, blocked.report()["plan_id"].as_str().unwrap())
                .is_err()
        );
    }
    let pins = format!("2={left},16={right}");
    let plan = plan_for(pins.clone())?;
    let stage = plan.stage(&before, plan.report()["plan_id"].as_str().unwrap())?;
    let pair = plan.pair(
        ORDER,
        BTreeMap::from([(16, "load".into()), (2, "manual".into())]),
        PairInput::Joint(stage),
    )?;
    assert_eq!(pair.review()["init_sha256"], pins);
    let mut drifted = before.clone();
    drifted.entries.insert(2, before.entries[&1].clone());
    assert!(pair.single(&drifted, 2).is_err());
    let mut dev = Memory::start(&pair);
    let id = pair.review()["pair_id"].as_str().unwrap().to_owned();
    let done = pair.deliver(&id, true, |slot, p| dev.child(slot, p))?;
    assert_eq!(dev.submitted, ORDER);
    let receipt = done.with_recalls(&dev.active(16)?, &dev.active(2)?)?;
    assert_eq!(receipt.report()["saved"]["other_slots_unchanged"], 97);
    Ok(())
}

#[test]
fn saved_pair_can_be_compiled_without_the_existing_program_catalog() -> Result<()> {
    let pair = prepared(false)?;
    let mut baseline = pair.plan.before.clone();
    let requests = pair.plan.create.clone();
    let mut dev = Memory::start(&pair);
    let id = pair.review()["pair_id"].as_str().unwrap().to_owned();
    let saved = pair.deliver(&id, true, |slot, p| dev.child(slot, p))?;
    // Disable the ordinary catalog assembled from playlist entries. Only
    // independently read effect metadata can supply effect references.
    baseline.catalog = crate::h90::install::Catalog::default();
    let check = baseline.verify_source_pair(&saved.saved, ORDER, &requests)?;
    assert_eq!(check["distinct_new_program_and_side_ids"], 6);
    assert_eq!(check["roles"][1]["slot"], ORDER[1]);
    let mut altered = requests.clone();
    altered.get_mut(&ORDER[0]).unwrap().name = "Changed".into();
    assert!(
        baseline
            .verify_source_pair(&saved.saved, ORDER, &altered)
            .is_err()
    );
    let mut alias = saved.saved.clone();
    alias.entries.get_mut(&ORDER[1]).unwrap().ids.program =
        baseline.entries[&99].ids.program.clone();
    assert!(
        baseline
            .verify_source_pair(&alias, ORDER, &requests)
            .is_err()
    );
    let mut collision = saved.saved.clone();
    collision
        .entries
        .insert(5, saved.saved.entries[&ORDER[0]].clone());
    assert!(
        baseline
            .verify_source_pair(&collision, ORDER, &requests)
            .is_err()
    );
    baseline.profile = None;
    assert!(
        baseline
            .verify_source_pair(&saved.saved, ORDER, &requests)
            .is_err()
    );
    Ok(())
}

#[test]
fn descriptors_drive_both_creates_and_reject_a_mismatched_second_route_before_delivery()
-> Result<()> {
    use crate::h90::source::tests::effects;
    let base = guarded_target()?;
    let policy = Policy {
        allowed: ORDER.into(),
        init_sha256: Some(digest(&base.entries[&ORDER[0]].raw)),
    };
    let first = Definition::read(&effects(false))?;
    let mut second = Definition::read(&effects(true))?;
    second.name = "Rotor pair".into();
    let requested = BTreeMap::from([(ORDER[0], first), (ORDER[1], second)]);
    let ready = |programs: &BTreeMap<u8, Definition>| -> Result<Pair> {
        let plan = base.plan("test", programs, &policy)?;
        let stage = plan.stage(&base, plan.report()["plan_id"].as_str().unwrap())?;
        plan.pair(
            ORDER,
            BTreeMap::from([(16, "primary".into()), (2, "alternative".into())]),
            PairInput::Joint(stage),
        )
    };
    let mut other = requested.clone();
    other.get_mut(&ORDER[1]).unwrap().routing = "parallel".into();
    assert!(ready(&other).is_err());
    let pair = ready(&requested)?;
    let id = pair.review()["pair_id"].as_str().unwrap().to_owned();
    let mut dev = Memory::start(&pair);
    let saved = pair.deliver(&id, true, |slot, p| dev.child(slot, p))?;
    assert_eq!(dev.submitted, ORDER);
    let verified = base.verify_source_pair(&saved.saved, ORDER, &requested)?;
    assert_eq!(verified["distinct_new_program_and_side_ids"], 6);
    for (slot, count) in [(ORDER[0], 12), (ORDER[1], 22)] {
        let actual = &saved.saved.entries[&slot].raw;
        assert!(Definition::read(actual)? == requested[&slot]);
        assert_eq!(
            crate::recipe::effects(&crate::h90::parse_native(actual)?)?
                .1
                .len(),
            count
        );
    }
    for (slot, before) in &base.entries {
        if !ORDER.contains(slot) {
            assert!(before == &saved.saved.entries[slot]);
        }
    }
    Ok(())
}

#[test]
fn inspecting_either_missing_recall_never_fills_the_delivery_gap() -> Result<()> {
    let pair = prepared(false)?;
    // Re-open the same staged identities. A new stage would have different
    // program IDs and must not validate this pair's receipts.
    let policy = Policy {
        allowed: ORDER.into(),
        init_sha256: Some(digest(&pair.plan.before.entries[&16].raw)),
    };
    let replay = pair
        .plan
        .before
        .plan("pair", &pair.plan.create, &policy)?
        .pair(
            ORDER,
            pair.sources.clone(),
            PairInput::Joint(Staged {
                report: pair.stage.report.clone(),
                programs: pair.stage.programs.clone(),
            }),
        )?;
    let mut device = Memory::start(&pair);
    let id = pair.review()["pair_id"].as_str().unwrap().to_owned();
    let mut logs = std::collections::VecDeque::new();
    let saved = pair.deliver(&id, true, |slot, p| {
        let observed = device.child(slot, p)?;
        logs.push_back(observed.clone());
        Ok(observed)
    })?;
    let mut sent = vec![];
    let mut history = Vec::new();
    saved.check_recalls("review", true, |_, p| {
        let before = device.current.clone();
        let mut selector = Selector {
            device: &mut device,
            fault: "success",
            sent: &mut sent,
            intent: vec![],
        };
        p.unwrap().deliver(&mut selector)?;
        let intent = selector.intent;
        let log = install::RecallObservation {
            before,
            intent,
            after: device.current.clone(),
        };
        history.push(log.clone());
        Ok(log)
    })?;
    assert_eq!(sent.len(), 2);
    let replay = replay.verify(|_| Ok(logs.pop_front().unwrap()))?;
    for i in 0..2 {
        let prior = if i == 1 { history.first() } else { None };
        let log = &history[i];
        let matched = replay.inspect_recall("review", prior, log)?;
        assert_eq!(matched["requested_slot"], ORDER[i]);
        assert_eq!(matched["verified_preceding_recalls"], i);
        assert_eq!(matched["outcome"], "requested_program_observed");
        for field in [
            "retry_allowed",
            "resume_allowed",
            "delivery_proven",
            "session_complete",
            "device_write_allowed",
        ] {
            assert_eq!(matched[field], false);
        }
        let mut other = log.clone();
        other.after = other.before.clone();
        assert_eq!(
            replay.inspect_recall("review", prior, &other)?["outcome"],
            "previous_program_observed"
        );
        other.after = history[1 - i].after.clone();
        if i == 0 {
            assert_eq!(
                replay.inspect_recall("review", prior, &other)?["outcome"],
                "different_program_observed"
            );
        }
        other.after.edit_marker = Some(1);
        assert!(replay.inspect_recall("review", prior, &other).is_err());
        let mut changed = log.clone();
        changed
            .after
            .entries
            .insert(5, log.after.entries[&16].clone());
        assert!(replay.inspect_recall("review", prior, &changed).is_err());
        assert!(replay.inspect_recall("wrong", prior, log).is_err());
        assert!(
            replay
                .inspect_recall("review", prior, &history[1 - i])
                .is_err()
        );
    }
    Ok(())
}

#[test]
fn only_two_ordered_role_recalls_can_advance_after_imports() -> Result<()> {
    for (fault, count) in [
        ("edit", 0),
        ("disk", 0),
        ("race", 0),
        ("ignored", 1),
        ("other", 1),
        ("missing", 1),
        ("controls", 1),
        ("error", 1),
        ("intent", 1),
        ("success", 2),
    ] {
        let pair = prepared(false)?;
        let mut dev = Memory::start(&pair);
        let id = pair.review()["pair_id"].as_str().unwrap().to_owned();
        let done = pair.deliver(&id, true, |slot, p| dev.child(slot, p))?;
        let mut sent = vec![];
        let result = done.check_recalls("rig", true, |_, permit| {
            let before = dev.current.clone();
            let mut selector = Selector {
                device: &mut dev,
                fault,
                sent: &mut sent,
                intent: vec![],
            };
            permit.unwrap().deliver(&mut selector)?;
            let mut intent = selector.intent;
            if fault == "intent" {
                intent.push(0);
            }
            Ok(install::RecallObservation {
                before,
                intent,
                after: dev.current.clone(),
            })
        });
        assert_eq!(sent.len(), count, "{fault}");
        assert_eq!(
            result.is_ok(),
            fault == "success",
            "{fault} {:?}",
            result.as_ref().err()
        );
        if let Ok(receipt) = result {
            assert_eq!(sent, [[0xc0, 15], [0xc0, 1]]);
            assert_eq!(receipt.report()["active_programs_checked"], true);
            assert_eq!(receipt.report()["manual_pairing_verified"], false);
        }
    }
    Ok(())
}

#[test]
fn order_is_defined_by_roles_and_both_recalls_must_use_the_final_playlist() -> Result<()> {
    let pair = prepared(false)?;
    let mut dev = Memory::start(&pair);
    assert_eq!(pair.review()["import_order"], json!(ORDER));
    let id = pair.review()["pair_id"].as_str().unwrap().to_owned();
    let mut first = None;
    let done = pair.deliver(&id, true, |slot, p| {
        let observed = dev.child(slot, p)?;
        if slot == ORDER[0] {
            first = Some(dev.active(slot)?);
        }
        Ok(observed)
    })?;
    assert_eq!(dev.submitted, ORDER);
    assert_eq!(done.report()["saved"]["other_slots_unchanged"], 97);
    assert_eq!(
        done.report()["transitions"][0]["after_sha256"],
        done.report()["transitions"][1]["prior_sha256"]
    );
    assert!(
        done.saved
            .check_selection(&done.saved.fingerprint()?, &first.unwrap(), Some(16))
            .is_err()
    );
    let checked = done.with_recalls(&dev.active(16)?, &dev.active(2)?)?;
    assert_eq!(checked.report()["active_programs_checked"], true);
    assert_eq!(checked.report()["manual_pairing_verified"], false);
    assert_eq!(checked.report()["hardware_acceptance_passed"], false);
    Ok(())
}

#[test]
fn reconciliation_identifies_the_last_intent_without_releasing_the_next_permit() -> Result<()> {
    let pair = prepared(false)?;
    let mut dev = Memory::start(&pair);
    let child = |dev: &mut Memory, slot| -> Result<PairObservation> {
        let (single, _) = pair.single(&dev.current, slot)?;
        let id = single.preview()["create_id"].as_str().unwrap().to_owned();
        dev.child(slot, single.authorize(&id, true)?)
    };
    let mut first = child(&mut dev, 16)?;
    let mut last = child(&mut dev, 2)?;
    last.response = None;
    let checked = pair.reconcile(Some(&first), &last)?;
    assert_eq!(checked["verified_predecessors"], 1);
    assert_eq!(checked["last_intent"]["response"], "missing");
    assert_eq!(
        checked["last_intent"]["matching_candidate_and_preservation"],
        true
    );
    assert_eq!(checked["continuation_allowed"], false);
    assert!(pair.reconcile(None, &last).is_err());
    first.response = None;
    assert!(pair.reconcile(Some(&first), &last).is_err());
    assert_eq!(pair.reconcile(None, &first)?["last_intent"]["slot"], 16);
    Ok(())
}

#[test]
fn a_missing_reply_or_inconsistent_first_journal_never_releases_the_next_permit() -> Result<()> {
    assert!(
        prepared(true).is_err(),
        "a parallel second program must fail before any submission"
    );
    for mode in [
        "missing",
        "drift",
        "prior",
        "intent",
        "preview",
        "other",
        "stale",
        "unconfirmed",
    ] {
        let pair = prepared(false)?;
        let mut dev = Memory::start(&pair);
        let id = pair.review()["pair_id"].as_str().unwrap().to_owned();
        let id = if mode == "stale" { "old" } else { &id };
        let result = pair.deliver(id, mode != "unconfirmed", |s, p| {
            let mut log = dev.child(s, p)?;
            match mode {
                "missing" => log.response = None,
                "drift" => log.after.working_sha256 = digest(b"changed"),
                "prior" => log.before.manifest = None,
                "intent" => log.intent.push(0),
                "preview" => log.preview.push(0),
                "other" => {
                    log.after.entries.insert(25, log.after.entries[&s].clone());
                }
                _ => unreachable!(),
            }
            Ok(log)
        });
        assert!(result.is_err(), "{mode}");
        if matches!(mode, "stale" | "unconfirmed") {
            assert!(dev.submitted.is_empty())
        } else {
            assert_eq!(dev.submitted, [16], "{mode}");
        }
    }
    Ok(())
}
