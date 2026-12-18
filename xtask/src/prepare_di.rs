//! Assemble one private reference from the published Guitar-TECHS archive.
//! No device, player or network access is needed for the local archive path.
use anyhow::{Context, Result, ensure};
use hound::{SampleFormat, WavReader, WavSpec};
use rigzen_core::digest;
use sha2::{Digest, Sha256};
use std::{
    fmt::Write as _,
    fs::{self, File},
    io::{Cursor, Read, Seek, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use zip::ZipArchive;

const URL: &str = "https://zenodo.org/records/14963133/files/P3_music.zip?download=1";
const ARCHIVE_HASH: &str = "033489e22600751fb5a1633e7d856b901c6782e0486fa02135e830780d9dbfe2";
const MAX_ARCHIVE: u64 = 130_000_000;
const MAX_RECORDING: u64 = 32 << 20;
const CREDIT: &str = "Guitar-TECHS (2025), CC BY 4.0
https://creativecommons.org/licenses/by/4.0/
Hegel Emmanuel Pedroza Villalobos, Termeh Taheri, Wallace Abreu, Ryan Corey
and Iran R. Roman. https://zenodo.org/records/14963133
Pedroza et al., ICASSP 2025. https://doi.org/10.1109/ICASSP49660.2025.10887996
P3 direct inputs 05 (10-20s), 02 (0-10s) and 06 (20-30s).
Left channel, concatenated with 10 ms fades. Relative levels preserved.
";

#[derive(clap::Args)]
pub struct Options {
    /// Read an existing Guitar-TECHS P3_music.zip without a network request.
    #[arg(
        long,
        required_unless_present = "download",
        conflicts_with = "download"
    )]
    archive: Option<PathBuf>,
    /// Explicitly fetch the archive from Zenodo with curl (up to 130 MB).
    #[arg(long)]
    download: bool,
    /// A new private directory for reference.wav and CREDITS.txt.
    #[arg(long)]
    out: PathBuf,
}

pub fn run(options: Options) -> Result<()> {
    ensure!(!options.out.try_exists()?, "--out must be a new directory");
    let archive = if options.download {
        let mut child = Command::new("curl")
            .args([
                "--disable",
                "--fail",
                "--silent",
                "--show-error",
                "--location",
                "--proto",
                "=https",
                "--max-time",
                "120",
                URL,
            ])
            .stdout(Stdio::piped())
            .spawn()
            .context("--download requires curl. Alternatively use --archive P3_music.zip")?;
        let result = verified(
            child.stdout.take().context("missing curl output")?,
            ARCHIVE_HASH,
        );
        let status = child.wait()?;
        ensure!(status.success(), "Guitar-TECHS download failed ({status})");
        result?
    } else {
        let path = options.archive.context("choose --archive or --download")?;
        verified(File::open(path)?, ARCHIVE_HASH)?
    };
    let wav = assemble(archive, 48_000, 10, &[(5, 10), (2, 0), (6, 20)])?;
    save(&options.out, &wav)
}

// Check the exact bytes we later decompress, even if the source file changes.
fn verified(mut input: impl Read, expected: &str) -> Result<ZipArchive<File>> {
    let mut file = tempfile::tempfile()?;
    let mut hash = Sha256::new();
    let mut buf = [0; 64 * 1024];
    let mut size = 0;
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        size += n as u64;
        ensure!(size <= MAX_ARCHIVE, "unexpected archive size");
        hash.update(&buf[..n]);
        file.write_all(&buf[..n])?;
    }
    let mut actual = String::with_capacity(64);
    for byte in hash.finalize() {
        write!(actual, "{byte:02x}")?;
    }
    ensure!(actual == expected, "Guitar-TECHS archive checksum mismatch");
    file.rewind()?;
    Ok(ZipArchive::new(file)?)
}

fn assemble(
    mut archive: ZipArchive<File>,
    rate: u32,
    seconds: u32,
    excerpts: &[(u8, u32)],
) -> Result<Vec<u8>> {
    let frames = rate * seconds;
    let fade = rate / 100;
    let size = frames * 3 * excerpts.len() as u32;
    // Keep the original 44-byte PCM header. The reference digest covers it too.
    let mut wav = Vec::with_capacity(44 + size as usize);
    wav.extend(b"RIFF");
    wav.extend((36 + size).to_le_bytes());
    wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wav.extend(rate.to_le_bytes());
    wav.extend((rate * 3).to_le_bytes());
    wav.extend(b"\x03\0\x18\0data");
    wav.extend(size.to_le_bytes());

    for &(number, start) in excerpts {
        let name = format!("P3_music/audio/directinput/directinput_{number:02}.wav");
        let entry = archive.by_name(&name)?;
        let len = entry.size();
        ensure!(len <= MAX_RECORDING, "unexpected recording size");
        let mut data = Vec::with_capacity(len as usize);
        entry.take(len + 1).read_to_end(&mut data)?;
        ensure!(data.len() as u64 == len, "recording size mismatch");
        let mut reader = WavReader::new(Cursor::new(data))?;
        let spec = WavSpec {
            channels: 2,
            sample_rate: rate,
            bits_per_sample: 24,
            sample_format: SampleFormat::Int,
        };
        ensure!(
            reader.spec() == spec,
            "expected 24-bit stereo DI at {rate} Hz"
        );
        ensure!(
            reader.duration() >= start * rate + frames,
            "truncated excerpt"
        );
        reader.seek(start * rate)?;
        let mut samples = reader.samples::<i32>();
        for index in 0..frames {
            let left = samples.next().context("truncated left channel")??;
            samples.next().context("truncated right channel")??;
            let edge = index.min(frames - 1 - index);
            let sample = if edge < fade {
                (f64::from(left) * f64::from(edge) / f64::from(fade)).round_ties_even() as i32
            } else {
                left
            };
            wav.extend(&sample.to_le_bytes()[..3]);
        }
    }
    Ok(wav)
}

fn save(out: &Path, wav: &[u8]) -> Result<()> {
    fs::create_dir(out).context("--out must be a new directory")?;
    let path = out.join("reference.wav");
    File::create_new(out.join("CREDITS.txt"))?.write_all(CREDIT.as_bytes())?;
    File::create_new(&path)?.write_all(wav)?;
    println!("{}  SHA-256 {}", path.display(), digest(wav));
    Ok(())
}

#[cfg(test)]
mod tests;
