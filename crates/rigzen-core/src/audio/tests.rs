//! All signals in this module are generated in memory.
use super::*;

fn near(actual: Option<f64>, expected: f64, tolerance: f64) {
    let actual = actual.expect("expected a finite reading");
    assert!(
        (actual - expected).abs() < tolerance,
        "{actual} vs {expected}"
    );
}

fn sine(frames: usize, peak: f32) -> Vec<f32> {
    (0..frames)
        .map(|i| peak * (std::f32::consts::TAU * (i % 48) as f32 / 48.0).sin())
        .collect()
}

fn render(signal: &Signal, l: f32, r: f32) -> Vec<f32> {
    signal
        .samples()
        .iter()
        .flat_map(|x| [x * l, x * r])
        .collect()
}

fn analyze(signal: &Signal, samples: &[f32]) -> Measurement {
    signal
        .measure(&signal.stereo_wav(samples).unwrap())
        .unwrap()
}

#[test]
fn bounded_wave_reader_accepts_standard_pcm_and_rejects_malformed_layouts() {
    for bits in [16u16, 24, 32] {
        let stride = bits / 8;
        let mut pcm = wave::encode(&[0.; 2], 1);
        pcm.truncate(36);
        pcm[4..8].copy_from_slice(&(36 + u32::from(stride) * 2).to_le_bytes());
        pcm[20..22].copy_from_slice(&1u16.to_le_bytes());
        pcm[28..32].copy_from_slice(&(u32::from(stride) * RATE as u32).to_le_bytes());
        pcm[32..34].copy_from_slice(&stride.to_le_bytes());
        pcm[34..36].copy_from_slice(&bits.to_le_bytes());
        pcm.extend(b"data");
        pcm.extend((u32::from(stride) * 2).to_le_bytes());
        for value in [-1_073_741_824i32, 536_870_912] {
            pcm.extend(&value.to_le_bytes()[4 - stride as usize..]);
        }
        assert_eq!(wave::decode(&pcm, 1).unwrap(), [-0.5, 0.25]);
    }
    let mut ext = wave::encode(&[0.4, -0.8], 2);
    ext[4..8].copy_from_slice(&80u32.to_le_bytes());
    ext[16..20].copy_from_slice(&40u32.to_le_bytes());
    ext[20..22].copy_from_slice(&0xfffeu16.to_le_bytes());
    ext.splice(
        36..36,
        [
            22, 0, 32, 0, 3, 0, 0, 0, 3, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113,
        ],
    );
    assert_eq!(wave::decode(&ext, 2).unwrap(), [0.4, -0.8]);
    ext[59] = 0;
    assert!(wave::decode(&ext, 2).is_err());
    let wave = wave::encode(&[0.01, 0.1], 1);
    assert!(wave::decode(&wave, 2).is_err());
    for n in 0..wave.len() {
        assert!(wave::decode(&wave[..n], 1).is_err());
    }
    for at in [0, 4, 8, 16, 20, 24, 28, 32, 34, 52] {
        let mut bad = wave.clone();
        bad[at] ^= 0x80;
        assert!(wave::decode(&bad, 1).is_err(), "accepted corrupt byte {at}");
    }
    for x in [f32::NAN, f32::INFINITY, -1.01, 1.2] {
        assert!(wave::decode(&wave::encode(&[x], 1), 1).is_err());
    }
}

#[test]
fn prepare_preserves_relative_gain_and_pads_a_repeatable_bounded_send() {
    let mut source = sine(3 * RATE, 0.4);
    for x in &mut source[RATE..] {
        *x *= 0.25;
    }
    let bytes = wave::encode(&source, 1);
    let signal = Signal::prepare(&bytes, 20).unwrap();
    assert_eq!(signal.samples().len(), 7 * RATE);
    assert!(signal.samples()[..=RATE].iter().all(|x| *x == 0.));
    assert!(signal.samples()[4 * RATE - 1..].iter().all(|x| *x == 0.));
    assert!((signal.samples()[RATE + 492] - 0.04).abs() < 0.00001);
    assert!((signal.samples()[2 * RATE + 492] - 0.01).abs() < 0.00001);
    assert!(signal.samples()[RATE + 12] < 0.004);
    assert_eq!(signal.plan().send_wav_sha256, digest(&signal.send_wav()));
    assert_eq!(
        signal.send_wav(),
        Signal::prepare(&bytes, 20).unwrap().send_wav()
    );
    assert_ne!(
        signal.send_wav(),
        Signal::prepare(&bytes, 12).unwrap().send_wav()
    );
    assert_eq!(
        wave::decode(&signal.send_wav(), 1).unwrap(),
        signal.samples()
    );
    assert!(Signal::prepare(&bytes, 49).is_err());
    for bad in [
        vec![0.; 3 * RATE],
        sine(RATE, 0.2),
        sine(3 * RATE, 0.8),
        sine(3 * RATE, 0.0001),
    ] {
        assert!(Signal::prepare(&wave::encode(&bad, 1), 0).is_err());
    }
    assert!(signal.measure(&signal.send_wav()).is_err());
    assert!(signal.measure(&wave::encode(&[0.; 4], 2)).is_err());
    assert!(signal.stereo_wav(&[0.; 4]).is_err());
}

#[test]
fn known_stereo_sine_and_three_pass_differences() {
    let peak = 10.0_f32.powf(-23.0 / 20.0);
    let bytes = wave::encode(&sine(3 * RATE, peak), 1);
    let signal = Signal::prepare(&bytes, 0).unwrap();
    near(Some(signal.plan.source_lufs), -26.0, 0.08);
    let passes = [("A", 1.0), ("B", 0.75), ("C", 0.5)]
        .into_iter()
        .map(|(name, gain)| {
            (
                name.to_owned(),
                analyze(&signal, &render(&signal, gain, gain)),
            )
        })
        .collect();
    let result = compare(signal, Origin::Synthetic, passes).unwrap();
    let top = &result.passes[0].levels;
    near(top.sections_lufs[0], -23., 0.08);
    near(top.integrated_lufs, -23., 0.22);
    near(top.true_peak_dbtp, -23., 0.1);
    near(top.sample_peak_dbfs, -23., 0.01);
    near(top.left_rms_dbfs, -26.37, 0.05);
    near(top.mono_loss_db, 0., 1e-8);
    assert!(top.bands_rms_dbfs[1].unwrap() > top.bands_rms_dbfs[0].unwrap() + 15.);
    assert_eq!(result.differences.len(), 3);
    near(result.differences[1].change_lu, -6.0206, 0.01);
    near(result.differences[1].change_peak_db, -6.0206, 0.01);
    near(result.differences[2].sections_change_lu[0], -3.5218, 0.01);
    assert!(result.trim_blockers.is_empty());
    near(result.passes[0].suggested_trim_db, -6.0206, 0.01);
    near(result.passes[2].suggested_trim_db, 0., 1e-9);
    assert!(!result.labels_verified_on_device);
}

#[test]
fn late_peaks_limit_matching_without_changing_playing_loudness() {
    let signal = Signal::prepare(&demo_reference(), 0).unwrap();
    let mut samples = render(&signal, 1., 1.);
    let dry = analyze(&signal, &samples);
    let last = samples.len() - 1;
    samples[last] = 0.95;
    let tail = analyze(&signal, &samples);
    assert_eq!(dry.levels.integrated_lufs, tail.levels.integrated_lufs);
    assert!(tail.levels.tail_rms_dbfs.is_some());
    let result = compare(
        signal,
        Origin::Synthetic,
        vec![("dry".into(), dry), ("decay".into(), tail)],
    )
    .unwrap();
    for p in &result.passes {
        let trim = p.suggested_trim_db.unwrap();
        assert!(trim < -2.5);
        assert!(trim + p.levels.true_peak_dbtp.unwrap() <= -3. + 1e-9);
    }
}

#[test]
fn silence_clipping_cancellation_and_background_disable_trims() {
    let signal = Signal::prepare(&demo_reference(), 0).unwrap();
    let silent = analyze(&signal, &render(&signal, 0., 0.));
    assert!(silent.levels.warnings.contains(&"no_usable_return"));
    assert!(silent.levels.integrated_lufs.is_none());
    let cancelled = analyze(&signal, &render(&signal, 1., -1.));
    assert!(
        cancelled
            .levels
            .warnings
            .contains(&"check_mono_cancellation")
    );
    let mut samples = render(&signal, 4., 0.);
    samples[..2 * RATE].fill(0.5);
    let bad = analyze(&signal, &samples);
    for code in [
        "possible_clipping",
        "check_stereo_return",
        "low_signal_over_background",
    ] {
        assert!(bad.levels.warnings.contains(&code));
    }
    let result = compare(
        signal,
        Origin::Synthetic,
        vec![
            ("A".into(), silent),
            ("B".into(), cancelled),
            ("C".into(), bad),
        ],
    )
    .unwrap();
    assert!(result.target_lufs.is_none());
    assert!(result.differences[0].change_lu.is_none());
    assert!(result.passes.iter().all(|p| p.suggested_trim_db.is_none()));
    assert!(serde_json::to_string(&result).is_ok());
}

#[test]
fn large_gaps_are_measured_without_a_correction_and_mismatched_sends_fail() {
    let signal = Signal::prepare(&demo_reference(), 0).unwrap();
    let normal = analyze(&signal, &render(&signal, 1., 1.));
    let quiet = analyze(&signal, &render(&signal, 0.1, 0.1));
    let result = compare(
        signal,
        Origin::Imported,
        vec![("A".into(), normal), ("B".into(), quiet)],
    )
    .unwrap();
    near(result.differences[0].change_lu, -20., 0.01);
    assert!(result.target_lufs.is_none());
    let signal = Signal::prepare(&demo_reference(), 0).unwrap();
    let a = analyze(&signal, &render(&signal, 1., 1.));
    let b = analyze(&signal, &render(&signal, 0.5, 0.5));
    let different = Signal::prepare(&demo_reference(), 1).unwrap();
    assert!(
        compare(
            different,
            Origin::Synthetic,
            vec![("A".into(), a), ("B".into(), b)]
        )
        .is_err()
    );
}

#[test]
fn missing_section_is_visible_even_with_a_loud_first_section() {
    let signal = Signal::prepare(&wave::encode(&sine(RATE * 12, 0.1), 1), 12).unwrap();
    let mut samples = render(&signal, 1., 1.);
    samples[2 * (LEAD + 10 * RATE)..].fill(0.);
    let take = analyze(&signal, &samples);
    assert!(take.levels.sections_lufs[0].is_some());
    assert_eq!(take.levels.sections_lufs[1], None);
    assert!(take.levels.warnings.contains(&"missing_return_section"));
}

#[test]
fn reject_ambiguous_labels() {
    for labels in [
        vec!["x"],
        vec!["x", "X"],
        vec!["", "x"],
        vec![" x", "y"],
        vec!["x\ny", "z"],
        vec!["x"; 9],
    ] {
        assert!(
            validate_labels(&labels.into_iter().map(String::from).collect::<Vec<_>>()).is_err()
        );
    }
}
