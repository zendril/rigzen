//! A dormant delay subdivision requires its own activation, scene
//! assignment, reversal and shared-parent restoration on the same insert.
use super::*;

struct Switched {
    delay: Delay,
    requests: usize,
    drift: bool,
}
impl Transport for Switched {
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
            return self.delay.send(report);
        }
        let params = &mut self.delay.inner.grid.chains[2].models[0].params;
        let raw = &report[3..end];
        let req = Request::decode(raw)?;
        let body = &raw[req.encoded_len()..];
        let check = |index: u8, value: f32| {
            assert_eq!(&body[..11], &[26, 19, 90, 17, 42, 13, 18, 9, 42, 5, 21]);
            assert_eq!(&body[11..15], &value.to_le_bytes());
            assert_eq!(&body[15..], &[48, index, 40, 0, 112, 2]);
        };
        assert!(!params[0].scene_mode);
        match self.requests {
            2 | 6 => {
                let v = if self.requests == 2 { 1. } else { 0. };
                check(0, v);
                params[0].param_values.fill(ParamValue::from_float(v));
                if self.drift {
                    params[1].param_values[3] = ParamValue::from_float(0.7);
                }
            }
            3 => {
                assert_eq!(
                    body,
                    &[26, 14, 90, 12, 42, 8, 18, 4, 32, 1, 48, 1, 40, 0, 112, 2]
                );
                params[1].scene_mode = true;
            }
            4 | 5 => {
                let v = if self.requests == 4 { 0. } else { 0.5 };
                check(1, v);
                assert!(params[1].scene_mode);
                params[1].param_values[0] = ParamValue::from_float(v);
            }
            _ => panic!("unexpected activation"),
        }
        Ok(())
    }
}

fn activated(book: &qc::Catalog) -> Result<VerificationPlan> {
    VerificationPlan::shared_scene_batch(
        source()?,
        8,
        &[37],
        "activated",
        Isolation::default(),
        book,
    )
}

fn record(book: &qc::Catalog, log: &mut Archive, drift: bool) -> Result<Value> {
    let mut qc = Switched {
        delay: Delay::new()?,
        requests: 0,
        drift,
    };
    let plan = activated(book)?;
    let id = plan.review()["plan_id"].as_str().unwrap().to_owned();
    let result = verify_models(&mut qc, plan.approve(&id)?, |mut row, observed| {
        let n = log.events.len() + 1;
        row["sequence"] = n.into();
        if let Some(bytes) = observed {
            row["file"] = format!("grid-{n:06}.pb").into();
            log.grids.insert(n, bytes.to_vec());
        }
        log.events.push(row);
        Ok(())
    });
    assert_eq!(qc.requests, if drift { 2 } else { 6 });
    result
}

#[test]
fn activated_scene_trial_checks_parent_before_assigning_and_restores_it() -> Result<()> {
    let mut first = Archive::default();
    first.run(&mut Delay::new()?)?;
    let book = first.replay()?;
    let plan = activated(&book)?;
    let preview = plan.review();
    assert_eq!(preview["version"], 13);
    assert_eq!(preview["grid_requests"], 6);
    assert_eq!(preview["shared_parent_writes"], 2);
    assert_eq!(preview["trials"][0]["controls"][0]["key"], "Note");
    let mut broken = first.clone();
    broken.events.pop();
    assert!(activated(&broken.replay()?).is_err());
    assert!(record(&book, &mut Archive::default(), true).is_err());
    let mut scene = Archive::default();
    record(&book, &mut scene, false)?;
    assert!(replay(empty()?, preview, &scene).is_err());
    let approved = replay(book, preview, &scene)?;
    let info = approved.tone_models(Some(37))?;
    assert_eq!(
        info["models"][0]["catalog_session"]["scene_dependent_keys"],
        json!(["Note"])
    );
    let base = crate::tone::Draft::parse(
        br#"{"format":"rigzen.tone","version":1,"name":"Test","blocks":{"R1C1":{"id":37}}}"#,
        &approved,
    )?;
    let changed = base.revise(&approved, "R1C1", "Note", Some('A'), json!("1/8"))?;
    let initial = crate::tone::catalog_session::rehearse(&approved, &changed, &changed)?;
    assert_eq!(initial["revision_requests"], 0);
    assert_eq!(initial["repeat_requests"], 0);
    let report = crate::tone::catalog_session::rehearse(&approved, &base, &changed)?;
    assert_eq!(report["revision_requests"], 3);
    assert_eq!(report["repeat_requests"], 0);
    assert!(
        changed
            .revise(&approved, "R1C1", "Sync", None, json!(false))
            .is_err()
    );
    scene.grids.remove(&13);
    assert!(replay(first.replay()?, preview, &scene).is_err());
    Ok(())
}
