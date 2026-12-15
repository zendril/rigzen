//! Compare two offline input projections, keeping byte equality separate.
use crate::{MAX_INPUT_BYTES, Rig};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::Value;
use std::io::{self, Write};

const MAX_CHANGES: usize = 4096;
const MAX_PATH: usize = 4096;

#[derive(Serialize)]
pub struct Report {
    pub kind: &'static str,
    pub before_sha256: String,
    pub after_sha256: String,
    pub inputs_equal: bool,
    pub projection_equal: bool,
    pub changes: Vec<Change>,
    pub caveats: [&'static str; 2],
}

#[derive(Serialize)]
pub struct Change {
    /// RFC 6901 pointer into the inspection report.
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scene: Option<char>,
    // An absent field is omitted. A present JSON null stays explicit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<Value>,
}

// Count compact JSON without allocating another serialized copy. Include paths in
// the limit, since a long key could be repeated for thousands of changed leaves.
struct Budget(usize);
impl Write for Budget {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 = self
            .0
            .checked_sub(bytes.len())
            .ok_or_else(|| io::Error::other("diff size limit exceeded"))?;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn input(rig: &Rig) -> Result<(&'static str, &str)> {
    ensure!(
        rig.input_sha256.len() == 1,
        "diff requires one export per side"
    );
    let (&kind, digest) = rig
        .input_sha256
        .first_key_value()
        .context("missing input digest")?;
    Ok((kind, digest))
}

fn project(rig: &Rig, kind: &str) -> Result<Value> {
    serde_json::to_writer(Budget(2 * MAX_INPUT_BYTES), rig)
        .context("oversized inspection report")?;
    let mut root = serde_json::to_value(rig)?;
    let mut data = root.get_mut(kind).context("missing snapshot")?.take();
    let obj = data.as_object_mut().context("missing input projection")?;
    if kind == "qc" {
        // Derived labels and display conversions would count a raw edit twice.
        obj.remove("model_names");
        obj.remove("parameters");
    }
    Ok(data)
}

/// Compare only exported observations of the same kind. Diffs are diagnostic,
/// not reversible patches. Positional tables retain the order from inspection.
pub fn compare(before: &Rig, after: &Rig) -> Result<Report> {
    let (kind, a) = input(before)?;
    let (other, b) = input(after)?;
    ensure!(
        kind == other,
        "diff requires the same export type on both sides"
    );
    let mut diff = Diff {
        changes: Vec::new(),
        budget: Budget(MAX_INPUT_BYTES),
    };
    let left = project(before, kind)?;
    let right = project(after, kind)?;
    diff.walk(&format!("/{kind}"), None, Some(&left), Some(&right))?;
    diff.changes.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    Ok(Report {
        kind,
        before_sha256: a.into(),
        after_sha256: b.into(),
        inputs_equal: a == b,
        projection_equal: diff.changes.is_empty(),
        changes: diff.changes,
        caveats: [
            "Unmodeled bytes and formatting may differ even when the projected settings match.",
            "Offline exports can contain working edits. This comparison cannot establish saved or live device state.",
        ],
    })
}

struct Diff {
    changes: Vec<Change>,
    budget: Budget,
}

impl Diff {
    fn walk(
        &mut self,
        path: &str,
        scene: Option<char>,
        before: Option<&Value>,
        after: Option<&Value>,
    ) -> Result<()> {
        ensure!(path.len() <= MAX_PATH, "diff path too long");
        if before == after {
            return Ok(());
        }
        match (before, after) {
            (Some(Value::Object(left)), Some(Value::Object(right))) => {
                for key in left
                    .keys()
                    .chain(right.keys().filter(|key| !left.contains_key(*key)))
                {
                    let token = key.replace('~', "~0").replace('/', "~1");
                    let label = if path == "/qc/scenes" {
                        key.chars().next()
                    } else {
                        scene
                    };
                    self.walk(
                        &format!("{path}/{token}"),
                        label,
                        left.get(key),
                        right.get(key),
                    )?;
                }
            }
            (Some(Value::Array(left)), Some(Value::Array(right)))
                if !path.starts_with("/qc/static_controls/") =>
            {
                for i in 0..left.len().max(right.len()) {
                    let label = if path.starts_with("/qc/scene_controls/") {
                        Some(char::from(b'A' + u8::try_from(i)?))
                    } else {
                        scene
                    };
                    self.walk(&format!("{path}/{i}"), label, left.get(i), right.get(i))?;
                }
            }
            _ => {
                ensure!(
                    self.changes.len() < MAX_CHANGES,
                    "more than {MAX_CHANGES} changes"
                );
                let change = Change {
                    path: path.to_string(),
                    scene,
                    before: before.cloned(),
                    after: after.cloned(),
                };
                serde_json::to_writer(&mut self.budget, &change)?;
                self.changes.push(change);
            }
        }
        Ok(())
    }
}
