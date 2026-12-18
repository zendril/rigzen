//! A fixed set of regular files. Never extract an archive-supplied path.
use crate::release::Platform;
use anyhow::{Context, Result, ensure};
use flate2::{Compression, bufread::GzDecoder, write::GzEncoder};
use std::{
    collections::BTreeMap,
    io::{Cursor, Read, Write},
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

pub type Files = BTreeMap<String, Vec<u8>>;
pub const MAX_FILE: u64 = 64 << 20;
pub const MAX_PACKAGE: u64 = 128 << 20;

pub fn encode(files: &Files, p: Platform) -> Result<Vec<u8>> {
    if p.windows() {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let options =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, data) in files {
            zip.start_file(name, options)?;
            zip.write_all(data)?;
        }
        Ok(zip.finish()?.into_inner())
    } else {
        let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::default()));
        for (name, data) in files {
            let mut h = tar::Header::new_ustar();
            h.set_size(data.len() as u64);
            h.set_mode(if name == p.exe() { 0o755 } else { 0o644 });
            h.set_mtime(0);
            h.set_uid(0);
            h.set_gid(0);
            h.set_entry_type(tar::EntryType::Regular);
            tar.append_data(&mut h, name, data.as_slice())?;
        }
        Ok(tar.into_inner()?.finish()?)
    }
}

pub fn contents(data: &[u8], p: Platform, docs: &[&'static str]) -> Result<Files> {
    ensure!((data.len() as u64) < MAX_PACKAGE, "oversized package");
    let mut files = Files::new();
    let mut budget = MAX_PACKAGE;
    let mut add = |name: &[u8], size: u64, input: &mut dyn Read| -> Result<()> {
        let key = p
            .members(docs)
            .find(|s| s.as_bytes() == name)
            .context("Unexpected archive contents")?;
        ensure!(!files.contains_key(key), "Duplicate archive contents");
        ensure!(
            (1..MAX_FILE).contains(&size) && size <= budget,
            "Invalid member size"
        );
        let mut bytes = Vec::new();
        input.take(size + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 == size, "Incomplete archive member");
        budget -= size;
        files.insert(key.to_owned(), bytes);
        Ok(())
    };
    if p.windows() {
        let mut z = ZipArchive::new(Cursor::new(data))?;
        ensure!(
            z.len() == p.members(docs).count() && z.offset() == 0 && !z.has_overlapping_files()?,
            "Unexpected ZIP contents"
        );
        // Inspect both views. A sequential unzipper and a directory-based
        // reader must see the same regular files in this package.
        let mut records = Cursor::new(data);
        for i in 0..z.len() {
            let mut file = z.by_index(i)?;
            let kind = file.unix_mode().unwrap_or(0) & 0o170000;
            ensure!(
                file.is_file() && matches!(kind, 0 | 0o100000) && !file.encrypted(),
                "Invalid ZIP member"
            );
            ensure!(
                file.header_start() == records.position(),
                "Unexpected ZIP contents"
            );
            let local = zip::read::read_zipfile_from_stream(&mut records)?
                .context("missing local ZIP member")?;
            ensure!(
                local.name_raw() == file.name_raw()
                    && local.size() == file.size()
                    && local.compressed_size() == file.compressed_size()
                    && local.compression() == file.compression()
                    && local.crc32() == file.crc32(),
                "Mismatched ZIP headers"
            );
            add(local.name_raw(), file.size(), &mut file)?;
        }
        ensure!(
            records.position() == z.central_directory_start(),
            "Unexpected ZIP data"
        );
    } else {
        let mut tar = tar::Archive::new(GzDecoder::new(data));
        for item in tar.entries()?.raw(true) {
            let mut file = item?;
            let header = file.header();
            ensure!(header.entry_type().is_file(), "Invalid tar member");
            let name = header.path_bytes().into_owned();
            if name == p.exe().as_bytes() {
                ensure!(header.mode()? & 0o111 != 0, "Missing executable bit");
            }
            add(&name, file.size(), &mut file)?;
        }
        // Consume the end padding and verify the gzip trailer, including its CRC.
        let mut gzip = tar.into_inner();
        let mut tail = Vec::new();
        gzip.by_ref().take(10241).read_to_end(&mut tail)?;
        ensure!(
            gzip.get_ref().is_empty()
                && (512..=10240).contains(&tail.len())
                && tail.iter().all(|&b| b == 0),
            "Invalid tar trailer"
        );
    }
    ensure!(
        files.len() == p.members(docs).count(),
        "Missing archive contents"
    );
    Ok(files)
}
