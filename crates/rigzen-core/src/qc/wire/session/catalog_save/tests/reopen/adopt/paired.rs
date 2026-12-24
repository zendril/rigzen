//! A selected, unrelated native QC preset and an independently reviewed
//! synthetic H90 target. Never use a real archive, port or hardware session.
use super::*;
use crate::{
    h90::install::{Playlist, guarded_target, scene_targets},
    qc::preset::MidiMessage,
};

fn pc(program: u32) -> MidiMessage {
    MidiMessage {
        kind: 3,
        channel: 1,
        param1: u32::MAX,
        param2: u32::MAX,
        param3: program,
    }
}

fn loaded(message: MidiMessage) -> Result<(Catalog, Reopened)> {
    let (_, mut grid) = independent()?;
    // The synthetic transport returns this identity.
    grid.state.device = identity();
    mutate(&mut grid, |p| p.midi_messages[0] = message)?;
    let mut c = Catalog::from_target(&grid.catalog)?;
    c.add_observations(
        &c.target_sha()?,
        &identity(),
        [(
            37,
            Measurement {
                defaults: [(LEVEL.into(), json!({"index":0,"insertion_normalized":0.25}))].into(),
                settings: [(LEVEL.into(), json!({"index":0}))].into(),
                bypass: false,
            },
        )]
        .into(),
    )?;
    let other = fresh(&grid, 56);
    let s = Reopened::adopt(&c, POS, grid, other)?;
    Ok((c, s))
}

#[test]
fn adoption_preserves_load_zero_and_blocks_hidden_midi_drift() -> Result<()> {
    for message in [
        pc(0),
        MidiMessage {
            channel: 16,
            ..pc(127)
        },
    ] {
        let (c, s) = loaded(message)?;
        let status = s.status()?;
        assert_eq!(
            status["preserved_on_load"]["program_change"],
            message.param3
        );
        assert_eq!(status["preserved_on_load"]["channel"], message.channel);
        assert_eq!(status["preserved_on_load"]["editable"], false);
        assert_eq!(status["source_recall_verified"], false);
        assert!(status["definition"].get("midi").is_none());
        let preview = s.preview_cached(s.draft(), &c)?;
        assert_eq!(preview["request_count"], 0);
        assert_eq!(preview["preserved_on_load"], status["preserved_on_load"]);
        let (d, s) = edit_mixer(&c, &s.draft().clone(), s)?;
        assert_eq!(
            s.status()?["preserved_on_load"],
            status["preserved_on_load"]
        );
        let mut drift = fresh(s.current(), 63);
        mutate(&mut drift, |p| p.midi_messages[0] = pc(7))?;
        assert!(s.preview(&d, &c, drift).is_err());
    }
    Ok(())
}

#[test]
fn adoption_rejects_more_than_one_bank_free_load_even_if_both_grids_match() -> Result<()> {
    let (c, g) = independent()?;
    for fault in 0..13 {
        let mut sample = fresh(&g, 55);
        mutate(&mut sample, |p| {
            p.midi_messages[0] = pc(0);
            match fault {
                0 => p.midi_messages[0].channel = 0,
                1 => p.midi_messages[0].channel = 17,
                2 => p.midi_messages[0].param1 = 0,
                3 => p.midi_messages[0].param2 = 1,
                4 => p.midi_messages[0].param3 = 128,
                5 => p.midi_messages[0].kind = 2,
                6 => p.midi_messages.swap(0, 1),
                7 => p.midi_messages[1] = pc(0),
                8 => p.midi_messages_general[9] = pc(1),
                9 => p.midi_messages_general_v2[0] = pc(0),
                10 => p.midi_messages_general_v2.push(Default::default()),
                _ => {}
            }
        })?;
        if fault >= 11 {
            let entry = crate::qc::edit::fields(&sample.preset, 0..sample.preset.len())?
                .into_iter()
                .find(|f| f.tag == 16)
                .unwrap();
            let mut data = sample.preset[entry.body.clone()].to_vec();
            data.extend(if fault == 11 { [8, 3] } else { [48, 0] });
            sample.preset.splice(
                entry.body.start - 1..entry.body.end,
                std::iter::once(data.len() as u8).chain(data),
            );
        }
        let next = fresh(&sample, 56);
        assert!(
            Reopened::adopt(&c, POS, sample, next).is_err(),
            "accepted MIDI fault {fault}"
        );
    }
    Ok(())
}

fn plan_and_reads(
    message: MidiMessage,
    target: Option<Playlist>,
) -> Result<(VariationPlan, VariationEvidence)> {
    let (c, s) = loaded(message)?;
    let (d, s) = edit_mixer(&c, &s.draft().clone(), s)?;
    let mut e = variation_reads(&s)?;
    e.before.state.observed_us = 70;
    e.created.state.observed_us = 71;
    e.original.state.observed_us = 73;
    e.recalled.state.observed_us = 75;
    e.paired_h90 = target
        .as_ref()
        .map(|t| [69, 72, 74, 76].map(|time| (time, t.clone())));
    let plan = VariationPlan::with_target(s, &d, &c, ALT, TITLE, Isolation::default(), target)?;
    Ok((plan, e))
}

#[test]
fn variation_requires_the_only_clean_supported_active_h90_and_exact_original_pc() -> Result<()> {
    let target = guarded_target()?;
    let (c, s) = loaded(pc(98))?;
    let first = capture(s.original())?;
    let second = capture(s.current())?;
    let check = |t| {
        Reopened::inspect_target_pair(
            &c,
            POS,
            [
                (&first, &s.original().catalog),
                (&second, &s.current().catalog),
            ],
            Some(t),
        )
    };
    let preview = check(target.clone())?;
    assert_eq!(preview["paired_h90"]["archived_target_only"], true);
    assert_eq!(preview["device_access"], false);
    assert!(check(target.clone().with_test_edit_marker()).is_err());
    for message in [
        MidiMessage::default(),
        pc(0),
        pc(99),
        MidiMessage {
            channel: 2,
            ..pc(98)
        },
    ] {
        assert!(plan_and_reads(message, Some(target.clone())).is_err());
    }
    assert!(plan_and_reads(pc(98), None).is_err());
    let (plan, mut e) = plan_and_reads(pc(98), Some(target))?;
    assert_eq!(plan.review()["paired_h90"]["slot"], 99);
    assert!(
        plan.review()["paired_h90"]["warning"]
            .as_str()
            .unwrap()
            .contains("discard unsaved")
    );
    let receipt = plan.verify(&e)?;
    assert_eq!(receipt["paired_h90"]["saved_positions_unchanged"], 99);
    assert_eq!(receipt["paired_h90"]["midi_transmission_verified"], false);
    assert_eq!(receipt["independent_saved_bytes_verified"], false);
    let mut reads = e.paired_h90.take().unwrap();
    assert!(plan.verify(&e).is_err());
    for i in 0..4 {
        let prior = reads[i].clone();
        reads[i].0 = 70;
        e.paired_h90 = Some(reads.clone());
        assert!(plan.verify(&e).is_err());
        reads[i] = (prior.0, scene_targets()?);
        e.paired_h90 = Some(reads.clone());
        assert!(plan.verify(&e).is_err());
        reads[i] = prior;
    }
    e.paired_h90 = Some(reads);
    for i in 0..4 {
        let select: fn(&mut VariationEvidence) -> &mut CreatedGrid = match i {
            0 => |e| &mut e.before,
            1 => |e| &mut e.created,
            2 => |e| &mut e.original,
            _ => |e| &mut e.recalled,
        };
        mutate(select(&mut e), |p| p.midi_messages[0] = pc(0))?;
        assert!(plan.verify(&e).is_err());
        mutate(select(&mut e), |p| p.midi_messages[0] = pc(98))?;
    }
    let saved = plan.saved_tone(e)?;
    assert_eq!(saved.receipt(), &receipt);
    let (book, _) = loaded(pc(98))?;
    let mut inventory = crate::inventory::Builder::new(Some(&book))?;
    inventory.add_qc_variation(&saved)?;
    let report = inventory.finish()?;
    let captures = report.query(crate::inventory::Query {
        kind: Some("qc_save"),
        search: None,
        stage: None,
        state: None,
        offset: 0,
    })?;
    let paired = &captures["rows"][0]["evidence"]["paired_h90"];
    assert_eq!(paired["saved_positions_unchanged"], 99);
    assert_eq!(paired["full_target_reads"], 4);
    assert_eq!(paired["midi_transmission_verified"], false);
    assert!(paired.get("slot").is_none() && paired.get("target_sha256").is_none());
    assert!(report.summary()["kinds"].get("h90_save").is_none());
    Ok(())
}

#[test]
fn existing_silent_sessions_keep_legacy_receipt_shape() -> Result<()> {
    let (c, s) = adopted()?;
    assert!(s.status()?.get("preserved_on_load").is_none());
    let (d, s) = edit_mixer(&c, &s.draft().clone(), s)?;
    let mut e = variation_reads(&s)?;
    let plan = VariationPlan::new(s, &d, &c, ALT, TITLE, Isolation::default())?;
    assert_eq!(plan.review()["version"], 1);
    assert!(plan.review().get("paired_h90").is_none());
    let receipt = plan.verify(&e)?;
    assert_eq!(receipt["version"], 1);
    assert!(receipt.get("paired_h90").is_none());
    let target = guarded_target()?;
    e.paired_h90 = Some([69, 72, 74, 76].map(|time| (time, target.clone())));
    assert!(plan.verify(&e).is_err());
    Ok(())
}

// Reuse the in-memory QC endpoint for handshake, output, scene and
// selection state. Only the named grids and variation destinations differ.
struct Board {
    device: Device,
    samples: VariationEvidence,
}

impl Transport for Board {
    fn receive(&mut self, wait: Duration) -> Result<Option<[u8; 129]>> {
        self.device.receive(wait)
    }
    fn send(&mut self, packet: &[u8; 129]) -> Result<()> {
        let end = usize::from(packet[1]) + 3 - 8;
        let cmd = u16::from_le_bytes([packet[end], packet[end + 1]]);
        if !matches!(cmd, FILE | PRESET | POSITION | MODEL_REPO) {
            return self.device.send(packet);
        }
        let body = &packet[3..end];
        let req = Request::decode(body)?;
        let mut reply = Request {
            action: UPDATE,
            id: req.id,
        }
        .encode_to_vec();
        let i = self.device.writes;
        let state = [
            &self.samples.before,
            &self.samples.created,
            &self.samples.original,
            &self.samples.recalled,
        ][i];
        match (cmd, req.action) {
            (FILE, 0) | (POSITION, UPDATE) => {
                if i == 0 {
                    assert_eq!(cmd, FILE);
                    assert_eq!(read_save(body, req.id, "local")?, (ALT, TITLE.into()));
                } else {
                    assert_eq!(cmd, POSITION);
                    let to = [0, POS, ALT][i];
                    assert_eq!(
                        &body[reply.len()..],
                        [field(26, b"local"), vec![32, to, 40, 0]].concat()
                    );
                }
                self.device.writes += 1;
                ensure!(self.device.fault != Fault::Unknown(i + 1), "lost delivery");
                return Ok(());
            }
            (MODEL_REPO, READ) => reply.extend(field(26, &state.catalog)),
            (FILE, READ) => {
                reply.extend([24, 0]);
                reply.extend(field(34, &state.listing));
            }
            (POSITION, READ) => {
                reply.extend(field(26, b"local"));
                reply.extend([32, state.position()]);
            }
            (PRESET, READ) => reply.extend(field(26, &state.preset)),
            _ => panic!("unexpected variation command"),
        }
        self.device.reply(cmd, reply);
        Ok(())
    }
}

struct Rig {
    board: Board,
    target: Playlist,
    reads: usize,
    dirty: Option<usize>,
    drift: Option<usize>,
}

impl VariationRig for Rig {
    type Qc = Board;
    fn qc<R: Send>(&mut self, run: impl FnOnce(&mut Board) -> Result<R> + Send) -> Result<R> {
        assert_eq!(self.reads, self.board.device.writes + 1);
        let result = run(&mut self.board);
        if result.is_ok() {
            assert_eq!(self.reads, self.board.device.writes);
        }
        result
    }
    fn h90(&mut self, phase: usize) -> Result<Playlist> {
        assert_eq!((phase, phase), (self.board.device.writes, self.reads));
        self.reads += 1;
        if self.drift == Some(phase) {
            let grid = match phase {
                0 => &mut self.board.samples.before,
                1 => &mut self.board.samples.created,
                2 => &mut self.board.samples.original,
                _ => unreachable!(),
            };
            mutate(grid, |p| p.midi_messages[0] = pc(4))?;
        }
        if self.dirty == Some(phase) {
            return Ok(self.target.clone().with_test_edit_marker());
        }
        Ok(self.target.clone())
    }
}

#[test]
fn each_qc_send_requires_a_new_clean_h90_and_unchanged_qc_no_retry() -> Result<()> {
    for case in 0..=10 {
        let target = guarded_target()?;
        let (plan, samples) = plan_and_reads(pc(98), Some(target.clone()))?;
        let id = plan.review()["save_id"].as_str().unwrap();
        let mut rig = Rig {
            board: Board {
                device: Device::default(),
                samples,
            },
            target,
            reads: 0,
            dirty: None,
            drift: None,
        };
        let expected = match case {
            0..=3 => {
                rig.dirty = Some(case);
                case
            }
            4..=6 => {
                rig.drift = Some(case - 4);
                case - 4
            }
            7..=9 => {
                rig.board.device.fault = Fault::Unknown(case - 6);
                case - 6
            }
            _ => 3,
        };
        assert!(save_variation(&mut rig.board, &plan, id, |_| Ok(())).is_err());
        assert!(plan.save_paired(&mut rig, id, false, |_| Ok(())).is_err());
        assert!(
            plan.save_paired(&mut rig, "stale", true, |_| Ok(()))
                .is_err()
        );
        assert_eq!(rig.reads, 0);
        let mut log = vec![];
        let result = plan.save_paired(&mut rig, id, true, |step| {
            log.push(match step {
                VariationStep::Before(_) => 0,
                VariationStep::CreateIntent => 1,
                VariationStep::Created(_) => 2,
                VariationStep::LeaveIntent => 3,
                VariationStep::Original(_) => 4,
                VariationStep::ReturnIntent => 5,
                VariationStep::Recalled(_) => 6,
                VariationStep::Checks(_) => 7,
                VariationStep::H90Times(_) => 8,
            });
            Ok(())
        });
        assert_eq!(rig.board.device.writes, expected, "case {case}: {result:?}");
        if case == 10 {
            assert_eq!(result?["saved"], true);
            assert_eq!(rig.reads, 4);
            assert_eq!(log, (0..=8).collect::<Vec<_>>());
        } else {
            assert!(result.is_err());
        }
        assert!(plan.save_paired(&mut rig, id, true, |_| Ok(())).is_err());
        assert_eq!(rig.board.device.writes, expected);
    }
    Ok(())
}
