use super::*;
use crate::{
    source::Adjustment,
    tone::{Draft, DraftGrid, catalog_session},
};

fn synthetic(category: u32, id: u32, parameters: &[String]) -> Result<Catalog> {
    let model = format!(
        r#"<Model id="{id}" name="Synthetic">{}</Model>"#,
        parameters.concat()
    );
    let xml = format!(
        r#"<?xml version="1.0" ?><Models><Category id="{category}" name="Test">{model}</Category></Models>"#
    );
    Catalog::from_target(&crate::qc::source::repository::tests::synthetic_repo(&xml))
}

fn draft(c: &Catalog, id: u32, controls: Value) -> Result<Draft> {
    Draft::parse(
        &serde_json::to_vec(&json!({
            "format":"rigzen.tone","version":1,"name":"Example",
            "blocks":{"R1C1":{"id":id,"controls":controls}}
        }))?,
        c,
    )
}

fn edit(key: &str, value: Value) -> Adjustment {
    Adjustment {
        at: "R1C1".into(),
        control: key.into(),
        value,
        scene: None,
    }
}

#[test]
fn two_binary_switches_are_resolved_together_only_in_drafts() -> Result<()> {
    let params = [
        r#"<Parameter defaultValue="0" max="1" min="0" name="Sync" stepNames="Off,On" steps="2" type="switch"/>"#.into(),
        r#"<Parameter defaultValue="0" max="1" min="0" name="Mode" stepNames="Single,Dual" steps="2" type="switch"/>"#.into(),
        r#"<Parameter defaultValue="100" max="500" min="1" name="Time" toggleOff="0" toggleOn="1" type="float" units="ms"/>"#.into(),
        r#"<Parameter defaultValue="0" max="1" min="0" name="Note" stepNames="Short,Long" steps="2" toggleOn="0,1" type="rotarySwitch"/>"#.into(),
    ];
    let c = synthetic(6, 50102, &params)?;
    let model = &c.tone_models(Some(50102))?["models"][0];
    assert_eq!(
        model["controls"][2]["requires_all"],
        json!([
            {"control":"Mode","value":"Dual"},{"control":"Sync","value":false}
        ])
    );
    assert_eq!(model["controls"][3]["draft_only"], "multiple_switches");
    for schema in [5, 6] {
        assert_eq!(
            c.trial_for_schema(50102, schema)?
                .probes
                .iter()
                .map(|p| p.index)
                .collect::<Vec<_>>(),
            [0, 1]
        );
    }
    assert_eq!(c.regression(1, false)?["generated_controls"], 4);
    let initial = draft(&c, 50102, json!({}))?;
    let time = initial.revise(&c, "R1C1", "Time (ms)", None, json!(220))?;
    let mut grid = DraftGrid::default();
    grid.apply(&initial, None)?;
    assert_eq!(grid.apply(&time, None)?["change_count"], 3);
    assert!(
        time.revise(&c, "R1C1", "Note", None, json!("Short"))
            .is_err()
    );
    let note = time.revise_many(
        &c,
        &[
            edit("Time (ms)", json!({"inherit":true})),
            edit("Note", json!("Long")),
            edit("Sync", json!(true)),
        ],
    )?;
    assert_eq!(grid.apply(&note, None)?["change_count"], 3);
    assert_eq!(grid.preview(&note)?["change_count"], 0);
    assert!(catalog_session::rehearse(&c, &initial, &note).is_err());
    assert!(draft(&c, 50102, json!({"Time (ms)":120,"Mode":"Single"})).is_err());
    assert!(draft(&c, 50102, json!({"Note":"Short","Sync":false})).is_err());
    for bad in ["0,0", "0,1,0", "0, 1", "0,01", "3,1", "2,1", "1,5", "1,"] {
        let mut altered = params.clone();
        altered[3] = altered[3].replace("0,1", bad);
        let c = synthetic(6, 50102, &altered)?;
        assert!(draft(&c, 50102, json!({"Note":"Short"})).is_err(), "{bad}");
    }
    let mut malformed = params;
    malformed[1] = malformed[1]
        .replace("max=\"1\"", "max=\"100\"")
        .replace("/>", " units=\"%\"/>");
    let bad_mode = synthetic(6, 50102, &malformed)?;
    assert!(draft(&bad_mode, 50102, json!({"Note":"Short"})).is_err());
    Ok(())
}

fn unused(n: usize) -> Vec<String> {
    (0..n)
        .map(|i| format!(r#"<Parameter hidden="true" name="Unused{i}" type="string"/>"#))
        .collect()
}

#[test]
fn explicit_menu_steps_never_guess_a_choice_or_enable_a_native_probe() -> Result<()> {
    let params = [
        r#"<Parameter defaultValue="1" max="3" min="0" name="Mode" stepNames="Left,Right,Wide,Narrow" steps="4" type="comboBox"/>"#.into(),
        r#"<Parameter defaultValue="25" max="100" min="0" name="Mix" toggleOn="0" toggleStep="2" type="float" units="%"/>"#.into(),
        r#"<Parameter defaultValue="0" max="1" min="0" name="Reset" stepNames="Off,On" steps="2" toggleOn="0" toggleStep="0,1" type="switch"/>"#.into(),
        r#"<Parameter defaultValue="1" max="3" min="0" name="Direction" stepNames="A,B,C,D" steps="4" toggleOn="0" toggleStep="2,3" type="rotarySwitch"/>"#.into(),
    ];
    let c = synthetic(7, 50103, &params)?;
    let row = &c.tone_models(Some(50103))?["models"][0];
    assert_eq!(
        row["controls"][1]["requires"],
        json!({"control":"Mode","value":"Wide"})
    );
    assert_eq!(
        row["controls"][2]["requires_one_of"],
        json!({"control":"Mode","values":["Left","Right"]})
    );
    assert_eq!(row["controls"][3]["draft_only"], "named_mode");
    let first = draft(&c, 50103, json!({}))?;
    assert!(
        first
            .revise(&c, "R1C1", "Mix (%)", None, json!(40))?
            .yaml()?
            .contains("Mode: Wide")
    );
    assert!(draft(&c, 50103, json!({"Reset":true})).is_err());
    assert!(draft(&c, 50103, json!({"Mode":"Left","Mix (%)":40})).is_err());
    // The first field could infer Wide. Direction still needs the explicit
    // choice from the player regardless of the two fields' layout order.
    for reverse in [false, true] {
        let mut order = params.clone();
        if reverse {
            order.swap(1, 3);
        }
        let ordered = synthetic(7, 50103, &order)?;
        assert!(draft(&ordered, 50103, json!({"Mix (%)":40,"Direction":"C"})).is_err());
        draft(
            &ordered,
            50103,
            json!({"Mix (%)":40,"Direction":"C","Mode":"Wide"}),
        )?;
    }
    let reset = first.revise_many(
        &c,
        &[edit("Reset", json!(true)), edit("Mode", json!("Right"))],
    )?;
    assert!(
        reset
            .revise(&c, "R1C1", "Mode", None, json!("Wide"))
            .is_err()
    );
    assert!(catalog_session::rehearse(&c, &first, &reset).is_err());
    let changed = reset.revise_many(
        &c,
        &[
            edit("Reset", json!({"inherit":true})),
            edit("Direction", json!("C")),
            edit("Mode", json!("Narrow")),
        ],
    )?;
    assert_eq!(
        Draft::parse(changed.yaml()?.as_bytes(), &c)?.id()?,
        changed.id()?
    );
    assert_eq!(c.regression(1, false)?["generated_controls"], 4);
    assert!(c.trial(50103)?.probes.is_empty());
    for version in [5, 6] {
        let trial = c.trial_for_schema(50103, version)?;
        assert_eq!(trial.probes.len(), 1);
        assert_eq!(trial.probes[0].key, "Mode");
    }
    for declaration in [
        r#"toggleOn="0" toggleStep="4""#,
        r#"toggleOn="0" toggleStep="0,0""#,
        r#"toggleOn="0" toggleStep="1,0""#,
        r#"toggleOn="0" toggleStep="00""#,
        r#"toggleOn="0" toggleStep="1,""#,
        r#"toggleOn="0,1" toggleStep="0""#,
        r#"toggleOn="3" toggleStep="1""#,
        r#"toggleOff="0" toggleStep="2""#,
        r#"toggleOff="2" toggleOn="0" toggleStep="1""#,
        r#"toggleStep="2""#,
    ] {
        let mut bad = params.clone();
        bad[1] = bad[1].replace(r#"toggleOn="0" toggleStep="2""#, declaration);
        let c = synthetic(7, 50103, &bad)?;
        assert_eq!(
            c.query(Some(50103), None, None)?["model"]["controls"][1]["label"],
            "Mix"
        );
        assert!(
            draft(&c, 50103, json!({"Mode":"Wide","Mix (%)":42})).is_err(),
            "{declaration}"
        );
    }
    Ok(())
}

fn voices() -> Vec<String> {
    let mut params = unused(56);
    let mut chords: Vec<_> = (0..25).map(|i| format!("Example{i}")).collect();
    chords.extend([BIG_UNISON.into(), "Off".into()]);
    let mut midi: Vec<_> = (0..18).map(|i| i.to_string()).collect();
    midi[0] = "Off".into();
    let mut notes: Vec<_> = (0..29).map(|i| format!("Note{i}")).collect();
    for (index, name) in [
        (0, "-15th"),
        (7, "-8th"),
        (16, "+3rd"),
        (18, "+5th"),
        (21, "+8th"),
        (28, "+15th"),
    ] {
        notes[index] = name.into();
    }
    for (i, name, default, choices) in [(49, "VOICING", 26, chords), (50, "MIDI CH", 0, midi)] {
        params[i] = format!(
            r#"<Parameter defaultValue="{default}" max="{}" min="0" name="{name}" stepNames="{}" steps="{}" type="comboBox"/>"#,
            choices.len() - 1,
            choices.join(","),
            choices.len()
        );
    }
    for (n, default) in [4, 2, 4, 7].into_iter().enumerate() {
        let i = 7 + n * 6;
        let voice = n + 1;
        let link = 40 + n;
        params[i - 2] = format!(
            r#"<Parameter defaultValue="1" max="1" min="0" name="V{voice} ACTIVE" stepNames="No,Yes" steps="2" toggleOff="32" type="switch"/>"#
        );
        params[i] = format!(
            r#"<Parameter defaultValue="{default}" linkedSceneMode="{link}" max="14" min="-14" name="V{voice} INTERVAL" stepNames="{}" steps="29" toggleOff="32" type="rotarySwitch"/>"#,
            notes.join(",")
        );
        params[link] = format!(
            r#"<Parameter defaultValue="0" linkedSceneMode="{i}" max="24" min="-24" name="V{voice} SEMITONES" steps="49" toggleOff="32" type="float"/>"#
        );
    }
    params[32] =
        r#"<Parameter defaultValue="25" max="500" min="0" name="Glide" type="float" units="ms"/>"#
            .into();
    params
}

impl Catalog {
    pub(in crate::qc) fn synthetic_multivoicer_repo() -> Vec<u8> {
        let xml = format!(
            r#"<?xml version="1.0" ?><Models><Category id="18" name="Test"><Model id="18012" name="Synthetic">{}</Model></Category></Models>"#,
            voices().concat()
        );
        crate::qc::source::repository::tests::synthetic_repo(&xml)
    }
}

#[test]
fn multivoicer_observations_are_explicit_all_or_none_groups() -> Result<()> {
    let c = synthetic(18, 18012, &voices())?;
    let row = &c.tone_models(Some(18012))?["models"][0];
    let discovery = &row["coupled_settings"];
    assert_eq!(
        c.query(Some(18012), None, None)?["model"]["coupled_settings"],
        *discovery
    );
    assert_eq!(discovery["device_write_allowed"], false);
    let groups = discovery["groups"].as_array().unwrap();
    assert_eq!(groups.len(), 2);
    assert_eq!(
        groups[0]["observed"],
        json!({
            "VOICING":BIG_UNISON,"V1 INTERVAL":"+8th","V2 INTERVAL":"-15th",
            "V3 INTERVAL":"-8th","V4 INTERVAL":"+15th"
        })
    );
    assert_eq!(
        groups[1]["observed"],
        json!({
            "MIDI CH":"1","V1 ACTIVE":"No","V2 ACTIVE":"No","V3 ACTIVE":"No","V4 ACTIVE":"No"
        })
    );
    let original = draft(&c, 18012, json!({}))?;
    for g in groups {
        let selector = g["selector"].as_str().unwrap();
        let standalone =
            original.revise(&c, "R1C1", selector, None, g["observed"][selector].clone())?;
        assert_eq!(
            standalone.check()?["signal_chain"][0]["coupled_settings"][selector]["scope"],
            "selector_only"
        );
        assert!(!standalone.yaml()?.contains("V1 "));
        let edits = g["observed"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| edit(k, v.clone()))
            .collect::<Vec<_>>();
        let revised = original.revise_many(&c, &edits)?;
        let yaml = revised.yaml()?;
        let parsed = Draft::parse(yaml.as_bytes(), &c)?;
        assert_eq!(revised.id()?, parsed.id()?);
        assert_eq!(
            revised.check()?["signal_chain"][0]["coupled_settings"][selector]["scope"],
            "observed_group"
        );
        let mut grid = DraftGrid::default();
        grid.apply(&original, None)?;
        let applied = grid.apply(&revised, None)?;
        assert_eq!(applied["request_count"], 0);
        assert_eq!(applied["change_count"], 5);
        assert_eq!(grid.apply(&parsed, None)?["change_count"], 0);
        assert!(catalog_session::rehearse(&c, &original, &revised).is_err());
        assert!(original.revise_many(&c, &edits[..4]).is_err());
        assert!(
            revised
                .revise(&c, "R1C1", selector, None, json!("Off"))
                .is_err()
        );
        assert!(
            revised
                .revise(&c, "R1C1", &edits[2].control, None, json!({"inherit":true}))
                .is_err()
        );
        assert_eq!(grid.current()?.id()?, revised.id()?);
    }
    for schema in [4, 5, 6] {
        assert!(
            c.trial_for_schema(18012, schema)?
                .probes
                .iter()
                .all(|p| p.index == 32)
        );
    }
    let mut both = groups[0]["observed"].clone();
    both["MIDI CH"] = json!("1");
    assert!(draft(&c, 18012, both).is_err());
    for bad in [
        json!({"MIDI CH":1}),
        json!({"V1 ACTIVE":"No"}),
        json!({"V1 SEMITONES":0}),
        json!({"V1 INTERVAL":{"A":"+8th"}}),
    ] {
        assert!(draft(&c, 18012, bad).is_err());
    }
    Ok(())
}

#[test]
fn declaration_drift_never_relabels_a_collateral_change() -> Result<()> {
    for (index, before, after, selector) in [
        (49, BIG_UNISON, "Different", "VOICING"),
        (
            40,
            "linkedSceneMode=\"7\"",
            "linkedSceneMode=\"13\"",
            "VOICING",
        ),
        (19, "-8th", "Changed", "VOICING"),
        (50, "Off,1,2", "Off,2,1", "MIDI CH"),
        (5, "No,Yes", "Yes,No", "MIDI CH"),
        (11, "max=\"1\"", "hidden=\"true\" max=\"1\"", "MIDI CH"),
    ] {
        let mut params = voices();
        params[index] = params[index].replace(before, after);
        let c = synthetic(18, 18012, &params)?;
        let row = &c.tone_models(Some(18012))?["models"][0];
        assert!(
            row["coupled_settings"]["groups"]
                .as_array()
                .unwrap()
                .iter()
                .all(|g| g["selector"] != selector)
        );
        assert!(c.trial_for_schema(18012, 6)?.probes.is_empty());
    }
    Ok(())
}

#[test]
fn looper_menus_are_draft_only_and_action_addresses_never_become_settings() -> Result<()> {
    let mut params = unused(23);
    params[0]=r#"<Parameter defaultValue="0" max="1" min="0" name="RECORD OVERDUB" stepNames="Off,On" steps="2" type="switch"/>"#.into();
    params[1] =
        r#"<Parameter defaultValue="0" max="1" min="0" name="PLAY STOP" type="float" units=""/>"#
            .into();
    for (index, name) in [
        (8, "PLAYBACK LEVEL"),
        (9, "OVERDUB LEVEL"),
        (12, "THRESHOLD"),
    ] {
        params[index] = format!(
            r#"<Parameter defaultValue="0" max="0" min="-50" name="{name}" type="float" units="dB"/>"#
        );
    }
    let length = (1..=32)
        .map(|i| format!("{i} Bars"))
        .collect::<Vec<_>>()
        .join(",");
    for (index, name, kind, labels) in [
        (13, "RECORD MODE", "switch", "Momentary,Toggle"),
        (14, "OVERDUB MODE", "switch", "Momentary,Toggle"),
        (15, "DUPLICATE MODE", "switch", "Free,Sync"),
        (16, "PUNCH MODE", "switch", "Momentary,Toggle"),
        (17, "ROUTING MODE", "rotarySwitch", "Grid,External"),
        (
            18,
            "QUANTIZE",
            "rotarySwitch",
            "OFF,1 Beat,2 Beats,3 Beats,4 Beats,5 Beats,6 Beats,7 Beats,8 Beats,16 Beats",
        ),
        (19, "MIDI CLOCK START", "switch", "OFF,ON"),
        (20, "PRE ROLL", "rotarySwitch", "OFF,1 BAR, 2 BARS, 4 BARS"),
        (21, "METRONOME MUTE", "toggleButton", "MUTE,UNMUTE"),
        (22, "REC. LENGTH", "rotarySwitch", &format!("OFF,{length}")),
    ] {
        let steps = labels.split(',').count();
        params[index] = format!(
            r#"<Parameter defaultValue="0" max="{}" min="0" name="{name}" stepNames="{labels}" steps="{steps}" type="{kind}"/>"#,
            steps - 1
        );
    }
    let c = synthetic(27, 27000, &params)?;
    let model = &c.tone_models(Some(27000))?["models"][0];
    assert_eq!(model["looper"]["draft_menus"].as_array().unwrap().len(), 8);
    assert_eq!(model["looper"]["transport"], false);
    assert_eq!(model["catalog_session"]["shared_bypass"], false);
    assert_eq!(c.regression(1, false)?["generated_controls"], 11);
    assert_eq!(
        c.trial_for_schema(27000, 4)?
            .probes
            .iter()
            .map(|p| p.index)
            .collect::<Vec<_>>(),
        [8, 9, 12]
    );
    for schema in [5, 6] {
        assert!(c.trial_for_schema(27000, schema)?.probes.is_empty());
    }
    let first = draft(&c, 27000, json!({}))?;
    let next = first.revise_many(
        &c,
        &[
            edit("OVERDUB LEVEL (dB)", json!(-4)),
            edit("RECORD MODE", json!("Momentary")),
            edit("QUANTIZE", json!("4 Beats")),
            edit("PRE ROLL", json!("2 BARS")),
            edit("METRONOME MUTE", json!("MUTE")),
            edit("REC. LENGTH", json!("8 Bars")),
        ],
    )?;
    assert_eq!(
        next.check()?["signal_chain"][0]["draft_only"]
            .as_object()
            .unwrap()
            .len(),
        5
    );
    assert_eq!(Draft::parse(next.yaml()?.as_bytes(), &c)?.id()?, next.id()?);
    assert!(catalog_session::rehearse(&c, &first, &next).is_err());
    for controls in [
        json!({"RECORD OVERDUB":true}),
        json!({"PLAY STOP":1}),
        json!({"MIDI CLOCK START":true}),
        json!({"ROUTING MODE":"External"}),
        json!({"METRONOME MUTE":false}),
        json!({"QUANTIZE":{"A":"4 Beats"}}),
        json!({"REC. LENGTH":"33 Bars"}),
    ] {
        assert!(draft(&c, 27000, controls).is_err());
    }
    Ok(())
}
