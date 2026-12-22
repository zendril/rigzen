//! Local, explicitly selected profile distribution. The caller supplies an
//! independently reviewed digest. A checksum inside a file never approves it.
use anyhow::{Context, Result, ensure};
use rigzen_core::{
    device_profile::{DeviceProfile, embedded, parse, strict_json},
    digest,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

mod files;
use files::Access;
#[cfg(test)]
mod tests;

const FORMAT: &str = "rigzen.profile-store";
type Tracks = BTreeMap<String, Track>;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    format: String,
    version: u8,
    history: Tracks,
    sha256: String,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Pin {
    revision: u32,
    sha256: String,
}

impl Pin {
    fn of(profile: &DeviceProfile) -> Self {
        Self {
            revision: profile.revision,
            sha256: profile.sha256(),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Install,
    Rollback,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Event {
    action: Action,
    // Install selects this exact revision. Rollback removes it from the
    // active stack. The immutable object remains available for inspection.
    profile: Pin,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Track {
    embedded: Pin,
    events: Vec<Event>,
}

impl Track {
    // Derive the selection from validated transitions. A missing file can
    // never act like a rollback, and one revision cannot change its content.
    fn selected(&self) -> Result<Option<&Pin>> {
        let mut active = Vec::new();
        let mut revisions = BTreeMap::new();
        for event in &self.events {
            let pin = &event.profile;
            match event.action {
                Action::Install => {
                    let previous = active.last().copied().unwrap_or(&self.embedded);
                    ensure!(
                        pin.revision > previous.revision
                            || (active.is_empty() && pin == &self.embedded),
                        "profile update must increase the revision"
                    );
                    ensure!(
                        revisions
                            .insert(pin.revision, pin)
                            .is_none_or(|old| old == pin),
                        "profile content changed at the same revision"
                    );
                    active.push(pin);
                }
                Action::Rollback => ensure!(
                    active.pop() == Some(pin),
                    "invalid profile rollback history"
                ),
            }
        }
        Ok(active.last().copied())
    }

    fn report(&self, device: &str) -> Result<Value> {
        let selected = self.selected()?;
        let pin = selected.unwrap_or(&self.embedded);
        Ok(
            json!({"device":device,"sha256":pin.sha256,"revision":pin.revision,
            "source":if selected.is_some() {"installed"} else {"embedded"}}),
        )
    }
}

fn checksum(history: &Tracks) -> Result<String> {
    Ok(digest(&serde_json::to_vec(&(FORMAT, 1, history))?))
}

fn commit(access: &Access, history: Tracks) -> Result<()> {
    let state = Selection {
        format: FORMAT.into(),
        version: 1,
        sha256: checksum(&history)?,
        history,
    };
    access.commit(&serde_json::to_vec(&state)?)
}

fn stored(access: &Access, device: &str, pin: &Pin) -> Result<DeviceProfile> {
    let bytes = access.read_object(&pin.sha256)?;
    let profile = parse(&bytes)?;
    ensure!(
        profile.device == device && Pin::of(&profile) == *pin,
        "stored profile does not match selection"
    );
    profile.require_current()?;
    Ok(profile)
}

struct Store {
    access: Access,
    tracks: Tracks,
    profiles: Vec<DeviceProfile>,
}

impl Store {
    fn open(root: &Path, create: bool, write: bool) -> Result<Self> {
        let access = Access::open(root, create, write)?;
        let mut profiles = Vec::new();
        let tracks = if let Some(bytes) = &access.prior {
            let state: Selection = serde_json::from_value(strict_json(bytes)?)?;
            ensure!(
                state.format == FORMAT
                    && state.version == 1
                    && !state.history.is_empty()
                    && state.sha256 == checksum(&state.history)?
                    && serde_json::to_vec(&state)? == *bytes,
                "invalid profile selection or history checksum"
            );
            for (device, track) in &state.history {
                ensure!(
                    !track.events.is_empty() && Pin::of(&embedded(device)?) == track.embedded,
                    "missing history or different embedded profile for {device}"
                );
                let selected = track.selected()?;
                let mut seen = std::collections::BTreeSet::new();
                for event in &track.events {
                    let pin = &event.profile;
                    if !seen.insert((&pin.sha256, pin.revision)) {
                        continue;
                    }
                    if Some(pin) == selected {
                        profiles.push(stored(&access, device, pin)?);
                    } else {
                        // Check archived bytes without permanently interning every
                        // historical model table. Revalidate fully before rollback.
                        let raw = access.read_object(&pin.sha256)?;
                        let doc = strict_json(&raw)?;
                        ensure!(
                            doc["device"] == *device && doc["revision"] == pin.revision,
                            "stored profile does not match history"
                        );
                    }
                }
            }
            state.history
        } else {
            Tracks::new()
        };
        Ok(Self {
            access,
            tracks,
            profiles,
        })
    }
}

pub(super) fn load(root: &Path) -> Result<Vec<DeviceProfile>> {
    Ok(Store::open(root, false, false)?.profiles)
}

pub(super) fn history(root: &Path) -> Result<Value> {
    let store = Store::open(root, false, false)?;
    let profiles = store
        .tracks
        .iter()
        .map(|(device, track)| track.report(device))
        .collect::<Result<Vec<_>>>()?;
    Ok(
        json!({"format":FORMAT,"version":1,"profiles":profiles,"history":store.tracks,
        "sha256":checksum(&store.tracks)?,"device_writes":0}),
    )
}

pub(super) fn install(root: &Path, bytes: &[u8], expected_sha256: &str) -> Result<Value> {
    let profile = parse(bytes)?;
    profile.require_current()?;
    let pin = Pin::of(&profile);
    ensure!(
        pin.sha256 == expected_sha256,
        "profile does not match the independently approved SHA-256"
    );
    let device = &profile.device;
    let baseline = Pin::of(&embedded(device)?);
    ensure!(
        pin == baseline || pin.revision > baseline.revision,
        "use the exact embedded profile or a newer revision"
    );
    let mut store = Store::open(root, true, true)?;
    let track = store.tracks.entry(device.clone()).or_insert_with(|| Track {
        embedded: baseline,
        events: Vec::new(),
    });
    let current = track.selected()?;
    let unchanged = current == Some(&pin);
    let previous = current.unwrap_or(&track.embedded).sha256.clone();
    if !unchanged {
        track.events.push(Event {
            action: Action::Install,
            profile: pin.clone(),
        });
    }
    let mut report = track.report(device)?;
    report["status"] = json!(if unchanged { "unchanged" } else { "installed" });
    report["previous_sha256"] = previous.into();
    report["device_writes"] = 0.into();
    if !unchanged {
        store
            .access
            .add_object(&pin.sha256, &serde_json::to_vec(&profile)?)?;
        stored(&store.access, device, &pin)?;
        commit(&store.access, store.tracks)?;
    }
    Ok(report)
}

pub(super) fn rollback(root: &Path, device: &str, expected_current_sha256: &str) -> Result<Value> {
    let mut store = Store::open(root, false, true)?;
    let track = store
        .tracks
        .get_mut(device)
        .context("no installed profile for device")?;
    let pin = track
        .selected()?
        .context("already using embedded profile")?
        .clone();
    ensure!(
        pin.sha256 == expected_current_sha256,
        "current profile differs from rollback approval"
    );
    track.events.push(Event {
        action: Action::Rollback,
        profile: pin,
    });
    if let Some(restored) = track.selected()? {
        stored(&store.access, device, restored)?;
    }
    let mut report = track.report(device)?;
    report["status"] = "rolled_back".into();
    report["previous_sha256"] = expected_current_sha256.into();
    report["device_writes"] = 0.into();
    commit(&store.access, store.tracks)?;
    Ok(report)
}
