//! Report evidence gaps without assigning an outcome to a missing reply.
use super::*;
use std::io::ErrorKind;

pub(super) fn exists(root: &Path, relative: &str, folder: bool) -> Result<bool> {
    let mut here = root.to_owned();
    let mut parts = relative.split('/').peekable();
    while let Some(part) = parts.next() {
        here.push(part);
        let meta = match here.symlink_metadata() {
            Ok(m) => m,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e.into()),
        };
        ensure!(
            if parts.peek().is_some() || folder {
                meta.is_dir()
            } else {
                meta.is_file()
            },
            "unexpected evidence type in {relative}"
        );
    }
    Ok(true)
}

fn journal(root: &Path, relative: &str) -> Result<Value> {
    let intent = exists(root, &format!("{relative}/intent.json"), false)?;
    let record = exists(root, &format!("{relative}/result.json"), false)?;
    let after = if exists(root, &format!("{relative}/after/manifest.json"), false)? {
        if archive::checked(&root.join(relative).join("after")).is_ok() {
            "hashes_checked"
        } else {
            "invalid_archive"
        }
    } else {
        "missing"
    };
    Ok(
        json!({"path":relative,"intent_recorded":intent,"after":after,"result_recorded":record,
        "outcome_unresolved":intent && after!="hashes_checked"}),
    )
}

impl Session<'_> {
    pub(super) fn status(&self) -> Result<Value> {
        let root = self.root;
        let mut items = Vec::new();
        for slot in self.request.slots {
            items.push(journal(root, &format!("{PAIR}/slot-{slot:02}"))?);
        }
        for slot in self.request.slots {
            items.push(journal(root, self.request.role(slot)?)?);
        }
        items.push(journal(root, "qc-install/switch")?);
        for phase in ["build-routing", "build-models", "build-settings", "on-load"] {
            let name = format!("{QC}/{phase}");
            if !exists(root, &name, true)? {
                continue;
            }
            let mut steps = Vec::new();
            for entry in std::fs::read_dir(root.join(&name))? {
                let entry = entry?;
                let child = entry.file_name();
                let Some(index) = child.to_str().and_then(|s| s.strip_prefix("step-")) else {
                    continue;
                };
                let number = index
                    .parse::<usize>()
                    .context("unexpected QC journal step")?;
                ensure!(
                    index == format!("{number:03}") && entry.file_type()?.is_dir(),
                    "unexpected QC step path"
                );
                steps.push(number);
                ensure!(steps.len() <= 4096, "too many QC steps");
            }
            steps.sort_unstable();
            for number in steps {
                items.push(journal(root, &format!("{name}/step-{number:03}"))?);
            }
        }
        for action in ["create", "away", "return"] {
            items.push(journal(root, &format!("{QC}/finish/{action}"))?);
        }
        let outstanding = items
            .iter()
            .filter(|s| s["outcome_unresolved"] == true)
            .map(|s| &s["path"])
            .collect::<Vec<_>>();
        Ok(
            json!({"format":"rigzen.rig-journals","version":1,"rig_id":self.plan.review()["rig_id"],
            "attempt_record_present":exists(root,ATTEMPT,false)?,"final_record_present":exists(root,"result.json",false)?,
            "entries":items,"intents_without_checked_archive":outstanding,
            "semantics_verified":false,"completion_verified":false,"device_write_allowed":false,
            "retry_allowed":false,"resume_allowed":false,"offline_only":true}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_result_file_does_not_fill_a_gap_in_post_intent_readback() -> Result<()> {
        let root = std::env::temp_dir().join(format!(
            "rigzen-incomplete-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        std::fs::create_dir(&root)?;
        let dir = root.join("step");
        std::fs::create_dir(&dir)?;
        let absent = journal(&root, "step")?;
        assert_eq!(absent["intent_recorded"], false);
        for name in ["intent.json", "result.json"] {
            crate::write_new(&dir.join(name), b"{}")?;
        }
        let missing = journal(&root, "step")?;
        assert_eq!(missing["outcome_unresolved"], true);
        assert_eq!(missing["after"], "missing");
        std::fs::create_dir(dir.join("after"))?;
        let bad = dir.join("after/manifest.json");
        crate::write_new(&bad, b"{}")?;
        let invalid = journal(&root, "step")?;
        assert_eq!(invalid["after"], "invalid_archive");
        assert_eq!(invalid["outcome_unresolved"], true);
        for file in [bad, dir.join("intent.json"), dir.join("result.json")] {
            std::fs::remove_file(file)?;
        }
        for folder in [dir.join("after"), dir, root] {
            std::fs::remove_dir(folder)?;
        }
        Ok(())
    }
}
