//! Synthetic program directory and read-only transport tests.
use super::*;
use crate::h90::{
    Buffer,
    factory::{Library, read_library},
    install::DeviceProfile,
    source::tests::{effects, program},
    sysex::wire,
};
use flate2::{Compression, write::ZlibEncoder};
use std::io::Write;

#[test]
fn validates_display_groups_by_unique_object_name_and_local_index() -> Result<()> {
    use crate::h90::factory::ControlGroup;
    let fixture = |last: &str, index: u8| {
        let mut w = Writer::default();
        let first = w.text("blend-obj");
        let last = w.text(last);
        let b = w.table(&[8, 7], vec![0, 0, 0, index, 0, 0, 0, 0], &[(8, last)]);
        let a = w.table(&[4], vec![0; 4], &[(4, first)]);
        let items = w.pointers(&[a, b]);
        let label = w.text("Synthetic group");
        let group = w.table(&[4, 8], vec![0; 8], &[(4, label), (8, items)]);
        let groups = w.pointers(&[group]);
        let block = w.table(&[4], vec![0; 4], &[(4, groups)]);
        let effect = w.table(&[0, 0, 0, 0, 4], vec![0; 4], &[(4, block)]);
        let data = frame(w, 0x62, effect);
        let (_, bytes) = wire::decode(&data, &mut 4096)?;
        let b = Buffer(&bytes);
        ControlGroup::decode(&b, b.payload(0x62)?)
    };
    let groups = fixture("level-obj", 1)?;
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].name, "Synthetic group");
    assert_eq!(groups[0].objects, ["blend-obj", "level-obj"]);
    assert!(fixture("blend-obj", 1).is_err());
    assert!(fixture("level-obj", 2).is_err());
    assert!(fixture("", 1).is_err());
    Ok(())
}

#[test]
fn library_layouts_and_legacy_payloads_do_not_relax_the_saved_reader() -> Result<()> {
    use crate::h90::{factory, parse};
    let mut raw = program(false, None);
    let b = Buffer(&raw);
    let side = b.required(b.follow(0)?, 2)?;
    let data = b.required(side, 0)?;
    let size = b.number(data)? as u32;
    let expected = factory::algorithm_bytes(&raw, 'A')?;
    raw[data..data + 4].copy_from_slice(&(size - 1).to_le_bytes());
    assert!(parse(&raw).is_err());
    assert!(factory::program(&raw).is_ok());
    assert_eq!(factory::algorithm_bytes(&raw, 'A')?, expected);
    assert!(factory::algorithm_bytes(&raw, 'B')?.is_none());
    assert!(factory::algorithm_bytes(&raw, 'C').is_err());
    let header = raw[4..16].to_vec();
    let mut shared = 4u32.to_le_bytes().to_vec();
    shared.extend(&raw[16..]);
    let displacement = 4 - i32::try_from(shared.len())?;
    shared[4..8].copy_from_slice(&displacement.to_le_bytes());
    shared.extend(header);
    assert!(factory::program(&shared).is_ok());
    raw[6..8].copy_from_slice(&22u16.to_le_bytes());
    assert!(factory::program(&raw).is_ok());
    raw[6..8].copy_from_slice(&24u16.to_le_bytes());
    assert!(factory::program(&raw).is_err());
    Ok(())
}

fn frame(mut w: Writer, kind: u8, payload: usize) -> Vec<u8> {
    let root = w.table(&[7, 8], vec![0, 0, 0, kind, 0, 0, 0, 0], &[(8, payload)]);
    w.push(&((w.reversed.len() + 4 - root) as u32).to_le_bytes());
    w.reversed.reverse();
    if kind == 0x62 {
        return wire::frame_body(1, kind, w.reversed);
    }
    let mut zip = ZlibEncoder::new(Vec::new(), Compression::default());
    zip.write_all(&w.reversed).unwrap();
    wire::frame_body(3, kind, zip.finish().unwrap())
}

pub(in crate::h90) fn count(n: u32) -> Vec<u8> {
    let mut w = Writer::default();
    let p = w.table(&[4, 8], [n.to_le_bytes(), 1u32.to_le_bytes()].concat(), &[]);
    frame(w, 0x62, p)
}

pub(in crate::h90) fn directory(records: &[(&Ids, &str)]) -> Vec<u8> {
    let mut w = Writer::default();
    let mut rows = vec![];
    for (ids, title) in records {
        let links = [&ids.program, *title, &ids.references[0], &ids.references[1]]
            .into_iter()
            .enumerate()
            .map(|(i, s)| (4 + i * 4, w.text(s)))
            .collect::<Vec<_>>();
        rows.push(w.table(&[4, 8, 12, 16], vec![0; 16], &links));
    }
    let list = w.pointers(&rows);
    let p = w.table(&[4], vec![0; 4], &[(4, list)]);
    frame(w, 0x66, p)
}

pub(super) fn saved(raw: &[u8]) -> Vec<u8> {
    let mut w = Writer::default();
    w.push(&raw[4..]);
    let p = w.table(&[4], vec![0; 4], &[(4, raw.len() - 16)]);
    frame(w, 0x2f, p)
}

pub(in crate::h90) fn setup() -> Result<(DeviceProfile, Vec<u8>, [Vec<u8>; 3])> {
    let id = |key| offline_ids(key).program;
    let (device, models) = target_example(
        crate::firmware::H90,
        "ZZ-00002",
        &id("scope"),
        &[
            (4, "Room", id("Room")),
            (4, "Spring", id("Spring")),
            (1, "Rotary", id("Rotary")),
            (10, "Thru", id("Thru")),
            (6, "Missing", id("Missing")),
        ],
    )?;
    let profile = DeviceProfile::decode(&device, &models)?;
    let mut single = offline_ids("one");
    let mut duo = offline_ids("two");
    let mut room = offline_ids("three");
    for ids in [&mut single, &mut duo, &mut room] {
        ids.scope = id("scope");
    }
    single.references = [id("Spring"), id("Thru")];
    duo.references = [id("Rotary"), id("Spring")];
    room.references = [id("Room"), id("Thru")];
    let title = "Same private title";
    let files = [
        (&single, effects(false)),
        (&duo, effects(true)),
        (&room, program(false, None)),
    ]
    .map(|(ids, bytes)| {
        let mut d = Definition::read(&bytes).unwrap();
        d.name = title.to_owned();
        build_with(&d, ids).unwrap()
    });
    let dir = directory(&[(&single, title), (&duo, title), (&room, title)]);
    Ok((profile, dir, files))
}

#[test]
fn selects_distinct_examples_and_replays_exact_ordinals_without_exposing_titles() -> Result<()> {
    let (profile, dir, files) = setup()?;
    for (goal, expected) in [(0, vec![]), (1, vec![2, 3]), (2, vec![1, 2, 3])] {
        let mut queries = vec![];
        let library = read_library(&profile, goal, |q| {
            let (kind, body) = wire::decode(q, &mut 512)?;
            queries.push(kind);
            let b = Buffer(&body);
            let p = b.payload(kind)?;
            Ok(match kind {
                0x61 => {
                    assert!(b.has_shape(p, &[4, 4])?);
                    count(3)
                }
                0x65 => {
                    assert_eq!(b.uint(p, 0)?, 0);
                    assert_eq!(b.uint(p, 1)?, 3);
                    dir.clone()
                }
                0x2e => {
                    let id = b.text(p, 0)?;
                    let native = files
                        .iter()
                        .find(|raw| Ids::read(raw).unwrap().0.program == id)
                        .unwrap();
                    saved(native)
                }
                _ => panic!("unexpected library query"),
            })
        })?;
        assert_eq!(
            queries,
            [
                vec![0x61, 0x65],
                vec![0x2e; expected.len()],
                vec![0x61, 0x65]
            ]
            .concat()
        );
        assert_eq!(
            library.programs.keys().copied().collect::<Vec<_>>(),
            expected
        );
        let summary = library.summary();
        assert!(!summary.to_string().contains("private title"));
        assert_eq!(
            summary["missing_algorithms"],
            serde_json::json!(["Missing"])
        );
        assert_eq!(summary["algorithms_available"], 3);
        assert_eq!(summary["algorithms_covered"], if goal == 0 { 0 } else { 3 });
        if goal > 0 {
            assert_eq!(library.program_effects(2)?, ["Rotary", "Spring"]);
            assert!(library.program_effects(0).is_err());
        }
        let checked = Library::replay(
            &profile,
            goal,
            library.count,
            library.directory,
            library.programs,
        )?;
        assert_eq!(checked.summary(), summary);
    }
    Ok(())
}

#[test]
fn both_sides_adds_the_other_spring_without_substituting_a_pinned_source() -> Result<()> {
    use crate::h90::factory::read_library_selection;
    let (profile, directory, files) = setup()?;
    assert!(read_library_selection(&profile, 0, true, |_| panic!("invalid request")).is_err());
    let mut requests = vec![];
    let data = read_library_selection(&profile, 1, true, |frame| {
        let (kind, body) = wire::decode(frame, &mut 512)?;
        Ok(match kind {
            0x61 => count(3),
            0x65 => directory.clone(),
            0x2e => {
                let b = Buffer(&body);
                let id = b.text(b.payload(kind)?, 0)?;
                let index = files
                    .iter()
                    .position(|file| Ids::read(file).unwrap().0.program == id)
                    .unwrap();
                requests.push(index);
                saved(&files[index])
            }
            _ => panic!("unexpected library request"),
        })
    })?;
    assert_eq!(requests, vec![0, 1, 2]);
    let summary = data.summary();
    assert_eq!(summary["examples"]["Spring"]["A"]["captured"], 1);
    assert_eq!(summary["examples"]["Spring"]["B"]["captured"], 1);
    assert_eq!(summary["examples"]["Room"]["B"]["available"], 0);
    assert_eq!(summary["both_sides"], true);
    assert_eq!(data.reference_order(), vec![2, 3, 1]);
    let replay = |both, files| {
        Library::replay_selection(&profile, 1, both, count(3), directory.clone(), files)
    };
    assert_eq!(replay(true, data.programs.clone())?.summary(), summary);
    assert!(replay(false, data.programs.clone()).is_err());
    let mut subset = data.programs;
    subset.remove(&1);
    assert!(replay(true, subset.clone()).is_err());
    let legacy = replay(false, subset)?;
    assert_eq!(legacy.summary()["examples"]["Spring"]["A"]["captured"], 0);
    for (n, file) in legacy.programs {
        assert_eq!(files[n as usize - 1], file);
    }
    Ok(())
}

#[test]
fn rejects_stale_duplicate_and_substituted_evidence_before_further_reads() -> Result<()> {
    let (profile, dir, files) = setup()?;
    let mut calls = 0;
    assert!(read_library(&profile, 9, |_| panic!("invalid count")).is_err());
    for n in [0, 8193] {
        assert!(
            read_library(&profile, 1, |_| {
                calls += 1;
                Ok(count(n))
            })
            .is_err()
        );
    }
    assert_eq!(calls, 2);
    let mut wrong = Ids::read(&files[0])?.0;
    let duplicate = directory(&[(&wrong, "One"), (&wrong, "Two")]);
    wrong.references.swap(0, 1);
    let swapped = directory(&[(&wrong, "Same private title")]);
    let replay = |n, d, raw| Library::replay(&profile, 1, count(n), d, raw);
    assert!(replay(2, duplicate, BTreeMap::new()).is_err());
    assert!(replay(1, swapped, BTreeMap::from([(1, files[0].clone())])).is_err());
    assert!(replay(3, dir.clone(), BTreeMap::from([(2, files[1].clone())])).is_err());
    assert!(replay(2, dir.clone(), BTreeMap::new()).is_err());
    let mut replies = [count(3), dir.clone(), saved(&files[0])].into_iter();
    assert!(read_library(&profile, 1, |_| Ok(replies.next().unwrap())).is_err());
    assert!(replies.next().is_none());
    let mut changed = dir.clone();
    changed[5] ^= 1;
    let mut replies = [count(3), dir, count(3), changed].into_iter();
    assert!(read_library(&profile, 0, |_| Ok(replies.next().unwrap())).is_err());
    assert!(replies.next().is_none());
    Ok(())
}
