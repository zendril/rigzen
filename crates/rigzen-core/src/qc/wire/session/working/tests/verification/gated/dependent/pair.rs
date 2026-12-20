//! Two active dependents and two ordinary controls on a single insertion.
//! A second assignment must retain the first table, including its reversal.
use super::*;
use crate::qc::source::repository::{Measurement, tests::paired_scene_catalog};

fn blank() -> Result<VacantGrid> {
    VacantGrid::new(
        Observation {
            device: device(),
            observed_us: 1,
            position: 7,
            active_scene: 0,
            dirty: false,
        },
        buffer(0)?.encode_to_vec(),
        listing(),
        paired_scene_catalog(),
    )
}

fn measured(omit: Option<usize>) -> Result<qc::Catalog> {
    let mut cat = qc::Catalog::from_target(&paired_scene_catalog())?;
    let mut row = Measurement::default();
    for p in cat
        .trial(37)?
        .probes
        .into_iter()
        .chain(cat.trial_for_schema(37, 6)?.probes)
    {
        let raw = if p.index == 3 { 0.25 } else { p.expected };
        if p.index >= 3 {
            row.defaults.insert(
                p.key.clone(),
                json!({"index":p.index,"insertion_normalized":raw,
                "matches_declaration":raw==p.expected}),
            );
        }
        if Some(p.index) != omit {
            let (display, target) = if p.index == 3 {
                (json!(24.), 0.24)
            } else {
                (p.tested_value(), p.target)
            };
            row.settings.insert(
                p.key,
                json!({"index":p.index,"insertion_normalized":raw,
                "tested_display":display,"tested_normalized":target}),
            );
        }
    }
    cat.add_observations(&cat.target_sha()?, &device(), [(37, row)].into())?;
    cat.record_active_pairs(&crate::digest(b"paired"), vec![(37, 0, 1), (37, 0, 2)]);
    Ok(cat)
}

#[derive(Clone, Copy, PartialEq)]
enum Drift {
    None,
    PriorValue,
    PriorAssignment,
    Parent,
    LastStart,
}

struct Pair {
    inner: Delay,
    count: usize,
    first: usize,
    drift: Drift,
}

impl Transport for Pair {
    fn receive(&mut self, wait: Duration) -> Result<Option<[u8; 129]>> {
        self.inner.receive(wait)
    }

    fn send(&mut self, report: &[u8; 129]) -> Result<()> {
        let end = 3 + usize::from(report[1]) - 8;
        let command = u16::from_le_bytes([report[end], report[end + 1]]);
        let raw = &report[3..end];
        if command == MODEL_REPO {
            let request = Request::decode(raw)?;
            assert_eq!(request.action, READ);
            let mut reply = Request {
                action: UPDATE,
                id: request.id,
            }
            .encode_to_vec();
            reply.extend(bytes(26, &paired_scene_catalog()));
            self.inner.inner.bus.reply(command, reply);
            return Ok(());
        }
        if command != GRID {
            return self.inner.send(report);
        }
        self.count += 1;
        if self.count == 1 {
            self.inner.send(report)?;
            let params = &mut self.inner.inner.grid.chains[2].models[0].params;
            *params = [0., 0.5, 0.5, 0.25, 0.5, 0.]
                .into_iter()
                .map(|value| qc::preset::Param {
                    param_values: vec![ParamValue::from_float(value); 8],
                    ..Default::default()
                })
                .collect();
            if self.drift == Drift::LastStart {
                params[self.first + 1]
                    .param_values
                    .fill(ParamValue::from_float(f32::from_bits(0.5f32.to_bits() + 1)));
            }
            return Ok(());
        }
        let params = &mut self.inner.inner.grid.chains[2].models[0].params;
        let index = self.first + usize::from(self.count >= 5);
        let body = &raw[Request::decode(raw)?.encoded_len()..];
        match self.count {
            2 | 5 => {
                assert_eq!(
                    body,
                    &[
                        26,
                        14,
                        90,
                        12,
                        42,
                        8,
                        18,
                        4,
                        32,
                        1,
                        48,
                        index as u8,
                        40,
                        0,
                        112,
                        2
                    ]
                );
                assert!(!params[index].scene_mode);
                params[index].scene_mode = true;
                if self.count == 5 {
                    assert!(params[self.first].scene_mode);
                    match self.drift {
                        Drift::PriorValue => {
                            params[self.first].param_values[7] = ParamValue::from_float(0.9)
                        }
                        Drift::PriorAssignment => params[self.first].scene_mode = false,
                        Drift::Parent => params[0].param_values.fill(ParamValue::from_float(1.)),
                        _ => {}
                    }
                }
            }
            3 | 4 | 6 | 7 => {
                assert!(params[self.first].scene_mode && params[index].scene_mode);
                assert_eq!(&body[15..], &[48, index as u8, 40, 0, 112, 2]);
                let raw = f32::from_le_bytes(body[11..15].try_into()?);
                let from = if index == 3 { 0.25 } else { 0.5 };
                let to = if index == 3 { 0.24 } else { 0.49 };
                assert_eq!(
                    raw,
                    if matches!(self.count, 3 | 6) {
                        to
                    } else {
                        from
                    }
                );
                params[index].param_values[0] = ParamValue::from_float(raw);
            }
            _ => panic!("unplanned scene batch edit"),
        }
        Ok(())
    }
}

#[test]
fn measured_and_dependent_batches_retain_the_first_assignment_and_detect_any_drift() -> Result<()> {
    for first in [1, 3] {
        let preview = |cat: &qc::Catalog| {
            if first == 1 {
                VerificationPlan::dependent_scene_batch(blank()?, 8, &[37], Default::default(), cat)
            } else {
                VerificationPlan::measured_scene_batch(blank()?, 8, &[37], Default::default(), cat)
            }
        };
        if first == 3 {
            for missing in [3, 4] {
                assert!(preview(&measured(Some(missing))?).is_err());
            }
        }
        let cat = measured(None)?;
        for drift in [
            Drift::None,
            Drift::LastStart,
            Drift::Parent,
            Drift::PriorAssignment,
            Drift::PriorValue,
        ] {
            let trial = preview(&cat)?;
            let review = trial.review().clone();
            assert_eq!(review["controls"], 2);
            assert_eq!(review["grid_requests"], 7);
            if first == 3 {
                assert_eq!(review["trials"][0]["controls"][0]["measured_start"], 0.25);
            }
            let mut board = Pair {
                inner: Delay::new()?,
                count: 0,
                first,
                drift,
            };
            let mut archive = Archive::default();
            let result = verify_models(
                &mut board,
                trial.approve(review["plan_id"].as_str().unwrap())?,
                |mut row, bytes| {
                    let n = archive.events.len() + 1;
                    row["sequence"] = n.into();
                    if let Some(bytes) = bytes {
                        row["file"] = format!("grid-{n:06}.pb").into();
                        archive.grids.insert(n, bytes.to_vec());
                    }
                    archive.events.push(row);
                    Ok(())
                },
            );
            if drift != Drift::None {
                assert!(result.is_err());
                assert_eq!(board.count, if drift == Drift::LastStart { 1 } else { 5 });
                continue;
            }
            assert_eq!(result?["controls"], 2);
            assert_eq!(board.count, 7);
            let log = archive
                .events
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n");
            let replay = |cat: qc::Catalog| {
                cat.with_trials(
                    blank()?,
                    &serde_json::to_vec(&review)?,
                    log.as_bytes(),
                    |n| {
                        archive
                            .grids
                            .get(&n)
                            .cloned()
                            .context("missing scene table")
                    },
                )
            };
            assert!(replay(qc::Catalog::from_target(&paired_scene_catalog())?).is_err());
            let verified = replay(measured(None)?)?;
            assert!(verified.scene_trial(37, first) && verified.scene_trial(37, first + 1));
            assert!(!verified.scene_trial(37, 0));
        }
    }
    Ok(())
}
