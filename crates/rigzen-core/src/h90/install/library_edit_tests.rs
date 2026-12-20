use super::*;
use crate::h90::{
    builder::{
        self, Ids, NativeProgram,
        factory_tests::{count, directory},
    },
    factory::Library,
    install::{DeviceProfile, Entry, guarded_target, synthetic},
    source::tests::program,
    tone::NativeLibrary,
};

const SLOT: u8 = 42;
const KNOB: [u32; 3] = [0, 6, 9];

struct Rig {
    draft: NativeDraft,
    identity: Vec<u8>,
    effects: Vec<u8>,
    before: Playlist,
}

fn fixture(level: f64) -> Result<Rig> {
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
    let template = NativeProgram {
        name: "Factory test".into(),
        routing: "series".into(),
        program: d.program,
        targets: d.targets,
        effects: [hall, Effect::read(&saved, 1)?],
    };
    let e = ids("template");
    let library = Library::replay(
        &profile,
        1,
        count(1),
        directory(&[(&e, &template.name)]),
        [(1, template.build_with(&e)?)].into(),
    )?;
    let doc = json!({"format":"rigzen.h90.draft","version":1,"name":"Hall trial","routing":"series",
        "a":{"algorithm":"Hall","reference":1,"controls":{"Mod Level":level}}});
    let draft = NativeLibrary::new(&library)?.compile(&serde_json::to_vec(&doc)?, None)?;
    let bytes = draft.build_with(&profile, &ids("destination"))?;
    before
        .entries
        .insert(SLOT, Entry::decode_target(bytes.into(), &profile)?);
    Ok(Rig {
        draft,
        identity,
        effects,
        before: before.with_profile(profile)?,
    })
}

impl Rig {
    fn observation(
        &self,
        marker: Option<u8>,
        values: &[([u32; 3], f32)],
    ) -> Result<WorkingObservation> {
        let p = &self.before;
        let syx = builder::working_recall(
            &p.list,
            p.entries.values().map(|e| (&e.ids, e.name.as_str())),
            &p.entries[&SLOT].raw,
            SLOT,
            marker,
            values,
            |_| {},
        )?;
        let report =
            json!({"source":"live_working_program","sysex":sysex::inspect(&syx)?,"saved_files":99});
        let mut files = p
            .entries
            .iter()
            .map(|(slot, e)| (format!("{slot:02}.pgm90"), e.raw.to_vec()))
            .collect::<BTreeMap<_, _>>();
        let manifest = digest(&syx);
        files.insert("snapshot.syx".into(), syx);
        files.insert("identity.syx".into(), self.identity.clone());
        files.insert("effects.syx".into(), self.effects.clone());
        files.insert("report.json".into(), serde_json::to_vec(&report)?);
        WorkingObservation::from_capture(manifest, &files)
    }

    fn first(&self, start: &WorkingObservation) -> Result<RecallObservation> {
        let selection = self.draft.library_selection(&self.before, SLOT)?;
        Ok(RecallObservation {
            before: self.before.clone(),
            after: start.inventory.clone(),
            intent: serde_json::to_vec_pretty(selection.preview())?,
        })
    }
}

#[test]
fn exact_hall_trial_repeat_and_verified_return_are_separate_operations() -> Result<()> {
    let rig = fixture(25.)?;
    let start = rig.observation(None, &[])?;
    let first = rig.first(&start)?;
    let draft = &rig.draft;
    let mut trial = draft.library_edit(&first, &start, 50)?;
    let key = trial.review()["edit_id"].as_str().unwrap().to_owned();
    let changed = rig.observation(Some(1), &[(KNOB, 50.)])?;
    let event = |n| builder::knob_events(&start.working.id, SLOT, KNOB, "mod_", n);
    assert!(trial.authorize("stale", &start).is_err());
    assert!(trial.authorize(&key, &changed).is_err());
    let frame = trial.authorize(&key, &start)?.into_bytes();
    assert_eq!(sysex::wire::decode(&frame, &mut 1024)?.0, 0x18);
    assert!(trial.authorize(&key, &start).is_err());
    assert!(trial.library_restored(&changed, &event(50)).is_err());
    assert!(trial.library_followup(&changed, &event(51), 25).is_err());
    assert!(trial.library_followup(&changed, &event(50), 30).is_err());
    let mut repeat = trial.library_followup(&changed, &event(50), 50)?;
    assert_eq!(repeat.review()["edit_count"], 0);
    let repeat_id = repeat.review()["edit_id"].as_str().unwrap().to_owned();
    assert!(repeat.authorize(&repeat_id, &changed).is_err());
    assert!(repeat.library_restored(&changed, &event(50)).is_err());
    let mut reverse = trial.library_followup(&changed, &event(50), 25)?;
    let id = reverse.review()["edit_id"].as_str().unwrap().to_owned();
    assert!(reverse.authorize(&key, &changed).is_err());
    reverse.authorize(&id, &changed)?;
    let marked = rig.observation(Some(1), &[])?;
    assert!(marked.inventory.require_known_start().is_err());
    assert!(reverse.library_restored(&marked, &[]).is_err());
    for (report, restored) in [
        (trial.verify(&changed, &event(50))?, false),
        (reverse.verify(&marked, &event(25))?, true),
        (reverse.verify(&start, &event(25))?, true),
    ] {
        let evidence = &report["verification"];
        assert_eq!(evidence["library_controls_checked"], 10);
        assert_eq!(evidence["library_assignments_checked"], 2);
        assert_eq!(evidence["library_controls_match_saved"], restored);
        assert_eq!(evidence["original_position_restored"], restored);
    }
    let proof = reverse.library_restored(&marked, &event(25))?;
    assert_eq!(proof.selection_id, trial.review()["selection_id"]);
    assert_eq!(
        proof.playlist.fingerprint()?,
        marked.inventory.fingerprint()?
    );
    let back = draft.library_restored_return(&rig.before, &first, 99, &proof)?;
    assert!(
        matches!(&proof.evidence, crate::h90::install::ReturnEvidence::Reversal(id)
        if back.preview()["library_save"]["restored_edit_sha256"] == *id)
    );
    let id = back.preview()["selection_id"].as_str().unwrap().to_owned();
    assert!(
        back.discard_interrupted_pre_delay(&id, true, true, |_| {
            panic!("a normal restoration cannot authorize discarding an interrupted exercise")
        })
        .is_err()
    );
    assert!(
        draft
            .library_restored_return(&rig.before, &first, 1, &proof)
            .is_err()
    );
    assert!(reverse.library_followup(&marked, &event(25), 30).is_err());
    Ok(())
}

#[test]
fn hall_trial_rejects_fractional_baselines_stale_or_incomplete_evidence() -> Result<()> {
    let bad = fixture(25.25)?;
    let unsafe_start = bad.observation(None, &[])?;
    assert!(
        bad.draft
            .library_edit(&bad.first(&unsafe_start)?, &unsafe_start, 42)
            .is_err()
    );
    let rig = fixture(25.)?;
    let start = rig.observation(None, &[])?;
    let first = rig.first(&start)?;
    let trial = rig.draft.library_edit(&first, &start, 50)?;
    for requested in [0, 101] {
        assert!(rig.draft.library_edit(&first, &start, requested).is_err());
    }
    for invalid in [
        rig.observation(None, &[(KNOB, 50.)])?,
        rig.observation(Some(1), &[(KNOB, 49.5)])?,
        rig.observation(Some(1), &[(KNOB, 50.), ([0, 6, 0], 22.)])?,
    ] {
        assert!(
            trial
                .verify(
                    &invalid,
                    &builder::knob_events(&start.working.id, SLOT, KNOB, "mod_", 50)
                )
                .is_err()
        );
    }
    let conflict = rig.observation(None, &[([0, 6, 0], 22.)])?;
    assert!(
        rig.draft
            .library_edit(&rig.first(&conflict)?, &conflict, 50)
            .is_err()
    );
    let mut wrong = rig.observation(None, &[])?;
    wrong.working.tables.mappings.get_mut(&[0, 6, 8]).unwrap()[4] ^= 1;
    assert!(rig.draft.library_edit(&first, &wrong, 50).is_err());
    let mut unverified = first.clone();
    unverified.intent.push(b' ');
    assert!(rig.draft.library_edit(&unverified, &start, 50).is_err());
    let mut collateral = rig.observation(Some(1), &[(KNOB, 50.)])?;
    *collateral.working_data.last_mut().unwrap() ^= 1;
    assert!(
        trial
            .verify(
                &collateral,
                &builder::knob_events(&start.working.id, SLOT, KNOB, "mod_", 50)
            )
            .is_err()
    );
    Ok(())
}
