//! All executable members here are inert bytes. Only the separate smoke command
//! and the local pack operation may run a real standalone program.
use super::*;

const DEMO: &[u8] = b"stand-in for local build";
const WORKSPACE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/..");

fn inputs(p: Platform) -> Result<Files> {
    let root = Path::new(WORKSPACE);
    let mut files = Files::from([
        (p.exe().to_owned(), DEMO.to_vec()),
        (NOTICES.to_owned(), b"test notice".to_vec()),
    ]);
    for doc in guides(root)? {
        files.insert(doc.to_owned(), fs::read(root.join(doc))?);
    }
    Ok(files)
}

struct Matrix {
    tmp: tempfile::TempDir,
    source: PathBuf,
    out: PathBuf,
}
impl Matrix {
    fn new() -> Result<Self> {
        let tmp = tempfile::tempdir()?;
        let source = tmp.path().join("artifacts");
        let out = tmp.path().join("release");
        let m = Self { tmp, source, out };
        for p in PLATFORMS {
            fs::create_dir_all(m.source.join(p.platform))?;
            let files = inputs(p)?;
            m.replace(p, &files)?;
            for name in guides(Path::new(WORKSPACE))? {
                let path = m.tmp.path().join(name);
                fs::create_dir_all(path.parent().unwrap())?;
                fs::write(path, &files[name])?;
            }
        }
        Ok(m)
    }
    fn path(&self, p: Platform) -> PathBuf {
        self.source.join(p.platform).join(p.filename())
    }
    fn replace(&self, p: Platform, files: &Files) -> Result<()> {
        let data = archive::encode(files, p)?;
        let file = self.path(p);
        fs::write(&file, &data)?;
        fs::write(
            file.with_file_name(format!("{}.sha256", p.filename())),
            checksum(&p.filename(), &data),
        )?;
        Ok(())
    }
    fn collect(&self) -> Result<()> {
        collect(self.tmp.path(), &self.source, &self.out)
    }
    fn rejected(&self, reason: &str) {
        let err = self.collect().unwrap_err();
        assert!(err.to_string().contains(reason), "{err:#}");
        assert!(!self.out.exists());
    }
}

#[test]
fn release_has_one_checksum_for_each_platform() -> Result<()> {
    let m = Matrix::new()?;
    m.collect()?;
    let sums = fs::read_to_string(m.out.join("SHA256SUMS"))?;
    assert_eq!(sums.lines().count(), 5);
    for p in PLATFORMS {
        let bytes = fs::read(m.out.join(p.filename()))?;
        assert!(sums.contains(&checksum(&p.filename(), &bytes)));
    }
    Ok(())
}

#[test]
fn partial_matrix_cannot_stage() -> Result<()> {
    let m = Matrix::new()?;
    fs::rename(m.source.join("windows-x64"), m.source.join("unexpected"))?;
    m.rejected("matrix");
    Ok(())
}

#[test]
fn byte_change_cannot_stage() -> Result<()> {
    let m = Matrix::new()?;
    fs::OpenOptions::new()
        .append(true)
        .open(m.path(PLATFORMS[0]))?
        .write_all(b"changed")?;
    m.rejected("Checksum");
    Ok(())
}

#[test]
fn checksum_alone_cannot_authorize_extra_files() -> Result<()> {
    let m = Matrix::new()?;
    for p in [PLATFORMS[0], PLATFORMS[1]] {
        let mut files = inputs(p)?;
        files.insert("other.txt".into(), b"unexpected".to_vec());
        m.replace(p, &files)?;
        m.rejected("contents");
        m.replace(p, &inputs(p)?)?;
    }
    Ok(())
}

#[test]
fn zip_local_header_must_match_the_directory() -> Result<()> {
    let p = PLATFORMS[0];
    let mut bytes = archive::encode(&inputs(p)?, p)?;
    let marker = b"README.md";
    let first = bytes
        .windows(marker.len())
        .position(|chunk| chunk == marker)
        .unwrap();
    bytes[first] = b'X';
    assert!(archive::contents(&bytes, p, &guides(Path::new(WORKSPACE))?).is_err());
    Ok(())
}

#[test]
fn tar_rejects_links_and_a_missing_executable_bit() -> Result<()> {
    use flate2::{Compression, write::GzEncoder};
    let p = PLATFORMS[1];
    for (kind, reason) in [
        (tar::EntryType::Symlink, "Invalid tar member"),
        (tar::EntryType::Regular, "Missing executable bit"),
    ] {
        let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
        let mut h = tar::Header::new_ustar();
        h.set_size(DEMO.len() as u64);
        h.set_entry_type(kind);
        h.set_mode(0o644);
        tar.append_data(&mut h, p.exe(), DEMO)?;
        let data = tar.into_inner()?.finish()?;
        let err = archive::contents(&data, p, DOCS).unwrap_err();
        assert_eq!(err.to_string(), reason);
    }
    Ok(())
}

#[test]
fn collect_does_not_execute_downloaded_packages() -> Result<()> {
    let m = Matrix::new()?;
    m.collect()?;
    for p in PLATFORMS {
        // The stand-ins are not runnable. No extracted program appears in release/.
        assert!(!m.out.join(p.exe()).exists());
        assert_eq!(fs::read(m.out.join(p.filename()))?, fs::read(m.path(p))?);
    }
    Ok(())
}

#[test]
fn embedded_build_paths_and_replaced_docs_block_collection() -> Result<()> {
    let m = Matrix::new()?;
    let p = PLATFORMS[0];
    let mut files = inputs(p)?;
    files.insert(
        p.exe().to_owned(),
        r"\Users\"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect(),
    );
    m.replace(p, &files)?;
    m.rejected("profile path");
    let mut files = inputs(p)?;
    files.insert("README.md".into(), b"replacement".to_vec());
    m.replace(p, &files)?;
    m.rejected("Unexpected README");
    Ok(())
}

fn local(p: Platform) -> Result<tempfile::TempDir> {
    let dir = tempfile::Builder::new().prefix("local build ").tempdir()?;
    for (name, bytes) in inputs(p)? {
        let root = dir.path();
        let dest = if name == p.exe() {
            root.join("target").join(p.target).join("release")
        } else if name == NOTICES {
            root.join("target")
        } else {
            root.to_owned()
        }
        .join(name);
        fs::create_dir_all(dest.parent().unwrap())?;
        fs::write(dest, bytes)?;
    }
    Ok(dir)
}

#[test]
fn pack_checks_exact_local_bytes_before_staging() -> Result<()> {
    let p = PLATFORMS[0];
    let dir = local(p)?;
    let root = dir.path();
    let archive = root.join("dist").join(p.filename());
    let sidecar = archive.with_file_name(format!("{}.sha256", p.filename()));
    let mut checked = false;
    pack(root, &root.join("target"), p, |binary| {
        assert_eq!(fs::read(binary)?, DEMO);
        assert!(!binary.starts_with(root));
        assert!(!archive.exists());
        checked = true;
        Ok(())
    })?;
    assert!(checked);
    let bytes = fs::read(&archive)?;
    assert_eq!(archive::contents(&bytes, p, &guides(root)?)?[p.exe()], DEMO);
    assert_eq!(
        fs::read_to_string(&sidecar)?,
        checksum(&p.filename(), &bytes)
    );
    fs::remove_file(&archive)?;
    assert!(
        pack(root, &root.join("target"), p, |_| panic!(
            "unexpected smoke"
        ))
        .is_err()
    );
    assert!(!archive.exists() && sidecar.exists());
    Ok(())
}

#[test]
fn checkout_only_doc_link_blocks_pack_before_smoke() -> Result<()> {
    let p = PLATFORMS[0];
    let dir = local(p)?;
    let root = dir.path();
    fs::write(root.join("local.md"), b"checkout only")?;
    fs::OpenOptions::new()
        .append(true)
        .open(root.join("docs/qc.md"))?
        .write_all(b"\n[Checked-in file](../local.md#section)\n")?;
    let err = pack(root, &root.join("target"), p, |_| {
        panic!("unexpected smoke")
    })
    .unwrap_err();
    assert!(
        err.to_string().contains("Unpackaged link in docs/qc.md"),
        "{err:#}"
    );
    assert!(!root.join("dist").join(p.filename()).exists());
    Ok(())
}

#[test]
fn rehearsal_failure_cannot_publish_a_package() -> Result<()> {
    let p = PLATFORMS[4];
    let dir = local(p)?;
    let root = dir.path();
    let err = pack(root, &root.join("target"), p, |_| {
        anyhow::bail!("rehearsal failed")
    })
    .unwrap_err();
    assert_eq!(err.to_string(), "rehearsal failed");
    assert_eq!(fs::read_dir(root.join("dist"))?.count(), 0);
    Ok(())
}

#[test]
fn different_archived_binary_is_never_started() -> Result<()> {
    let p = PLATFORMS[2];
    let mut files = inputs(p)?;
    let archive = archive::encode(&files, p)?;
    files.insert(p.exe().into(), b"different build".to_vec());
    let err = verify_local(
        &archive,
        p,
        &guides(Path::new(WORKSPACE))?,
        |key| Ok(files[key].clone()),
        |_| panic!("unexpected smoke"),
    )
    .unwrap_err();
    assert!(err.to_string().contains("differs from build"), "{err:#}");
    Ok(())
}

#[test]
fn guide_allowlist_tracks_only_specific_checkout_files() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    fs::create_dir(root.join("docs"))?;
    assert_eq!(guides(root)?, DOCS);
    for name in ["tone-parameters", "audio", "sweep", "local"] {
        fs::write(root.join(format!("docs/{name}.md")), b"guide")?;
    }
    assert_eq!(
        &guides(root)?[DOCS.len()..],
        ["docs/tone-parameters.md", "docs/audio.md", "docs/sweep.md"]
    );
    Ok(())
}

#[test]
fn mismatched_release_tag_stops_before_build() -> Result<()> {
    assert!(
        plan("refs/tags/unrelated")
            .unwrap_err()
            .to_string()
            .contains("Tag")
    );
    let value = plan(&format!("refs/tags/v{VERSION}"))?;
    let (tag, matrix) = value.split_once("\nmatrix=").unwrap();
    assert_eq!(tag, format!("tag=v{VERSION}"));
    let data: serde_json::Value = serde_json::from_str(matrix)?;
    assert_eq!(data["include"].as_array().unwrap().len(), 5);
    Ok(())
}
