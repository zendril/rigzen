//! A gate may be inspected, never assigned or changed by this trial.
use super::*;

mod activated;
mod pair;

fn plan(book: &qc::Catalog) -> Result<VerificationPlan> {
    VerificationPlan::dependent_scene_batch(source()?, 8, &[37], Isolation::default(), book)
}

fn empty() -> Result<qc::Catalog> {
    qc::Catalog::from_target(&extended_catalog())
}

#[derive(Clone, Copy, PartialEq)]
enum Fault {
    None,
    Inactive,
    Assigned,
    Changed,
    Drift,
}

struct SceneBoard {
    delay: Delay,
    fault: Fault,
    requests: usize,
}

impl Transport for SceneBoard {
    fn receive(&mut self, wait: Duration) -> Result<Option<[u8; 129]>> {
        self.delay.receive(wait)
    }

    fn send(&mut self, report: &[u8; 129]) -> Result<()> {
        let end = 3 + usize::from(report[1]) - 8;
        if u16::from_le_bytes([report[end], report[end + 1]]) != GRID {
            return self.delay.send(report);
        }
        self.requests += 1;
        if self.requests == 1 {
            self.delay.send(report)?;
        }
        let params = &mut self.delay.inner.grid.chains[2].models[0].params;
        let raw = &report[3..end];
        let req = Request::decode(raw)?;
        let body = &raw[req.encoded_len()..];
        match self.requests {
            1 => match self.fault {
                Fault::Inactive => params[0].param_values.fill(ParamValue::from_float(1.)),
                Fault::Assigned => params[0].scene_mode = true,
                Fault::Drift => params[2]
                    .param_values
                    .fill(ParamValue::from_float(f32::from_bits(0.5f32.to_bits() + 1))),
                _ => {}
            },
            2 => {
                assert_eq!(
                    body,
                    &[26, 14, 90, 12, 42, 8, 18, 4, 32, 1, 48, 2, 40, 0, 112, 2]
                );
                params[2].scene_mode = true;
                if self.fault == Fault::Changed {
                    params[0].param_values.fill(ParamValue::from_float(1.));
                }
            }
            3 | 4 => {
                assert!(params[2].scene_mode && !params[0].scene_mode);
                assert_eq!(&body[15..], &[48, 2, 40, 0, 112, 2]);
                let raw = f32::from_le_bytes(body[11..15].try_into()?);
                assert_eq!(raw, if self.requests == 3 { 0.49 } else { 0.5 });
                params[2].param_values[0] = ParamValue::from_float(raw);
            }
            _ => panic!("unexpected QC scene trial edit"),
        }
        Ok(())
    }
}

fn run(book: &qc::Catalog, fault: Fault, archive: &mut Archive) -> Result<Value> {
    let plan = plan(book)?;
    let id = plan.review()["plan_id"].as_str().unwrap().to_owned();
    let mut board = SceneBoard {
        delay: Delay::new()?,
        fault,
        requests: 0,
    };
    let result = verify_models(&mut board, plan.approve(&id)?, |mut row, bytes| {
        let n = archive.events.len() + 1;
        row["sequence"] = n.into();
        if let Some(bytes) = bytes {
            row["file"] = format!("grid-{n:06}.pb").into();
            archive.grids.insert(n, bytes.to_vec());
        }
        archive.events.push(row);
        Ok(())
    });
    assert_eq!(
        board.requests,
        match fault {
            Fault::None => 4,
            Fault::Changed => 2,
            _ => 1,
        }
    );
    result
}

fn replay(book: qc::Catalog, preview: &Value, archive: &Archive) -> Result<qc::Catalog> {
    let log = archive
        .events
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    book.with_trials(
        source()?,
        &serde_json::to_vec(preview)?,
        log.as_bytes(),
        |n| {
            archive
                .grids
                .get(&n)
                .cloned()
                .context("missing dependent trial observation")
        },
    )
}

#[test]
fn dependent_scene_requires_matching_complete_shared_proof_before_exact_scene_proof() -> Result<()>
{
    assert!(plan(&empty()?).is_err());
    assert!(
        VerificationPlan::scene_batch(source()?, 8, &[37], "dependent", Default::default())
            .is_err()
    );
    let mut shared = Archive::default();
    shared.run(&mut Delay::new()?)?;
    let mut truncated = shared.clone();
    truncated.events.pop();
    assert!(plan(&truncated.replay()?).is_err());
    let book = shared.replay()?;
    let p = plan(&book)?;
    let r = &p.review().clone();
    assert_eq!(r["kind"], "dependent");
    assert_eq!(r["fixed_shared_parent"], true);
    assert_eq!(r["controls"], 1);
    assert_eq!(
        r["trials"][0]["shared_v6_plan"],
        trial()?.review()["plan_id"]
    );
    assert_eq!(r["trials"][0]["controls"][0]["key"], "Time (ms)");
    assert!(
        p.approve(trial()?.review()["plan_id"].as_str().unwrap())
            .is_err()
    );
    let mut scene = Archive::default();
    let result = run(&book, Fault::None, &mut scene)?;
    assert_eq!(result["verified"][0]["keys"], json!(["Time (ms)"]));
    assert!(replay(empty()?, r, &scene).is_err());
    let mut stale = r.clone();
    stale["trials"][0]["shared_v6_plan"] = "other".into();
    assert!(replay(shared.replay()?, &stale, &scene).is_err());
    let mut broken = scene.clone();
    broken.events.pop();
    assert!(replay(shared.replay()?, r, &broken).is_err());
    let mut altered = scene.clone();
    let insertion = altered.grids.get_mut(&3).unwrap();
    let mut preset = qc::decode_binary(insertion)?;
    preset.chains[2].models[0].params[0].scene_mode = true;
    *insertion = preset.encode_to_vec();
    altered.events[2]["sha256"] = crate::digest(insertion).into();
    assert!(replay(shared.replay()?, r, &altered).is_err());
    let verified = replay(book, r, &scene)?;
    let models = verified.tone_models(Some(37))?;
    let session = &models["models"][0]["catalog_session"];
    assert_eq!(session["scene_dependent_keys"], json!(["Time (ms)"]));
    assert_eq!(session["scene_switches"], 0);
    Ok(())
}

#[test]
fn reject_inactive_assigned_or_changed_parent_and_single_bit_start_drift() -> Result<()> {
    let mut shared = Archive::default();
    shared.run(&mut Delay::new()?)?;
    let book = shared.replay()?;
    for fault in [
        Fault::Inactive,
        Fault::Assigned,
        Fault::Changed,
        Fault::Drift,
    ] {
        assert!(run(&book, fault, &mut Archive::default()).is_err());
    }
    Ok(())
}
