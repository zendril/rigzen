//! A synthetic exclusive QC endpoint. Reject any update other than the
//! connection handshake and, when requested, exactly one change to scene B.
use super::*;
use crate::{
    capture::{NativeProbe, SceneMap},
    qc::{
        source::tests::neutral_grid,
        sweep::{Isolation, Port},
        wire::{FIRST, HOST, LAST},
    },
};
use prost::encoding::{bytes, message, string};
use std::{cell::Cell, collections::VecDeque, rc::Rc};

fn directory_reply() -> Vec<u8> {
    let mut folder = vec![];
    string::encode(1, &"user".to_owned(), &mut folder);
    string::encode(3, &"Local".to_owned(), &mut folder);
    for i in 0..256 {
        let mut slot = vec![];
        if i == 12 {
            string::encode(1, &"key".to_owned(), &mut slot);
            string::encode(3, &"Neutral".to_owned(), &mut slot);
        }
        bytes::encode(7, &slot, &mut folder);
    }
    let mut file = vec![24, 0]; // File.kind = user setlist.
    bytes::encode(4, &folder, &mut file);
    file
}

fn outputs() -> Vec<u8> {
    let mut ports = vec![];
    for id in [1, 2, 4, 5, 6, 7, 8, 9] {
        message::encode(
            2,
            &Port {
                id: Some(id),
                plugged: Some(false),
                muted: Some(true),
            },
            &mut ports,
        );
    }
    ports.extend([26, 2, 24, 0]); // Headphones unplugged.
    let mut settings = vec![32, 1, 40, 1]; // Both pairs linked.
    bytes::encode(3, &ports, &mut settings);
    settings
}

#[derive(Default)]
struct Device {
    pending: VecDeque<[u8; 129]>,
    scene: Rc<Cell<u32>>,
    armed: Rc<Cell<bool>>,
    requests: usize,
}

impl Transport for Device {
    fn send(&mut self, packet: &[u8; 129]) -> Result<()> {
        assert_eq!(packet[0], HOST);
        assert_eq!(packet[2], FIRST | LAST);
        let end = 3 + packet[1] as usize - 8;
        let command = u16::from_le_bytes(packet[end..end + 2].try_into()?);
        let body = &packet[3..end];
        if matches!(command, CONNECTION | KEEP_ALIVE) {
            return Ok(());
        }
        let Request { action, id } = Request::decode(body)?;
        let data = match (command, action) {
            (VERSION, READ | UPDATE) => Version {
                version: crate::firmware::COROS.into(),
                model: Some(0),
                serial: "test-unit".into(),
                compatible: Some(true),
                ..Default::default()
            }
            .encode_to_vec(),
            (MODEL_REPO, READ) => Catalog { payload: vec![1] }.encode_to_vec(),
            (3, READ) => outputs(),
            (FILE, READ) => directory_reply(),
            (POSITION, READ) => Position {
                folder: "user".into(),
                index: Some(12),
                ..Default::default()
            }
            .encode_to_vec(),
            (DIRTY, READ) => Dirty { dirty: false }.encode_to_vec(),
            (SCENE, READ) => Selected {
                scene: Some(self.scene.get()),
            }
            .encode_to_vec(),
            (PRESET, READ) => Grid {
                preset: neutral_grid()?,
            }
            .encode_to_vec(),
            (SCENE, UPDATE) => {
                assert!(self.armed.get());
                assert_eq!(self.requests, 0);
                assert_eq!(sweep::scene_request(id, 1), body);
                self.requests += 1;
                self.scene.set(1);
                return Ok(());
            }
            _ => panic!("unexpected command {command} action {action}"),
        };
        let mut reply = Request { action: UPDATE, id }.encode_to_vec();
        reply.extend(data);
        reply.extend(command.to_le_bytes());
        reply.extend([0; 6]);
        let count = reply.len().div_ceil(PAYLOAD);
        for (i, chunk) in reply.chunks(PAYLOAD).enumerate() {
            let mut message = [0; 129];
            message[0] = DEVICE;
            message[1] = chunk.len() as u8;
            if i == 0 {
                message[2] |= FIRST;
            }
            if i + 1 == count {
                message[2] |= LAST;
            }
            message[3..3 + chunk.len()].copy_from_slice(chunk);
            self.pending.push_back(message);
        }
        Ok(())
    }

    fn receive(&mut self, _: Duration) -> Result<Option<[u8; 129]>> {
        Ok(self.pending.pop_front())
    }
}

#[test]
fn only_the_requested_qc_transition_can_follow_monitor_arming() -> Result<()> {
    let prior = crate::h90::install::scene_targets()?;
    let map = SceneMap::parse(b"format: rigzen.scene-map\nversion: 1\npreset: Neutral\nposition: 12\nscenes:\n  B: {slot: 1, name: Echo}")?;
    for (physical, refuse) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut device = Device::default();
        let snapshot = read_snapshot(&mut device)?;
        let (directory, catalog) = snapshot.target_data()?;
        let reference = snapshot.capture()?.with_target(directory, catalog)?;
        let mut plan = map.plan_for(
            &reference,
            &prior,
            &[],
            Some('B'),
            Isolation::default(),
            Some(NativeProbe::new("Tap", physical)?),
        )?;
        let permit = plan.approve(plan.review()["plan_id"].as_str().unwrap(), true, true, true)?;
        let scene = device.scene.clone();
        let armed = device.armed.clone();
        let mut states = Vec::new();
        let observed = permit.observe_native_scene(
            &mut device,
            "Tap",
            |prompt| {
                assert_eq!(prompt, physical);
                ensure!(!refuse, "synthetic preflight activity");
                assert!(!armed.replace(true));
                if prompt {
                    scene.set(1);
                }
                Ok(())
            },
            |after, sample| {
                assert_eq!(armed.get(), after);
                states.push(sample.capture()?);
                Ok(())
            },
        );
        if refuse {
            assert!(observed.is_err());
            assert_eq!((states.len(), device.requests, scene.get()), (1, 0, 0));
        } else {
            let outputs = observed?;
            assert_eq!(
                (states.len(), device.requests, scene.get()),
                (2, usize::from(!physical), 1)
            );
            assert!(plan.take_selection(&states[0], &states[1]).is_err());
            let fresh = outputs.observe(&mut device)?.capture()?;
            plan.check_qc(Some(&states[1]), &fresh, true)?;
        }
    }
    Ok(())
}

#[test]
fn ordinary_host_selector_still_releases_one_h90_permit_after_qc_readback() -> Result<()> {
    let prior = crate::h90::install::scene_targets()?;
    let map = SceneMap::parse(b"format: rigzen.scene-map\nversion: 1\npreset: Neutral\nposition: 12\nscenes:\n  B: {slot: 1, name: Echo}")?;
    let mut device = Device::default();
    device.armed.set(true);
    for requests in [1, 0] {
        device.requests = 0;
        let snapshot = read_snapshot(&mut device)?;
        let (directory, catalog) = snapshot.target_data()?;
        let reference = snapshot.capture()?.with_target(directory, catalog)?;
        let mut plan = map.plan(&reference, &prior, Some('B'), Isolation::default())?;
        let permit = plan.approve(plan.review()["plan_id"].as_str().unwrap(), true, true, true)?;
        let mut states = Vec::new();
        select_mapped_scene(&mut device, permit, |_, sample| {
            states.push(sample.capture()?);
            Ok(())
        })?;
        assert_eq!(device.requests, requests);
        assert_eq!(states.len(), 2);
        let selection = plan.take_selection(&states[0], &states[1])?.unwrap();
        assert_eq!(selection.preview()["slot"], 1);
        assert!(plan.take_selection(&states[0], &states[1]).is_err());
    }
    Ok(())
}
