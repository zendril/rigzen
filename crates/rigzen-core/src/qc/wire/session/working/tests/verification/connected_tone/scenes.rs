//! Independent synthetic controller for catalog scene assignments. Run the
//! real transport loop and exercise explicit persistence on a spare position.
use super::*;
use crate::qc::{
    source::repository::tests::scene_catalog,
    wire::{CatalogSavePlan, SCENE_LABEL, save_catalog_tone},
};

#[derive(Default)]
pub(super) struct State {
    active: u8,
    saved: Option<Vec<u8>>,
    lose_label: bool,
}

impl State {
    pub(super) fn send(&mut self, r: &mut Receiver, cmd: u16, raw: &[u8]) -> Result<bool> {
        if !matches!(
            cmd,
            MODEL_REPO | SCENE | SCENE_LABEL | GRID | FILE | POSITION
        ) {
            return Ok(false);
        }
        let head = Request::decode(raw)?;
        // CREATE explicitly includes action zero on the wire. A generic
        // Request drops that default if re-encoded with its original value.
        let mut response = Request {
            action: UPDATE,
            id: head.id,
        }
        .encode_to_vec();
        let body = &raw[response.len()..];
        let reply = match (cmd, head.action) {
            (MODEL_REPO, READ) => bytes(26, &scene_catalog()),
            (SCENE, READ) => vec![24, self.active],
            (SCENE | SCENE_LABEL | GRID, UPDATE) => {
                self.edit(r, cmd, body);
                return Ok(true);
            }
            (FILE, 0) => {
                assert!(self.saved.is_none() && r.dirty);
                assert_eq!((self.active, r.position), (0, 8));
                assert_eq!(
                    body,
                    b"\x18\x00\x22\x14\x0a\x05local\x20\x00\x3a\x09\x10\x08\x1a\x05Stage"
                );
                r.dirty = false;
                r.grid.name = "Stage".into();
                self.saved = Some(r.grid.encode_to_vec());
                return Ok(true);
            }
            (FILE, READ) if self.saved.is_some() => {
                let mut dir = listing();
                let start = dir.len() - (256 - 8) * 2;
                let item = [bytes(10, b"Stage.pb"), bytes(26, b"Stage")].concat();
                dir.splice(start..start + 2, bytes(58, &item));
                [vec![24, 0], bytes(34, &dir)].concat()
            }
            (POSITION, UPDATE) if self.saved.is_some() => {
                let target = if r.position == 8 { 7 } else { 8 };
                assert_eq!(
                    body,
                    [bytes(26, b"local"), vec![32, target, 40, 0]].concat()
                );
                r.recalls += 1;
                r.position = target;
                r.grid = if target == 7 {
                    buffer(1)?
                } else {
                    let mut saved = Preset::decode(self.saved.as_deref().unwrap())?;
                    if self.lose_label {
                        saved.scene_labels[1].clear();
                    }
                    saved
                };
                return Ok(true);
            }
            _ => return Ok(false),
        };
        response.extend(reply);
        r.bus.reply(cmd, response);
        Ok(true)
    }

    fn edit(&mut self, r: &mut Receiver, cmd: u16, body: &[u8]) {
        assert!(self.saved.is_none());
        assert_eq!(r.position, 8);
        r.edits += 1;
        r.dirty = true;
        let block = &mut r.grid.chains[0].models[0];
        let mask = &mut r.grid.bypass[0].columns[0];
        match (r.edits, cmd, self.active) {
            (1, GRID, 0) => {
                assert_eq!(body, [26, 10, 90, 8, 42, 4, 8, 10, 40, 0, 112, 0]);
                block.hash = 10;
                block.params = (0..4)
                    .map(|n| qc::preset::Param {
                        expression: Some(0),
                        expression_min: Some(0.),
                        expression_max: Some(1.),
                        param_values: vec![
                            ParamValue::from_float(if n == 3 { 0. } else { 0.5 });
                            8
                        ],
                        ..Default::default()
                    })
                    .collect();
                mask.scene_mode = Some(false);
                mask.scenes = vec![qc::preset::Flag { bypass: false }; 8];
            }
            (2, GRID, 0) | (3, GRID, 0) => {
                let index = if r.edits == 2 { 4 } else { 0 };
                assert_eq!(
                    body,
                    [
                        26, 14, 90, 12, 42, 8, 18, 4, 32, 1, 48, index, 40, 0, 112, 0
                    ]
                );
                if index == 4 {
                    mask.scene_mode = Some(true)
                } else {
                    block.params[0].scene_mode = true
                }
            }
            (4, SCENE_LABEL, 0) => {
                assert_eq!(body, b"\x18\x01\x22\x04Lead");
                r.grid.scene_labels[1] = "Lead".into();
            }
            (5, SCENE, 0) | (8, SCENE, 1) => {
                self.active = 1 - self.active;
                assert_eq!(body, [24, self.active]);
            }
            (6, GRID, 1) => {
                assert_eq!(body, [26, 13, 146, 1, 10, 10, 6, 10, 2, 8, 1, 16, 0, 16, 0]);
                assert_eq!(mask.scene_mode, Some(true));
                mask.scenes[1].bypass = true;
            }
            (7, GRID, 1) => {
                let value = 0.75f32;
                assert_eq!(
                    body,
                    [
                        vec![26, 19, 90, 17, 42, 13, 18, 9, 42, 5, 21],
                        value.to_le_bytes().to_vec(),
                        vec![48, 0, 40, 0, 112, 0]
                    ]
                    .concat()
                );
                assert!(block.params[0].scene_mode);
                block.params[0].param_values[1] = ParamValue::from_float(value);
            }
            _ => panic!("unexpected scene command or active scene"),
        }
    }
}

#[test]
fn catalog_session_scene_round_trip_requires_labels_values_and_bypass_on_recall() -> Result<()> {
    let c = qc::Catalog::from_target(&scene_catalog())?;
    let draft = Draft::parse(
        br#"format: rigzen.tone
version: 1
name: Stage
scenes: {B: Lead}
blocks:
  R1C1: {id: 10, controls: {DISTORTION: {B: 7.5}}, bypass: {B: true}}
"#,
        &c,
    )?;
    let mut unit = Unit::new(true)?;
    unit.scenes = Some(State::default());
    let plans = begin(&mut unit, &c, &draft)?;
    let [placed, replay, recheck] = place(&mut unit, plans)?;
    let update = placed.initial()?;
    assert_eq!(update.review()["request_count"], 7);
    let id = update.review()["build_id"].as_str().unwrap().to_owned();
    let (record, receipt, obs) = build(&mut unit, update.authorize(&id)?)?;
    let confirm = unit.read()?;
    for (session, lose_label) in [(replay, false), (recheck, true)] {
        let verified = session.initial()?.verify(
            Some((&record, &receipt)),
            |n| obs.get(n),
            duplicate(&confirm)?,
        )?;
        assert_eq!(verified.preview_cached(&draft, &c)?["request_count"], 0);
        assert_eq!(verified.current().scene(), 'A');
        let plan = CatalogSavePlan::new(verified, &draft, Isolation::default())?;
        let permit = plan.authorize(plan.review()["save_id"].as_str().unwrap())?;
        let mut controller = Unit::new(true)?;
        controller.inner.position = 8;
        controller.inner.dirty = true;
        controller.inner.grid = Preset::decode(confirm.working_grid())?;
        controller.scenes = Some(State {
            lose_label,
            ..Default::default()
        });
        let result = save_catalog_tone(&mut controller, permit, |_| Ok(()));
        assert_eq!(controller.inner.recalls, 2);
        if lose_label {
            assert!(result.is_err());
        } else {
            assert_eq!(result?["persisted_across_recall"], true);
        }
    }
    assert_eq!((unit.inner.recalls, unit.inner.edits), (1, 8));
    Ok(())
}
