use super::*;
use clap::Parser;
use hound::WavWriter;
use zip::{ZipWriter, write::SimpleFileOptions};

const RATE: u32 = 500;

fn fixture(channels: u16) -> Result<Vec<u8>> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for number in [1, 2] {
        let mut bytes = Cursor::new(Vec::new());
        let mut wav = WavWriter::new(
            &mut bytes,
            WavSpec {
                channels,
                sample_rate: RATE,
                bits_per_sample: 24,
                sample_format: SampleFormat::Int,
            },
        )?;
        for frame in 0..2 * RATE {
            // The unselected second of each performance is distinguishable too.
            let left: i32 = if number == 1 + frame / RATE {
                number as i32 * 1000
            } else {
                -3000
            };
            wav.write_sample(left)?;
            if channels == 2 {
                wav.write_sample(-left)?;
            }
        }
        wav.finalize()?;
        zip.start_file(
            format!("P3_music/audio/directinput/directinput_{number:02}.wav"),
            SimpleFileOptions::default(),
        )?;
        zip.write_all(bytes.get_ref())?;
    }
    Ok(zip.finish()?.into_inner())
}

fn prepare(input: &[u8], expected: &str, out: &Path) -> Result<()> {
    let archive = verified(input, expected)?;
    let wav = assemble(archive, RATE, 1, &[(2, 1), (1, 0)])?;
    save(out, &wav)
}

#[test]
fn verified_archive_preserves_level_channel_order_and_edges() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let out = temp.path().join("new");
    let input = fixture(2)?;
    prepare(&input, &digest(&input), &out)?;
    assert_eq!(fs::read_to_string(out.join("CREDITS.txt"))?, CREDIT);
    let bytes = fs::read(out.join("reference.wav"))?;
    assert_eq!(bytes.len(), 44 + 2 * RATE as usize * 3);
    let reader = WavReader::new(Cursor::new(&bytes))?;
    assert_eq!(reader.spec().sample_rate, RATE);
    assert_eq!(reader.spec().channels, 1);
    assert_eq!(reader.spec().bits_per_sample, 24);
    assert_eq!(reader.duration(), RATE * 2);
    let values = reader
        .into_samples::<i32>()
        .collect::<hound::Result<Vec<_>>>()?;
    assert_eq!(&values[..6], &[0, 400, 800, 1200, 1600, 2000]);
    assert_eq!(&values[498..503], &[400, 0, 0, 200, 400]);
    assert_eq!(&values[994..], &[1000, 800, 600, 400, 200, 0]);
    assert!(save(&out, b"replacement").is_err());
    assert_eq!(fs::read(out.join("reference.wav"))?, bytes);
    Ok(())
}

#[test]
fn checksum_channel_and_short_recording_errors_leave_no_output() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let out = temp.path().join("new");
    let err = prepare(b"unverified", ARCHIVE_HASH, &out).unwrap_err();
    assert!(err.to_string().contains("checksum"));
    let mono = fixture(1)?;
    let err = prepare(&mono, &digest(&mono), &out).unwrap_err();
    assert!(err.to_string().contains("stereo"));
    let stereo = fixture(2)?;
    let archive = verified(&stereo[..], &digest(&stereo))?;
    let err = assemble(archive, RATE, 2, &[(2, 1)]).unwrap_err();
    assert!(err.to_string().contains("truncated"));
    assert!(!out.exists());
    Ok(())
}

#[test]
fn command_requires_exactly_one_source() {
    let base = ["xtask", "prepare-di", "--out", "new"];
    let accepts = |args: &[&str]| crate::Task::try_parse_from(base.iter().chain(args)).is_ok();
    assert!(!accepts(&[]));
    assert!(!accepts(&["--download", "--archive", "input.zip"]));
    assert!(accepts(&["--download"]));
    assert!(accepts(&["--archive", "input.zip"]));
}
