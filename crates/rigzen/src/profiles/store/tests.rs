use super::*;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Result<Self> {
        static SERIAL: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().canonicalize()?.join(format!(
            "rigzen-store-{}-{}-{}",
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        fs::create_dir(&path)?;
        Ok(Self(path))
    }
    fn root(&self) -> PathBuf {
        self.0.join("store")
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn update(device: &str, count: u32) -> Result<DeviceProfile> {
    let mut p = embedded(device)?;
    p.revision += count;
    Ok(p)
}

fn put(root: &Path, p: &DeviceProfile) -> Result<Value> {
    install(root, &serde_json::to_vec_pretty(p)?, &p.sha256())
}

#[test]
fn only_pinned_current_profiles_can_initialize_a_store() -> Result<()> {
    let temp = Scratch::new()?;
    let root = temp.root();
    let p = embedded("qc")?;
    assert!(load(&root).is_err());
    assert!(history(&root).is_err());
    assert!(install(&root, &serde_json::to_vec(&p)?, &"f".repeat(64)).is_err());
    let mut invalid = p.clone();
    invalid.version = 2;
    assert!(put(&root, &invalid).is_err());
    let mut future = update("qc", 1)?;
    future.firmware = "7.8.9".into();
    for section in future.sections.values_mut() {
        if section.get("firmware").is_some() {
            section["firmware"] = "7.8.9".into();
        }
    }
    assert!(put(&root, &future).is_err());
    assert!(!root.exists());
    let report = put(&root, &p)?;
    assert_eq!(report["status"], "installed");
    assert_eq!(report["device_writes"], 0);
    assert_eq!(load(&root)?, std::slice::from_ref(&p));
    let before = fs::read(root.join("selection.json"))?;
    assert_eq!(put(&root, &p)?["status"], "unchanged");
    assert_eq!(fs::read(root.join("selection.json"))?, before);
    assert_eq!(rollback(&root, "qc", &p.sha256())?["source"], "embedded");
    assert!(load(&root)?.is_empty());
    assert!(rollback(&root, "qc", &p.sha256()).is_err());
    Ok(())
}

#[test]
fn same_hash_with_a_different_revision_does_not_drop_the_selection() -> Result<()> {
    let root = Scratch::new()?;
    let path = root.root();
    let p = update("qc", 1)?;
    put(&path, &p)?;
    let file = path.join("selection.json");
    let mut manifest: Selection = serde_json::from_slice(&fs::read(&file)?)?;
    let mut pin = Pin::of(&p);
    pin.revision += 1;
    manifest.history.get_mut("qc").unwrap().events.push(Event {
        action: Action::Install,
        profile: pin,
    });
    manifest.sha256 = checksum(&manifest.history)?;
    fs::write(file, serde_json::to_vec(&manifest)?)?;
    assert!(load(&path).is_err());
    Ok(())
}

#[test]
fn independent_histories_and_guarded_reversal() -> Result<()> {
    let temp = Scratch::new()?;
    let root = temp.root();
    let mut first = update("qc", 1)?;
    first.sections.get_mut("models").unwrap()["models"][0]["name"] = "Synthetic drive".into();
    let second = update("qc", 2)?;
    let h90 = update("h90", 1)?;
    put(&root, &first)?;
    put(&root, &h90)?;
    put(&root, &second)?;
    let state = history(&root)?;
    assert_eq!(state["profiles"].as_array().unwrap().len(), 2);
    assert_eq!(
        state["history"]["qc"]["events"].as_array().unwrap().len(),
        2
    );
    assert!(put(&root, &first).is_err());
    assert!(rollback(&root, "qc", &first.sha256()).is_err());
    assert_eq!(history(&root)?, state);
    let back = rollback(&root, "qc", &second.sha256())?;
    assert_eq!(back["sha256"], first.sha256());
    assert_eq!(back["status"], "rolled_back");
    let active = load(&root)?;
    assert!(active.contains(&h90) && active.contains(&first));
    rollback(&root, "qc", &first.sha256())?;
    assert_eq!(load(&root)?, [h90]);
    assert!(put(&root, &update("qc", 1)?).is_err());
    assert_eq!(put(&root, &first)?["status"], "installed");
    Ok(())
}

#[test]
fn interrupted_updates_never_replace_a_valid_selection_or_unknown_file() -> Result<()> {
    let temp = Scratch::new()?;
    let root = temp.root();
    fs::create_dir(&root)?;
    let other = root.join("unrelated");
    fs::write(&other, b"keep")?;
    let initial = update("qc", 1)?;
    assert!(put(&root, &initial).is_err());
    assert_eq!(fs::read(&other)?, b"keep");
    fs::remove_file(other)?;
    put(&root, &initial)?;
    let next = update("qc", 2)?;
    let guard = Access::open(&root, false, true)?;
    assert!(put(&root, &next).is_err());
    assert!(rollback(&root, "qc", &initial.sha256()).is_err());
    drop(guard);
    let collision = root.join(format!("{}.json", next.sha256()));
    fs::write(&collision, b"unrelated")?;
    assert!(put(&root, &next).is_err());
    assert_eq!(fs::read(&collision)?, b"unrelated");
    fs::write(root.join(".pending-other"), b"unfinished")?;
    assert_eq!(load(&root)?, [initial]);
    Ok(())
}

#[test]
fn damaged_selection_or_archived_content_never_falls_back() -> Result<()> {
    let temp = Scratch::new()?;
    let root = temp.root();
    let first = update("qc", 1)?;
    let current = update("qc", 2)?;
    put(&root, &first)?;
    put(&root, &current)?;
    let selection = root.join("selection.json");
    let original = fs::read(&selection)?;
    for pin in [&first, &current] {
        let path = root.join(format!("{}.json", pin.sha256()));
        fs::write(&path, b"{}")?;
        assert!(load(&root).is_err());
        assert!(rollback(&root, "qc", &current.sha256()).is_err());
        assert_eq!(fs::read(&selection)?, original);
        fs::write(&path, serde_json::to_vec(pin)?)?;
    }
    let mut state: Value = strict_json(&original)?;
    state["history"]["qc"]["events"]
        .as_array_mut()
        .unwrap()
        .pop();
    fs::write(&selection, serde_json::to_vec(&state)?)?;
    assert!(load(&root).is_err());
    assert!(put(&root, &update("qc", 3)?).is_err());
    fs::remove_file(&selection)?;
    assert!(load(&root).is_err());
    assert!(put(&root, &current).is_err());
    Ok(())
}

#[test]
fn rejects_parent_traversal_and_linked_paths() -> Result<()> {
    let temp = Scratch::new()?;
    let root = temp.root();
    let p = update("qc", 1)?;
    let mut traversal = temp.0.as_os_str().to_owned();
    let sep = std::path::MAIN_SEPARATOR;
    traversal.push(format!("{sep}sub{sep}..{sep}store"));
    assert!(put(Path::new(&traversal), &p).is_err());
    assert!(!root.exists());
    put(&root, &p)?;
    let alias = temp.0.join("linked");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&root, &alias)?;
    #[cfg(windows)]
    if let Err(e) = std::os::windows::fs::symlink_dir(&root, &alias) {
        if e.raw_os_error() == Some(1314) {
            return Ok(());
        }
        return Err(e.into());
    }
    assert!(load(&alias).is_err());
    assert!(put(&alias.join("child"), &p).is_err());
    assert!(!root.join("child").exists());
    Ok(())
}
