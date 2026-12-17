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
