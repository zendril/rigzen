use super::*;

/// Offline reconstruction only. Even a portable sound needs a compatible
/// destination, explicit authorization and fresh verification before a save.
/// The most restrictive requirement wins. All others remain visible.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Portable,
    RequiresReference,
    RequiresAssets,
    RequiresSession,
    Partial,
    Unsupported,
}

#[derive(Debug, Serialize)]
pub struct Requirement {
    pub status: Status,
    /// JSON Pointer into the relevant definition. Empty means the whole sound.
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Serialize)]
pub struct Reconstruction {
    pub status: Status,
    pub requirements: Vec<Requirement>,
    /// Digests of independently built, offline files, never device readbacks.
    pub native_sha256: BTreeMap<String, String>,
    pub deployment_blockers: Vec<String>,
    pub hardware_ready: bool,
    pub device_write_allowed: bool,
}

impl Reconstruction {
    /// A rejected input gets an assessment, never a revision or a writable plan.
    pub fn assess(bytes: &[u8], inputs: Inputs<'_>) -> Self {
        match crate::check_size(bytes).and_then(|()| adapters::read(bytes, inputs)) {
            Ok(parts) => parts.reconstruction,
            Err(error) => {
                let mut result = Self::empty();
                if let Some(missing) = error.downcast_ref::<MissingReference>() {
                    result.require(Status::RequiresReference, missing.0, missing.1);
                } else {
                    result.require(Status::Unsupported, "", format!("{error:#}"));
                }
                result
            }
        }
    }

    /// A checked deployment binding or collection supplies exactly the load PC.
    /// No other reference or missing asset is resolved by placement.
    pub(super) fn remaining(&self, paired: bool) -> Vec<&Requirement> {
        self.requirements
            .iter()
            .filter(|r| {
                !(paired && r.path == "/qc/midi/on_load" && r.status == Status::RequiresReference)
            })
            .collect()
    }

    pub(crate) fn empty() -> Self {
        Self {
            status: Status::Portable,
            requirements: Vec::new(),
            native_sha256: BTreeMap::new(),
            deployment_blockers: Vec::new(),
            hardware_ready: false,
            device_write_allowed: false,
        }
    }

    pub(crate) fn require(
        &mut self,
        status: Status,
        path: impl Into<String>,
        reason: impl Into<String>,
    ) {
        self.status = self.status.max(status);
        self.requirements.push(Requirement {
            status,
            path: path.into(),
            reason: reason.into(),
        });
    }
}

/// Only explicit references can defer validation. A failed supplied catalog,
/// source guard or library pin must propagate its original validation error.
#[derive(Debug)]
pub(super) struct MissingReference(pub &'static str, pub &'static str);

impl std::fmt::Display for MissingReference {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.1)
    }
}

impl std::error::Error for MissingReference {}
