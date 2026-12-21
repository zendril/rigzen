use super::*;

fn take(frames: usize, input: f32, output: f32) -> Take {
    let mut samples = Samples::default();
    let mut row = [[None; 2]; 6];
    row[0][0] = Some(input);
    row[1][1] = Some(output);
    for _ in 0..frames {
        samples.push(row).unwrap();
    }
    samples.finish(8, 2, "Example".into(), 'D', false).unwrap()
}

#[test]
fn louder_side_per_frame_and_missing_values_are_distinct_from_the_floor() -> Result<()> {
    let mut samples = Samples::default();
    for (l, r) in [(0.5, 0.25), (0.25, 0.75), (0.875, 0.125), (0.25, 0.25)] {
        let mut channels = [[None; 2]; 6];
        channels[0][0] = Some(0.75);
        channels[1] = [Some(l), Some(r)];
        channels[2][0] = Some(0.0);
        channels[3][1] = Some(if r < 0.5 { 0.0 } else { 0.5 });
        let frame = samples.push(channels)?;
        assert_eq!(frame[0], Some(-10.0));
        assert_eq!(frame[2], None);
    }
    let t = samples.finish(8, 0, String::new(), 'A', true)?;
    assert_eq!(t.status, "ok");
    assert_eq!(t.taps.grid12.peak_db, Some(-5.0));
    assert_eq!(t.taps.grid12.median_db, Some(-15.0));
    assert_eq!(t.taps.grid34.readings, 4);
    assert_eq!(t.taps.grid34.peak_db, None);
    assert_eq!(t.taps.out12.peak_db, Some(-20.0));
    assert_eq!(t.taps.out12.median_db, None);
    assert_eq!(t.taps.out34.readings, 0);
    assert_eq!(t.taps.headphones.peak_db, None);
    Ok(())
}

#[test]
fn never_treat_missing_or_overloaded_signal_as_a_level_comparison() {
    let good = take(6, 0.5, 0.25);
    for (t, status) in [
        (take(0, 0.5, 0.5), "no_frames"),
        (take(3, 0.5, 0.5), "too_few_frames"),
        (take(6, 0.0, 0.5), "no_input"),
        (take(6, 0.5, 0.0), "no_output"),
        (take(6, 1.0, 0.5), "full_scale"),
        (take(6, 0.5, 1.3), "full_scale"),
    ] {
        assert_eq!(t.status, status);
        assert!(compare(&t, &good).is_err());
        assert!(compare(&good, &t).is_err());
    }
    assert_eq!(take(4, 0.5, 1.25).taps.grid12.peak_db, Some(0.0));
    for bad in [-0.1, f32::NAN, f32::INFINITY, 1.31, f32::MAX] {
        let mut samples = Samples::default();
        let mut channels = [[None; 2]; 6];
        channels[5] = [Some(0.75), Some(bad)];
        assert!(samples.push(channels).is_err());
    }
}

#[test]
fn compare_matching_taps_and_warn_about_a_different_attack() -> Result<()> {
    let reference = take(8, 0.625, 0.5);
    let a: Take = serde_json::from_slice(&serde_json::to_vec(&reference)?)?;
    let mut b = take(7, 0.75, 0.375);
    b.position = 42;
    b.scene = 'B';
    let comparison = compare(&a, &b)?;
    assert_eq!(comparison["input_peak_delta_db"], 5.0);
    assert_eq!(comparison["input_peak_mismatch"], true);
    assert_eq!(comparison["taps"]["grid12"]["peak_delta_db"], -5.0);
    assert_eq!(comparison["taps"]["grid12"]["median_delta_db"], -5.0);
    assert!(comparison["taps"]["headphones"]["peak_delta_db"].is_null());
    assert_eq!(compare(&a, &a)?["input_peak_mismatch"], false);
    assert_eq!(compare(&b, &a)?["taps"]["grid12"]["peak_delta_db"], 5.0);
    b.seconds = 7;
    assert!(compare(&a, &b).is_err());
    b.seconds = 8;
    std::mem::swap(&mut b.taps.grid12, &mut b.taps.out12);
    assert!(compare(&a, &b).is_err());
    Ok(())
}

#[test]
fn revalidate_untrusted_reports_before_comparing() {
    let t = take(8, 0.5, 0.75);
    for modify in [
        |r: &mut Take| r.status = "other".into(),
        |r: &mut Take| r.input_signal = false,
        |r: &mut Take| r.output_signal = false,
        |r: &mut Take| r.version = 2,
        |r: &mut Take| r.firmware.clear(),
        |r: &mut Take| r.scene = 'I',
        |r: &mut Take| r.position = 256,
        |r: &mut Take| r.preset = "bad\nname".into(),
        |r: &mut Take| r.seconds = 0,
        |r: &mut Take| r.seconds = 31,
        |r: &mut Take| r.frames = MAX_REPORTS + 1,
        |r: &mut Take| r.taps.input1.readings = 9,
        |r: &mut Take| r.taps.input1.median_db = Some(-1.0),
        |r: &mut Take| r.taps.input1.median_db = Some(f64::NAN),
        |r: &mut Take| r.taps.input1.peak_db = None,
        |r: &mut Take| r.taps.input1.peak_db = Some(f64::MAX),
        |r: &mut Take| r.taps.grid12.median_db = Some(-40.0),
    ] {
        let mut changed = t.clone();
        modify(&mut changed);
        assert!(compare(&t, &changed).is_err());
    }
    let mut value = json!(t);
    value["taps"]["grid12"]["extra"] = json!("unexpected");
    assert!(serde_json::from_value::<Take>(value).is_err());
}
