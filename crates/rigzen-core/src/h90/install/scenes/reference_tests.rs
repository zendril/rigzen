use super::*;
use crate::{
    digest,
    h90::{
        Buffer,
        builder::{self, Effect, Ids, NativeProgram, Object},
        comparison, factory,
        install::{
            CaptureStep, DeviceProfile, Entry, ProgramChange, RecallObservation, RecallTransport,
            guarded_target, synthetic,
        },
        parse_native,
        source::tests::program,
        sysex,
    },
};

const SLOT: u8 = 42;

struct Sample {
    playlist: Playlist,
    snapshot: Vec<u8>,
    events: Vec<u8>,
}

// Construct a genuine synthetic playlist, working response and notification
// pair. Decode each view independently through the target archive reader.
fn fixture() -> Result<(Sample, Sample, Sample)> {
    let mut before = guarded_target()?;
    let old = before.profile.take().unwrap();
    let mut catalog = [(4, "Room"), (10, "Thru"), (1, "Rotary"), (4, "Spring")]
        .map(|(category, name)| {
            (
                category,
                name,
                old.effect_reference(name).unwrap().to_owned(),
            )
        })
        .to_vec();
    catalog.push((4, "Hall", synthetic("Hall")));
    for name in [
        "Wormhole",
        "SP2016 Reverb",
        "VocalShiftMIDI",
        "Mute",
        "Looper",
    ] {
        catalog.push((4, name, synthetic(name)));
    }
    let scope = &before.entries[&SLOT].ids.scope;
    let (identity, effects) =
        builder::target_example(crate::firmware::H90, "ZZ-00003", scope, &catalog)?;
    let profile = DeviceProfile::decode(&identity, &effects)?;
    let ids = |name| Ids {
        scope: scope.clone(),
        references: [
            synthetic("Hall"),
            old.effect_reference("Thru").unwrap().into(),
        ],
        ..builder::offline_ids(name)
    };
    let saved = parse_native(&program(false, None))?;
    let mut hall = Effect::read(&saved, 0)?;
    hall.code = 6160654;
    hall.label = "Hall".into();
    hall.payload = Some(serde_json::to_vec(&json!({
        "algorithm_name":"Hall","product_id":"com.eventide.h9.hall","version":"3",
        "mmix":41.5,"dcay":1.5,"size":52.5,"ldcy":1.25,"hdcy":1.5,
        "pdly":2.5,"lolv":1.0,"mdlv":2.25,"hilv":3.75,"mod_":4.25,
        "size_hot_switch":0.75,"hilv_start_exp":0.875,"hilv_end_exp":0.0
    }))?);
    hall.assignments[0].target = "tjknobs-knob8".into();
    hall.assignments[1].target = "tjknobs-knob5".into();
    let d = Definition::read(&saved.native)?;
    let mut template = NativeProgram {
        name: "Hall test".into(),
        routing: "series".into(),
        program: d.program,
        targets: d.targets,
        effects: [hall, Effect::read(&saved, 1)?],
    };

    let bytes = template.build_with(&ids("destination"))?;
    template.name = "Second hall".into();
    let other = template.build_with(&ids("other"))?;
    before
        .entries
        .insert(SLOT, Entry::decode_target(bytes.into(), &profile)?);
    before
        .entries
        .insert(SLOT + 1, Entry::decode_target(other.into(), &profile)?);
    let view = |slot| -> Result<Sample> {
        let snapshot = builder::working_recall(
            &before.list,
            before.entries.values().map(|e| (&e.ids, e.name.as_str())),
            &before.entries[&slot].raw,
            slot,
            None,
            &[],
            |_| {},
        )?;
        let reply = snapshot.split_inclusive(|&b| b == 0xf7).nth(1).unwrap();
        let mut budget = crate::MAX_INPUT_BYTES;
        let (_, mut body) = sysex::wire::decode(reply, &mut budget)?;
        let b = Buffer(&body);
        let tag = b.field_pos(b.follow(0)?, 0, 1)?.unwrap();
        body[tag] = 0x17;
        let observation = sysex::inspect(&snapshot)?;
        let tempo = observation
            .working
            .as_ref()
            .unwrap()
            .controls
            .iter()
            .find(|c| c.address == [0, 0, 23])
            .unwrap()
            .value
            .as_f64()
            .unwrap() as f32;
        let mut events = sysex::wire::frame_body(1, 0x17, body);
        events.extend(builder::tempo_event(tempo, 9));
        let report = json!({"source":"live_working_program","sysex":observation,"saved_files":99});
        let mut files = before
            .entries
            .iter()
            .map(|(slot, e)| (format!("{slot:02}.pgm90"), e.raw.to_vec()))
            .collect::<BTreeMap<_, _>>();
        files.insert("snapshot.syx".into(), snapshot.clone());
        files.insert("identity.syx".into(), identity.clone());
        files.insert("effects.syx".into(), effects.clone());
        files.insert("report.json".into(), serde_json::to_vec(&report)?);
        let playlist = Playlist::from_capture(digest(&snapshot), &files)?;
        Ok(Sample {
            playlist,
            snapshot,
            events,
        })
    };
    Ok((view(99)?, view(SLOT)?, view(SLOT + 1)?))
}

impl Playlist {
    pub(crate) fn scene_test_samples() -> Result<(Self, Self)> {
        let (a, b, _) = fixture()?;
        Ok((a.playlist, b.playlist))
    }
}

#[test]
fn hall_requires_a_unique_clean_matching_reference() -> Result<()> {
    let (prior, reference) = Playlist::scene_test_samples()?;
    let eligible = |r: &Playlist| prior.scene_programs_with_references(std::slice::from_ref(r));
    let programs = eligible(&reference)?;
    assert_eq!(
        programs["reference_requirements"],
        json!({
            "slots":[SLOT],"routing":"series","algorithms":["Hall","Thru"],
            "clean_unique_selection_required":true,"device_profile_and_identity_must_match":true,
            "saved_files_required":99,"knobs_at_native_precision_required":10,"properties_required":39,
            "controller_targets_required":12,"matching_native_controller_records_required":2,
            "matching_working_fingerprint_required":true,"notification_pair_required_on_entry_or_exit":true,
            "assignment_semantics_verified":false,"complete_working_state_verified":false
        })
    );
    assert_eq!(programs["reference_requirements"]["slots"], json!([SLOT]));
    assert_eq!(
        programs["reference_requirements"]["assignment_semantics_verified"],
        false
    );
    assert!(
        programs["programs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["slot"] == SLOT)
    );
    assert!(prior.require_alternate(SLOT).is_err());
    assert!(reference.require_known_start().is_err());
    assert!(eligible(&prior).is_err());
    assert!(
        prior
            .scene_programs_with_references(&[reference.clone(), reference.clone()])
            .is_err()
    );
    let refs = prior.scene_references(std::slice::from_ref(&reference))?;
    assert!(
        reference
            .scene_selection(SLOT, "Hall test", "sample", &refs)?
            .is_none()
    );
    assert!(
        prior
            .scene_selection(SLOT, "Wrong", "sample", &refs)
            .is_err()
    );
    assert!(
        prior
            .scene_selection(SLOT, "Hall test", "sample", &BTreeMap::new())
            .is_err()
    );
    for field in [
        "profile",
        "manifest",
        "entry",
        "aliases",
        "dirty",
        "slot",
        "working",
        "route",
        "knobs",
        "precision",
        "properties",
        "targets",
        "records",
        "mapping",
        "extra",
    ] {
        let mut bad = reference.clone();
        let report = bad.library_working.as_mut().unwrap();
        match field {
            "profile" => bad.profile = guarded_target()?.profile,
            "manifest" => bad.manifest = None,
            "entry" => {
                bad.entries.remove(&1);
            }
            "aliases" => {
                bad.entries.insert(1, bad.entries[&SLOT].clone());
            }
            "dirty" => bad.edit_marker = Some(1),
            "slot" => bad.working = Some(99),
            "working" => bad.library_working = None,
            "route" => report["routing"] = "parallel".into(),
            "knobs" => report["knobs"]["matched"] = 9.into(),
            "precision" => {
                report["knobs"]["sides"]["A"]["controls"][1]["status"] = "mismatch".into()
            }
            "properties" => report["performance"]["properties_matched"] = 38.into(),
            "targets" => report["performance"]["controller_targets_matched"] = 11.into(),
            "records" => report["controller_records"]["matched"] = 1.into(),
            "mapping" => report["performance"]["unresolved"][0] = "other".into(),
            "extra" => report["performance"]["differences"] = json!(["extra"]),
            _ => unreachable!(),
        }
        assert!(eligible(&bad).is_err(), "{field}");
    }
    Ok(())
}

// The wire fixture produces legacy effect controls. Replace only the decoded
// effect rows with synthetic catalog objects and run the real native reader.
// No transport receipt is fabricated from this in-memory comparison.
fn unassigned(names: [&str; 2]) -> Result<(Playlist, Playlist)> {
    let (mut prior, sample, _) = fixture()?;
    let mut after = sample.playlist;
    let mut work = sysex::inspect(&sample.snapshot)?.working.unwrap();
    work.controls.retain(|c| c.address[1] != 6);
    let book: Value = serde_json::from_str(include_str!(
        "../../comparison/native_controls/profiles.json"
    ))?;
    let mut ids = after.entries[&SLOT].ids.clone();
    let profile = after.device_profile()?;
    let d = Definition::read(&program(false, None))?;
    let base = parse_native(&program(false, None))?;
    let mut native = NativeProgram {
        name: "Object test".into(),
        routing: "series".into(),
        program: d.program,
        targets: d.targets,
        effects: [Effect::read(&base, 0)?, Effect::read(&base, 1)?],
    };
    let mut modes = BTreeMap::new();
    for (bank, name) in names.into_iter().enumerate() {
        ids.references[bank] = profile.effect_reference(name).unwrap().to_owned();
        let effect = &mut native.effects[bank];
        effect.label = name.to_owned();
        effect.code = 0;
        effect.payload = None;
        effect.assignments.clear();
        if matches!(name, "Mute" | "Thru") {
            continue;
        }
        for (i, row) in book["effects"][name]["controls"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
        {
            let address = [bank as u32, 6, i as u32];
            let (kind, bits, value) = if row["kind"] == "integer" {
                (3, 1, json!(1))
            } else {
                (1, 0.25_f32.to_bits(), json!(0.25))
            };
            let mut properties = vec![(0, kind, bits)];
            if i == 0 {
                properties.extend([(1, 1, 0.5_f32.to_bits()), (2, 3, 1)]);
                modes.insert(address, BTreeMap::from([(1, 0.5_f32.to_bits()), (2, 1)]));
            }
            effect.objects.push(Object {
                name: row["saved"].as_str().unwrap().into(),
                properties,
            });
            work.controls.push(sysex::Control {
                address,
                object: row["object"].as_str().unwrap().into(),
                value,
                key: row["key"].as_str().map(str::to_owned),
                label: None,
                display: None,
                has_mapping: false,
                midi_cc: None,
            });
        }
    }
    let bytes = native.build_with(&ids)?;
    let saved = factory::program(&bytes)?;
    let reply = sample
        .snapshot
        .split_inclusive(|&b| b == 0xf7)
        .nth(1)
        .unwrap();
    let mut budget = crate::MAX_INPUT_BYTES;
    let (_, mut data) = sysex::wire::decode(reply, &mut budget)?;
    let offset = data.len();
    data.extend(&bytes);
    let b = Buffer(&data);
    let global = b.required(b.payload(0x15)?, 0)?;
    let metadata = b.required(b.follow(offset)?, 0)?;
    work.tables = comparison::Tables::read(&b, global, metadata);
    work.tables.object_modes = modes;
    work.name = saved.name.clone();
    work.preset_labels = saved.preset_labels.clone();
    let report = comparison::performance::library(&saved, &work, names)?;
    let entry = Entry::decode_target(bytes.into(), profile)?;
    after.entries.insert(SLOT, entry.clone());
    prior.playlist.entries.insert(SLOT, entry);
    after.working_sha256 = digest(&serde_json::to_vec(&work)?);
    after.library_working = Some(report);
    Ok((prior.playlist, after))
}

#[test]
fn unassigned_object_references_bind_each_layout_and_its_actual_control_count() -> Result<()> {
    for (names, count) in [
        (["Wormhole", "SP2016 Reverb"], 24),
        (["VocalShiftMIDI", "Mute"], 24),
        (["Wormhole", "Thru"], 14),
    ] {
        let (prior, reference) = unassigned(names)?;
        let refs = prior.scene_references(std::slice::from_ref(&reference))?;
        let scope = Playlist::scene_requirements(&refs);
        let layout = &scope["layouts_by_slot"][SLOT.to_string()];
        assert_eq!(layout["algorithms"], json!(names));
        assert_eq!(layout["knobs_at_native_precision_required"], count);
        assert_eq!(layout["matching_native_controller_records_required"], 0);
        assert_eq!(layout["assignments_must_be_absent"], true);
        assert_eq!(
            layout["exact_linked_values_required"],
            if count == 14 || names[1] == "Mute" {
                2
            } else {
                4
            }
        );
        assert_eq!(scope["assignment_semantics_verified"], false);
        let selection = prior
            .scene_selection(SLOT, "Object test", "review", &refs)?
            .unwrap();
        assert_eq!(selection.preview()["working_controls_expected"], count);
        assert_eq!(selection.preview()["notification_pair_required"], true);
        assert!(
            reference
                .scene_selection(SLOT, "Object test", "review", &refs)?
                .is_none()
        );
        assert!(prior.require_alternate(SLOT).is_err());
        assert!(reference.require_known_start().is_err());
    }
    Ok(())
}

#[test]
fn unassigned_references_reject_unexplained_assignments_linked_changes_and_looper() -> Result<()> {
    let (prior, reference) = unassigned(["Wormhole", "SP2016 Reverb"])?;
    for field in [
        "records",
        "unknown",
        "assignment",
        "position",
        "subdivision",
        "scalar",
        "missing",
        "address",
        "side",
        "route",
        "looper",
    ] {
        let mut p = prior.clone();
        let mut bad = reference.clone();
        let report = bad.library_working.as_mut().unwrap();
        match field {
            "records" => report["controller_records"]["working"] = 1.into(),
            "unknown" => report["performance"]["unresolved"] = json!(["unknown"]),
            "assignment" => report["performance"]["assignments"] = json!({"A":"matched"}),
            "position" => {
                report["knobs"]["sides"]["A"]["controls"][0]["linked"]["position"]["working"] =
                    json!(0.25)
            }
            "subdivision" => {
                report["knobs"]["sides"]["B"]["controls"][0]["linked"]["subdivision"]["status"] =
                    "unmapped".into()
            }
            "scalar" => report["knobs"]["sides"]["B"]["controls"][0]["working"] = json!(0.5),
            "missing" => report["knobs"]["sides"]["A"]["controls"][0]["linked"] = json!({}),
            "address" => report["knobs"]["sides"]["B"]["controls"][0]["address"] = json!([0, 6, 0]),
            "side" => report["knobs"]["sides"]["B"]["algorithm"] = "Thru".into(),
            "route" => report["routing"] = "parallel".into(),
            "looper" => {
                report["knobs"]["sides"]["B"]["algorithm"] = "Looper".into();
                for playlist in [&mut p, &mut bad] {
                    playlist.entries.get_mut(&SLOT).unwrap().ids.references[1] =
                        synthetic("Looper");
                }
            }
            _ => unreachable!(),
        }
        assert!(p.scene_programs_with_references(&[bad]).is_err(), "{field}");
    }
    Ok(())
}

struct Pedal {
    log: RecallObservation,
    checked: Playlist,
    sent: Vec<[u8; 2]>,
}

impl RecallTransport for Pedal {
    fn observe(&mut self, step: CaptureStep) -> Result<Playlist> {
        Ok(match step {
            CaptureStep::Before => self.log.before.clone(),
            CaptureStep::Check => self.checked.clone(),
            CaptureStep::After => self.log.after.clone(),
        })
    }

    fn journal(&mut self, intent: &Value) -> Result<()> {
        assert!(self.log.intent.is_empty());
        self.log.intent = serde_json::to_vec_pretty(intent)?;
        Ok(())
    }

    fn select(&mut self, change: ProgramChange) -> Result<()> {
        assert!(!self.log.intent.is_empty());
        self.sent.push(change.into_bytes());
        Ok(())
    }
}

#[test]
fn reference_transitions_bind_fresh_state_intent_and_both_notifications() -> Result<()> {
    let (ordinary, hall, _) = fixture()?;
    for (a, b, slot) in [(&ordinary, &hall, SLOT), (&hall, &ordinary, 99)] {
        let prior = &a.playlist;
        let refs = prior.scene_references(std::slice::from_ref(&hall.playlist))?;
        let build = || {
            prior
                .scene_selection(slot, &prior.entries[&slot].name, "review", &refs)?
                .context("missing change")
        };
        let id = build()?.preview()["selection_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let pedal = || Pedal {
            log: RecallObservation {
                before: prior.clone(),
                after: b.playlist.clone(),
                intent: vec![],
            },
            checked: prior.clone(),
            sent: vec![],
        };
        let mut changed = pedal();
        changed.checked.working_sha256 = digest(b"changed");
        assert!(
            build()?
                .deliver(&id, true, true, true, |p| p.deliver(&mut changed))
                .is_err()
        );
        assert!(changed.sent.is_empty());
        let mut missing = pedal();
        assert!(
            build()?
                .deliver(&id, true, true, true, |p| p.deliver(&mut missing))
                .is_err()
        );
        assert_eq!(missing.sent, [[0xc0, slot - 1]]);
        let mut live = pedal();
        let receipt = build()?.deliver(&id, true, true, true, |p| {
            let library = p.library_recall();
            assert_eq!(library, slot == SLOT);
            let mut checked = p.deliver(&mut live)?;
            checked["feedback"] = if library {
                b.playlist
                    .check_library_events(slot, &b.snapshot, &b.events)?
            } else {
                b.playlist
                    .check_recall_events(slot, &b.snapshot, &b.events)?
            };
            Ok(checked)
        })?;
        assert_eq!(live.sent, [[0xc0, slot - 1]]);
        let log = &live.log;
        let verify = |record| build()?.verify_referenced_scene(record, &b.snapshot, &b.events);
        assert!(build()?.verify(log).is_err());
        assert!(
            build()?
                .verify_referenced_scene(log, &b.snapshot, &[])
                .is_err()
        );
        assert_eq!(verify(log)?["slot"], slot);
        assert_eq!(
            log.selection_receipt(slot, Some((&b.snapshot, &b.events)))?,
            receipt
        );
        assert!(log.selection_receipt(slot, None).is_err());
        assert!(
            log.selection_receipt(slot, Some((&b.snapshot, &a.events)))
                .is_err()
        );
        let first = b.events.split_inclusive(|&v| v == 0xf7).next().unwrap();
        assert!(
            log.selection_receipt(slot, Some((&b.snapshot, first)))
                .is_err()
        );
        let mut drift = log.clone();
        drift.intent.push(b' ');
        assert!(verify(&drift).is_err());
        assert!(
            drift
                .selection_receipt(slot, Some((&b.snapshot, &b.events)))
                .is_err()
        );
        let mut drift = log.clone();
        drift.after.entries.remove(&1);
        assert!(verify(&drift).is_err());
        let mut drift = log.clone();
        if slot == SLOT {
            drift.after.working_sha256 = digest(b"changed opaque field");
        } else {
            drift.before.working_sha256 = digest(b"changed opaque field");
        }
        assert!(verify(&drift).is_err());
        let mut wrong = hall.playlist.clone();
        wrong.working_sha256 = digest(b"different clean reference");
        let other = prior.scene_references(std::slice::from_ref(&wrong))?;
        let reviewed = prior.scene_selection(slot, &prior.entries[&slot].name, "review", &other);
        if slot == SLOT {
            let candidate = reviewed?.unwrap();
            assert_ne!(candidate.preview()["selection_id"], id);
            assert!(
                candidate
                    .verify_referenced_scene(log, &b.snapshot, &b.events)
                    .is_err()
            );
        } else {
            assert!(reviewed.is_err());
        }
    }
    Ok(())
}

#[test]
fn two_referenced_programs_require_both_clean_archives_in_any_order() -> Result<()> {
    let (_, first, second) = fixture()?;
    let prior = &first.playlist;
    let target = &second.playlist;
    let slot = SLOT + 1;
    let build = |refs: &[Playlist]| -> Result<_> {
        let references = prior.scene_references(refs)?;
        let source = Playlist::scene_reference_digest(&references)?;
        prior
            .scene_selection(slot, "Second hall", &source, &references)?
            .context("missing referenced selection")
    };
    assert!(build(std::slice::from_ref(prior)).is_err());
    assert!(build(std::slice::from_ref(target)).is_err());
    let selection = build(&[prior.clone(), target.clone()])?;
    assert_eq!(
        selection.preview(),
        build(&[target.clone(), prior.clone()])?.preview()
    );
    let log = RecallObservation {
        before: prior.clone(),
        after: target.clone(),
        intent: serde_json::to_vec_pretty(selection.preview())?,
    };
    let receipt = selection.verify_referenced_scene(&log, &second.snapshot, &second.events)?;
    assert_eq!(receipt["working_controls_matched"], 10);
    assert!(
        selection
            .verify_referenced_scene(&log, &second.snapshot, &first.events)
            .is_err()
    );
    Ok(())
}
