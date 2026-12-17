//! Reconcile one final scene bypass intent with two later observations.
//! Never retry an uncertain operation or infer any missing earlier step.
use super::*;
use crate::qc::edit;
use prost::encoding::{WireType, encode_key, encode_varint};

// Make the sole permitted byte change locally. Preserve even opaque fields
// and non-positional metadata. Require canonical framing along this path.
fn toggle(data: &[u8], path: &[(u32, usize)], value: bool) -> Result<Vec<u8>> {
    let Some((&(tag, index), tail)) = path.split_first() else {
        ensure!(
            data == if value { &[][..] } else { &[8u8, 1][..] },
            "unexpected starting QC bypass flag"
        );
        return Ok(if value { vec![8, 1] } else { vec![] });
    };
    let fields = edit::fields(data, 0..data.len())?;
    let (n, field) = fields
        .iter()
        .enumerate()
        .filter(|(_, f)| f.tag == tag)
        .nth(index)
        .context("missing QC bypass location")?;
    let start = if n == 0 { 0 } else { fields[n - 1].body.end };
    let frame = |size: usize| {
        let mut bytes = Vec::new();
        encode_key(tag, WireType::LengthDelimited, &mut bytes);
        encode_varint(size as u64, &mut bytes);
        bytes
    };
    ensure!(
        frame(field.body.len()) == data[start..field.body.start],
        "noncanonical QC bypass framing"
    );
    let next = toggle(&data[field.body.clone()], tail, value)?;
    let mut updated = data[..start].to_vec();
    updated.extend(frame(next.len()));
    updated.extend(next);
    updated.extend(&data[field.body.end..]);
    Ok(updated)
}

impl WorkingPlan {
    /// `attempted` includes the final intent, whose original paired reads
    /// did not complete. Neither supplied archive substitutes for a
    /// missing prefix observation or authorizes sending that request again.
    pub fn continue_bypass(
        self,
        record: &[u8],
        attempted: usize,
        read: impl FnMut(usize) -> Result<VacantGrid>,
        after: VacantGrid,
        check: VacantGrid,
    ) -> Result<Self> {
        ensure!(
            self.review["phase"] == "settings"
                && attempted > 0
                && attempted < self.steps.len()
                && self.review.get("bypass_continuation").is_none(),
            "expected one interrupted QC settings phase with work remaining"
        );
        let Action::Setting {
            change:
                Operation::Bypass {
                    at: Address::Cell { row, column },
                    scene: Some('A'),
                    bypassed,
                    ..
                },
        } = &self.steps[attempted - 1]
        else {
            anyhow::bail!("expected one final Scene A bypass intent")
        };
        let path = [(18, *row as usize), (1, *column as usize), (1, 0)];
        let value = *bypassed;
        let suffix = serde_json::to_value(&self.steps[attempted..])?;
        let run = self.checked_steps(record, attempted - 1, read)?;
        let previous = run.current();
        let evidence = &run.plan.evidence;
        evidence.baseline.check_vacant(&after, evidence.position)?;
        ensure!(
            after.observed_us() > previous.observed_us()
                && previous.scene() == 'A'
                && after.scene() == 'A'
                && after.dirty()
                && after.working_title()?.is_empty()
                && previous.target_data().0 == after.target_data().0,
            "expected a later observation of the same unsaved QC trial on scene A"
        );
        let expected = toggle(previous.working_grid(), &path, value)?;
        ensure!(
            after.matches_trial_bytes(&expected),
            "QC working data differs beyond the single requested scene bypass"
        );
        run.plan.steps[attempted - 1].compare(
            previous.working_grid(),
            after.working_grid(),
            &evidence.source,
        )?;
        let details = json!({"original_build_id":run.plan.review["build_id"],
            "last_journal_observation_sha256":fingerprint(previous)?,
            "confirmed_observation_sha256":fingerprint(&after)?,
            "independent_observation_sha256":fingerprint(&check)?,
            "last_intent":run.plan.steps[attempted-1],"verified_in_journal":attempted-1,
            "verified_after_interruption":1,"next_original_step":attempted+1,
            "retry_permitted":false,"delivery_proven":false});
        let mut evidence = run.plan.evidence;
        evidence.current = after;
        evidence.confirm_same(&check)?;
        evidence.current = check;
        let mut next = Self::preview(evidence)?;
        ensure!(
            next.review["phase"] == "settings" && next.review["changes"] == suffix,
            "remaining QC settings differ from the unattempted suffix"
        );
        next.review["bypass_continuation"] = details;
        next.review
            .as_object_mut()
            .context("invalid QC settings review")?
            .remove("build_id");
        next.review["build_id"] = digest(&serde_json::to_vec(&next.review)?).into();
        Ok(next)
    }
}
