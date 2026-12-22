//! Synthetic controller. Interpret the one CREATE and two selections
//! independently. Never open a USB or MIDI device, including on Windows.
use super::*;
use crate::{
    digest,
    qc::{
        Catalog,
        assets::{Asset, Kind},
        preset::{Block, Param, ParamValue, Preset},
        source::{
            repository::tests::{loader_catalog, verification_catalog},
            tests::neutral_grid,
        },
        sweep::Port,
        wire::vacant::Observation,
    },
};
use serde_json::json;
use std::collections::VecDeque;

const POS: u8 = 7;
const VIA: u8 = 0;
const NAME: &str = "Stage";

fn field(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut v = vec![tag];
    prost::encoding::encode_varint(body.len() as u64, &mut v);
    v.extend(body);
    v
}

fn listing(saved: bool) -> Vec<u8> {
    let mut d = field(10, b"local");
    d.extend(field(26, b"List"));
    for pos in 0..=u8::MAX {
        let mut record = vec![];
        if pos == POS && saved {
            record.extend(field(10, b"Stage.pb"));
            record.extend(field(26, NAME.as_bytes()));
        } else if pos == 3 {
            record.extend(field(10, b"Prior.pb"));
            record.extend(field(26, b"Prior"));
            record.extend([120, 3]); // opaque record data
        }
        d.extend(field(58, &record));
    }
    d
}

fn identity() -> String {
    digest(br#"["qc-device-v1","unit"]"#)
}

fn blank() -> Result<Preset> {
    let mut p = Preset::decode(neutral_grid()?.as_slice())?;
    p.name.clear();
    p.chains[0].in_portid = 1;
    p.chains[0].out_portid = 19;
    Ok(p)
}

fn tone(assets: bool) -> Result<Preset> {
    let mut p = blank()?;
    let param = |v| Param {
        param_values: vec![v; 8],
        ..Default::default()
    };
    let mut block = Block {
        hash: if assets { 14000 } else { 37 },
        params: (0..if assets { 5 } else { 3 })
            .map(|_| param(ParamValue::from_float(0.25)))
            .collect(),
        ..Default::default()
    };
    if assets {
        // Capture file_name stores the key and display name together.
        block.params.push(param(ParamValue::from_text(format!(
            "{}One",
            "a".repeat(64)
        ))));
        block.params.push(param(ParamValue::from_float(0.5)));
    }
    p.chains[0].models[0] = block;
    p.bypass[0].columns[0].scene_mode = Some(false);
    Ok(p)
}

fn raw(p: Preset) -> Vec<u8> {
    let mut bytes = if p.name.is_empty() {
        [vec![18, 0], p.encode_to_vec()].concat()
    } else {
        p.encode_to_vec()
    };
    bytes.extend([24, 0, 34, 0]);
    bytes
}

fn obs(time: u64, pos: u8, dirty: bool) -> Observation {
    Observation {
        device: identity(),
        observed_us: time,
        position: pos,
        active_scene: 0,
        dirty,
    }
}

fn empty(time: u64, list: Vec<u8>, catalog: &[u8]) -> Result<VacantGrid> {
    VacantGrid::new(obs(time, VIA, false), raw(blank()?), list, catalog.to_vec())
}

fn sample(time: u64, list: Vec<u8>, grid: Preset, catalog: &[u8]) -> Result<VacantGrid> {
    VacantGrid::new(obs(time, POS, true), raw(grid), list, catalog.to_vec())
}

fn state(grid: &VacantGrid) -> Value {
    json!({"name":NAME, "saved":false,"pending_manual_changes":[],
        "start_id":"initial","position":POS,"definition_id":"final","revision":4,
        "working_sha256":digest(grid.working_grid())})
}

fn plan(assets: bool) -> Result<CatalogSavePlan> {
    let raw = if assets {
        loader_catalog()
    } else {
        verification_catalog()
    };
    let library = if assets {
        Some(AssetLibrary::new(
            identity(),
            Catalog::from_target(&raw)?.draft_sha().into(),
            vec![Asset {
                kind: Kind::CaptureV1,
                name: "One".into(),
                key: "a".repeat(64),
                factory: true,
            }],
        )?)
    } else {
        None
    };
    let original = empty(1, listing(false), &raw)?;
    let current = sample(2, listing(false), tone(assets)?, &raw)?;
    let status = state(&current);
    CatalogSavePlan::checked(original, current, status, library, Isolation::default())
}

fn output() -> Outputs {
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
    }
}

fn evidence(plan: &CatalogSavePlan) -> Result<CatalogSaveEvidence> {
    let assets = plan.library.is_some();
    let catalog = plan.current.target_data().1;
    let named = |time, title: &str| -> Result<CreatedGrid> {
        let mut p = tone(assets)?;
        p.name = title.into();
        Ok(CreatedGrid {
            state: obs(time, POS, false),
            preset: raw(p),
            listing: listing(true),
            catalog: catalog.to_vec(),
        })
    };
    let sha = plan.library.as_ref().map(|x| x.sha256.clone());
    Ok(CatalogSaveEvidence {
        before: sample(3, listing(false), tone(assets)?, catalog)?,
        created: named(4, "")?,
        away: empty(5, listing(true), catalog)?,
        recalled: named(6, NAME)?,
        checks: CatalogSaveChecks {
            outputs: std::array::from_fn(|_| output()),
            libraries: [sha.clone(), sha],
        },
    })
}

mod reopen;

fn parallel_save() -> Result<(
    crate::tone::catalog_session::Session,
    crate::tone::Draft,
    CatalogSaveEvidence,
)> {
    let (session, draft) = crate::tone::catalog_session::Session::parallel_save_sample()?;
    let evidence = saved_reads(&session)?;
    Ok((session, draft, evidence))
}

fn saved_reads(session: &crate::tone::catalog_session::Session) -> Result<CatalogSaveEvidence> {
    let title = session.status()?["name"].as_str().unwrap().to_owned();
    let (prior, catalog) = session.current().target_data();
    let start = prior.len() - (256 - usize::from(POS)) * 2;
    let mut saved = prior.to_vec();
    let row = [
        field(10, format!("{title}.pb").as_bytes()),
        field(26, title.as_bytes()),
    ]
    .concat();
    saved.splice(start..start + 2, field(58, &row));
    let working = session.current().working_grid();
    let created = |time: u64, preset: Vec<u8>| CreatedGrid {
        state: Observation {
            device: session.current().device().into(),
            ..obs(time, POS, false)
        },
        preset,
        listing: saved.clone(),
        catalog: catalog.to_vec(),
    };
    let mut recalled = Preset::decode(working)?;
    recalled.name = title;
    let evidence = CatalogSaveEvidence {
        before: VacantGrid::example(51, POS, true, prior.to_vec(), catalog, working.to_vec())?,
        created: created(52, working.to_vec()),
        away: VacantGrid::example(
            53,
            4,
            false,
            saved.clone(),
            catalog,
            session.baseline().working_grid().to_vec(),
        )?,
        recalled: created(54, recalled.encode_to_vec()),
        checks: CatalogSaveChecks {
            outputs: std::array::from_fn(|_| output()),
            libraries: [None, None],
        },
    };
    Ok(evidence)
}

#[test]
fn parallel_session_requires_both_branches_and_all_mixer_scenes_after_recall() -> Result<()> {
    let (session, draft, mut evidence) = parallel_save()?;
    let plan = CatalogSavePlan::new(session, &draft, Isolation::default())?;
    assert_eq!(plan.review()["destination"], POS);
    assert_eq!(plan.review()["round_trip_via"]["position"], 4);
    assert_eq!(plan.review()["revision"], 2);
    let working = plan.current.working_grid();
    let recalled = Preset::decode(evidence.recalled.working_grid())?;
    let result = plan.verify(&evidence)?;
    assert_eq!(result["persisted_across_recall"], true);
    assert_eq!(result["all_records_unchanged_during_recall"], 256);
    assert_eq!(result["unrelated_records_unchanged"], 255);
    assert_eq!(result["independent_saved_bytes_verified"], false);

    let mixer = &recalled.chains[2].mixer[0];
    assert!(mixer.params[0].scene_mode);
    assert_ne!(
        mixer.params[0].param_values[0].normalized()?,
        mixer.params[0].param_values[1].normalized()?
    );
    for issue in [
        "link",
        "split",
        "merge",
        "upper",
        "lower",
        "pan",
        "scope",
        "inactive scene",
    ] {
        let mut p = Preset::decode(working)?;
        p.name = recalled.name.clone();
        match issue {
            "link" => p.chains[0].out_portid = 19,
            "split" => p.chains[2].split_control_points[0].split += 1,
            "merge" => p.chains[2].split_control_points[0].mix += 1,
            "upper" => p.chains[2].models[1].hash = 0,
            "lower" => {
                p.chains[3].models[1].params[0].param_values[7] = ParamValue::from_float(0.25)
            }
            "pan" => p.chains[2].mixer[0].params[3]
                .param_values
                .fill(ParamValue::from_float(0.5)),
            "scope" => p.chains[2].mixer[0].params[0].scene_mode = false,
            _ => {
                p.chains[2].mixer[0].params[0].param_values[1] =
                    mixer.params[0].param_values[0].clone()
            }
        }
        evidence.recalled.preset = p.encode_to_vec();
        assert!(plan.verify(&evidence).is_err(), "{issue}");
    }
    Ok(())
}

#[test]
fn creation_requires_an_exact_plan_distinct_blanks_and_empty_midi() -> Result<()> {
    let save = plan(false)?;
    assert!(save.authorize("initial").is_err());
    assert!(save.authorize("final").is_err());
    let id = save.review()["save_id"].as_str().unwrap();
    save.authorize(id)?;
    assert!(save.authorize(id).is_err());
    assert_eq!(save.review()["create_count"], 1);
    assert_eq!(save.review()["selection_count"], 2);
    assert_eq!(save.review()["round_trip_via"]["position"], VIA);
    assert_eq!(save.review()["overwrite"], false);
    let catalog = verification_catalog();
    let checked = |working: Preset, name: &str, manual: bool, isolation: Isolation| {
        let current = sample(2, listing(false), working, &catalog)?;
        let mut status = state(&current);
        status["name"] = name.into();
        if manual {
            status["pending_manual_changes"] = json!([1]);
        }
        CatalogSavePlan::checked(
            empty(1, listing(false), &catalog)?,
            current,
            status,
            None,
            isolation,
        )
    };
    for name in ["Prior", "pRioR", "CON", "../New", "Stage ", ""] {
        assert!(checked(tone(false)?, name, false, Isolation::default()).is_err());
    }
    assert!(checked(tone(false)?, NAME, true, Isolation::default()).is_err());
    let mut with_midi = tone(false)?;
    with_midi.midi_messages[0].kind = 3; // Program Change 0
    assert!(checked(with_midi, NAME, false, Isolation::default()).is_err());
    let mut invalid = tone(false)?;
    invalid.midi_messages_general_v2.pop();
    assert!(checked(invalid, NAME, false, Isolation::default()).is_err());
    let changed = checked(
        tone(false)?,
        NAME,
        false,
        Isolation {
            headphones_off: true,
            ..Default::default()
        },
    )?;
    assert_ne!(save.review()["save_id"], changed.review()["save_id"]);
    let same = VacantGrid::new(
        obs(1, POS, false),
        raw(blank()?),
        listing(false),
        catalog.clone(),
    )?;
    let current = sample(2, listing(false), tone(false)?, &catalog)?;
    let status = state(&current);
    assert!(CatalogSavePlan::checked(same, current, status, None, Isolation::default()).is_err());
    assert!(sample(2, listing(true), tone(false)?, &catalog).is_err());
    // A previous record can still own the native filename under a
    // different display title. Do not overwrite it.
    let mut other = listing(false);
    let at = other.windows(8).position(|s| s == b"Prior.pb").unwrap();
    other[at..at + 8].copy_from_slice(b"stage.PB");
    assert!(directory::available(&other, POS, NAME).is_err());
    Ok(())
}

#[test]
fn compare_exact_selector_bytes_and_bind_the_same_unit_before_and_after_recall() -> Result<()> {
    let save = plan(true)?;
    let mut e = evidence(&save)?;
    let good = save.verify(&e)?;
    assert_eq!(good["asset_inventory_checked"], true);
    assert_eq!(good["persisted_across_recall"], true);
    assert_eq!(good["independent_saved_bytes_verified"], false);
    assert_eq!(good["post_create_titles_match"], false);
    assert!(!good.to_string().contains(&"a".repeat(64)));
    for case in 0..16 {
        let mut changed = evidence(&save)?;
        let final_grid = &mut changed.recalled;
        match case {
            0 => changed.checks.libraries[0] = None,
            1 => changed.checks.libraries[1] = Some(digest(b"changed")),
            2 => changed.created.state.observed_us = 3,
            3 => final_grid.state.device = digest(b"different"),
            4 => final_grid.state.observed_us = 5,
            5 => final_grid.preset = changed.created.preset.clone(),
            6 => final_grid.preset.extend([18, 0]),
            7 => final_grid.preset.extend([248, 7, 0]),
            8 => final_grid.catalog.push(0),
            9 => changed.checks.outputs[1].ports[0].muted = Some(false),
            10 => final_grid.preset.extend(field(34, b"duplicate")),
            11 => final_grid.preset.extend(field(66, b"new metadata")),
            12 => final_grid.preset.extend(field(98, b"new tags")),
            13 => {
                final_grid.preset.truncate(final_grid.preset.len() - 2);
                final_grid.preset.extend(field(34, &[b'x'; 257]));
            }
            14 => {
                let mut p = tone(true)?;
                p.name = "Wrong".into();
                changed.created.preset = raw(p);
            }
            _ => {
                let mut p = tone(true)?;
                p.name = NAME.into();
                p.chains[0].models[0].params[5].param_values[7] =
                    ParamValue::from_text(format!("{}One", "b".repeat(64)));
                final_grid.preset = raw(p);
            }
        }
        assert!(
            save.verify(&changed).is_err(),
            "accepted corrupt evidence {case}"
        );
    }
    e.recalled.preset.truncate(e.recalled.preset.len() - 2);
    e.recalled.preset.extend(field(34, b"metadata"));
    let named = save.verify(&e)?;
    assert_eq!(named["private_metadata_changed_on_recall"], true);
    assert_ne!(named["evidence_sha256"], good["evidence_sha256"]);
    Ok(())
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Fault {
    #[default]
    None,
    Unknown(usize),
    Grid(usize),
    LateManualEdit(usize),
    LibraryUnavailable,
    Directory(usize),
    Outputs(usize),
    WrongTitle,
    AlreadyOccupied,
    ImmediateTitle,
}

#[derive(Default)]
struct Device {
    fault: Fault,
    writes: usize,
    grid_reads: usize,
    replies: VecDeque<[u8; 129]>,
}

impl Device {
    fn reply(&mut self, cmd: u16, mut data: Vec<u8>) {
        data.extend(cmd.to_le_bytes());
        data.extend([0; 6]);
        for (index, part) in data.chunks(126).enumerate() {
            let mut report = [0; 129];
            report[0] = DEVICE;
            report[1] = part.len() as u8;
            report[2] = (if index == 0 { 64 } else { 0 })
                | if (index + 1) * 126 >= data.len() {
                    128
                } else {
                    0
                };
            report[3..3 + part.len()].copy_from_slice(part);
            self.replies.push_back(report);
        }
    }

    fn grid(&mut self) -> Result<Vec<u8>> {
        self.grid_reads += 1;
        let mut p = if self.writes == 2 {
            blank()?
        } else {
            tone(false)?
        };
        if self.writes == 3 && self.fault != Fault::WrongTitle
            || self.writes == 1 && self.fault == Fault::ImmediateTitle
        {
            p.name = NAME.into();
        }
        if self.fault == Fault::Grid(self.writes) {
            p.midi_messages[0].kind = 3;
        }
        if self.fault == Fault::LateManualEdit(self.writes) && self.grid_reads > 2 {
            p.scene_labels[0] = "Changed".to_owned();
        }
        Ok(raw(p))
    }
}

impl Transport for Device {
    fn receive(&mut self, _: Duration) -> Result<Option<[u8; 129]>> {
        Ok(self.replies.pop_front())
    }
    fn send(&mut self, packet: &[u8; 129]) -> Result<()> {
        let end = usize::from(packet[1]) + 3 - 8;
        let cmd = u16::from_le_bytes([packet[end], packet[end + 1]]);
        if matches!(cmd, KEEP_ALIVE | CONNECTION) {
            return Ok(());
        }
        let body = &packet[3..end];
        let h = Request::decode(body)?;
        let mut data = Request {
            action: UPDATE,
            id: h.id,
        }
        .encode_to_vec();
        if matches!((cmd, h.action), (FILE, 0) | (POSITION, UPDATE)) {
            assert_ne!(h.id, 0);
            self.writes += 1;
            self.grid_reads = 0;
            match self.writes {
                1 => {
                    assert_eq!(cmd, FILE);
                    assert_eq!(&body[..3], &[8, 0, 16]);
                    assert_eq!(
                        &body[data.len()..],
                        b"\x18\x00\x22\x14\x0a\x05local\x20\x00\x3a\x09\x10\x07\x1a\x05Stage"
                    );
                }
                2 | 3 => {
                    assert_eq!(cmd, POSITION);
                    let to = if self.writes == 2 { VIA } else { POS };
                    assert_eq!(
                        &body[data.len()..],
                        [field(26, b"local"), vec![32, to, 40, 0]].concat()
                    );
                }
                _ => panic!("repeated QC command"),
            }
            ensure!(
                self.fault != Fault::Unknown(self.writes),
                "delivery unknown"
            );
            return Ok(());
        }
        match (cmd, h.action) {
            (VERSION, READ) => {
                data.extend(field(34, b"4.1.0"));
                data.extend(field(74, b"unit"));
                data.extend([96, 0]);
            }
            (VERSION, UPDATE) => data.extend([112, 1]),
            (MODEL_REPO, READ) if self.fault == Fault::LibraryUnavailable => {
                data.extend(field(26, &loader_catalog()))
            }
            (MODEL_REPO, READ) => data.extend(field(26, &verification_catalog())),
            (POSITION, READ) => {
                data.extend(field(26, b"local"));
                data.extend([32, if self.writes == 2 { VIA } else { POS }]);
            }
            (SCENE, READ) => data.extend([24, 0]),
            (DIRTY, READ) => data.extend([24, u8::from(self.writes == 0)]),
            (PRESET, READ) => data.extend(field(26, &self.grid()?)),
            (FILE, READ) => {
                if self.fault == Fault::LibraryUnavailable {
                    assert!(!body.ends_with(&[88, 1]));
                    anyhow::bail!("simulated QC library read failed")
                }
                let mut dir = listing(self.writes != 0 || self.fault == Fault::AlreadyOccupied);
                if self.fault == Fault::Directory(self.writes) {
                    let i = dir.windows(2).position(|f| f == [120, 3]).unwrap();
                    dir[i + 1] = 4;
                }
                data.extend([24, 0]);
                data.extend(field(34, &dir));
            }
            (3, READ) => {
                let mut ports = field(26, &[24, 0]);
                for p in output().ports {
                    let muted = self.fault != Fault::Outputs(self.writes);
                    ports.extend(field(18, &[8, p.id.unwrap() as u8, 32, u8::from(muted)]));
                }
                data.extend(field(26, &ports));
                data.extend([32, 1, 40, 1]);
            }
            _ => panic!("unexpected QC operation {cmd}"),
        }
        self.reply(cmd, data);
        Ok(())
    }
}

fn attempt(fault: Fault, stop: Option<usize>) -> Result<(usize, usize, Result<Value>)> {
    let plan = plan(fault == Fault::LibraryUnavailable)?;
    let mut device = Device {
        fault,
        ..Default::default()
    };
    let mut log = 0;
    let permit = plan.authorize(plan.review()["save_id"].as_str().unwrap())?;
    let result = save_catalog_tone(&mut device, permit, |step| {
        let n = match step {
            CatalogSaveStep::Before(_) => 0,
            CatalogSaveStep::CreateIntent => 1,
            CatalogSaveStep::Created(_) => 2,
            CatalogSaveStep::LeaveIntent => 3,
            CatalogSaveStep::Away(_) => 4,
            CatalogSaveStep::ReturnIntent => 5,
            CatalogSaveStep::Recalled(_) => 6,
            CatalogSaveStep::Checks(_) => 7,
        };
        assert_eq!(n, log);
        ensure!(stop != Some(log), "journal incomplete");
        log += 1;
        Ok(())
    });
    Ok((device.writes, log, result))
}

#[test]
fn native_create_and_both_switches_require_exact_ordered_readback() -> Result<()> {
    for mode in [Fault::None, Fault::ImmediateTitle] {
        let (writes, journal, result) = attempt(mode, None)?;
        let result = result?;
        assert_eq!((writes, journal), (3, 8));
        assert_eq!(result["saved"], true);
        assert_eq!(
            result["post_create_titles_match"],
            mode == Fault::ImmediateTitle
        );
        assert_eq!(result["unrelated_records_unchanged"], 255);
        assert_eq!(result["all_records_unchanged_during_recall"], 256);
    }
    Ok(())
}

#[test]
fn any_failed_guard_or_uncertain_delivery_stops_before_the_next_send() -> Result<()> {
    let (writes, log, result) = attempt(Fault::LibraryUnavailable, None)?;
    assert!(
        result
            .unwrap_err()
            .to_string()
            .contains("library read failed")
    );
    assert_eq!((writes, log), (0, 0));
    for n in 0..=3 {
        for fault in [Fault::Grid(n), Fault::Directory(n), Fault::Outputs(n)] {
            let (writes, _, result) = attempt(fault, None)?;
            assert!(result.is_err());
            assert_eq!(writes, n);
        }
        if n > 0 {
            let (writes, _, result) = attempt(Fault::Unknown(n), None)?;
            assert!(result.is_err());
            assert_eq!(writes, n);
        }
        if n < 3 {
            let (writes, log, result) = attempt(Fault::LateManualEdit(n), None)?;
            assert!(result.is_err());
            assert_eq!((writes, log), (n, 2 * n + 2));
        }
    }
    for (n, expected) in [0, 0, 1, 1, 2, 2, 3, 3].into_iter().enumerate() {
        let (writes, log, result) = attempt(Fault::None, Some(n))?;
        assert!(result.is_err());
        assert_eq!((writes, log), (expected, n));
    }
    for (fault, expected) in [(Fault::AlreadyOccupied, 0), (Fault::WrongTitle, 3)] {
        let (writes, _, result) = attempt(fault, None)?;
        assert!(result.is_err());
        assert_eq!(writes, expected);
    }
    Ok(())
}
