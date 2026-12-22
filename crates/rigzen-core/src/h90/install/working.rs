//! Check two H90 archives for a retained working edit. A stable reply is
//! evidence of equal bytes, never proof of freshness, cause or device state.
use super::Playlist;
use crate::{
    digest,
    h90::{
        comparison::{self, Comparison},
        parse_native,
        sysex::{self, wire},
    },
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub struct WorkingObservation {
    inventory: Playlist,
    slot: u8,
    working_body: String,
    working_data: Vec<u8>,
    list_body: String,
    against_saved: Comparison,
    working: sysex::Working,
}

#[path = "active_save.rs"]
mod active_save;
pub use active_save::{ActiveSave, ActiveSaveWrite};
#[path = "adjust.rs"]
mod adjust;
pub use adjust::ToneUpdate;
#[path = "declarations.rs"]
mod declarations;
#[path = "parameter.rs"]
mod parameter;
pub use parameter::{ParameterTrial, ParameterWrite};
#[path = "live_session.rs"]
mod live_session;
#[path = "live_targets.rs"]
mod live_targets;
pub use live_session::{LiveChange, LiveRequest, LiveRevision, LiveSaved, LiveSession, LiveTone};
pub(in crate::h90) use live_targets::domains::numeric_domain;

fn working_bodies(bytes: &[u8]) -> Result<(String, Vec<u8>)> {
    let mut budget = crate::MAX_INPUT_BYTES;
    let mut frames = bytes.split_inclusive(|b| *b == 0xf7);
    let mut body = |kind| {
        let (actual, data) =
            wire::decode(frames.next().context("missing H90 frame")?, &mut budget)?;
        ensure!(actual == kind, "unexpected H90 reply in working comparison");
        Ok::<_, anyhow::Error>(data)
    };
    let list_body = digest(&body(0x28)?);
    let working_data = body(0x15)?;
    ensure!(frames.next().is_none(), "extra H90 reply");
    Ok((list_body, working_data))
}

impl WorkingObservation {
    pub(super) fn matches_clean(&self, playlist: &Playlist, slot: u8) -> Result<bool> {
        Ok(self.slot == slot
            && self.working.edit_marker.is_none()
            && self.inventory.fingerprint()? == playlist.fingerprint()?)
    }

    /// A validated capture contains a playlist and working reply in order.
    /// Compare the decompressed wire bodies, including any undecoded fields.
    pub fn from_capture(manifest: String, files: &BTreeMap<String, Vec<u8>>) -> Result<Self> {
        let inventory = Playlist::from_capture(manifest, files)?;
        let slot = inventory.working.context("missing H90 working slot")?;
        let saved = parse_native(&inventory.entries[&slot].raw)?;
        let bytes = &files["snapshot.syx"];
        let snapshot = sysex::inspect(bytes)?;
        let against_saved = comparison::from_inputs(Some(&saved), Some(&snapshot))
            .context("missing H90 comparison")?;
        let (list_body, working_data) = working_bodies(bytes)?;
        let working_body = digest(&working_data);
        Ok(Self {
            inventory,
            slot,
            working_body,
            working_data,
            list_body,
            against_saved,
            working: snapshot.working.context("missing H90 working model")?,
        })
    }

    fn marked_control_delta(&self) -> bool {
        self.inventory.edit_marker == Some(1)
            && matches!(&self.against_saved,Comparison::Controls{differences,unresolved,performance,..}
                if !differences.is_empty() && unresolved.is_empty() && performance.supported_fields_match)
    }

    pub fn compare(&self, after: &Self, require_edit: bool) -> Result<Value> {
        let a = &self.inventory;
        let b = &after.inventory;
        ensure!(
            a.profile == b.profile,
            "different or unmatched H90 target profiles"
        );
        ensure!(
            a.list == b.list && a.name == b.name,
            "different H90 playlists"
        );
        ensure!(
            self.slot == after.slot
                && a.entries[&self.slot].ids.program == b.entries[&self.slot].ids.program,
            "H90 working selection changed"
        );
        let changed: Vec<_> = a
            .entries
            .iter()
            .filter_map(|(slot, entry)| (b.entries.get(slot) != Some(entry)).then_some(*slot))
            .collect();
        let list_equal = self.list_body == after.list_body;
        let working_equal = self.working_body == after.working_body;
        let same = changed.is_empty() && list_equal && working_equal;
        let marked = same && self.marked_control_delta() && after.marked_control_delta();
        ensure!(
            !require_edit || marked,
            "need unchanged H90 replies, 99 unchanged saves, marker 1 and a distinct supported working control. Inspect without --require-edit for details"
        );
        let status = match (same, marked, a.edit_marker) {
            (false, _, _) => "observations_differ",
            (true, true, _) => "same_marked_control_difference",
            (true, false, Some(1)) => "same_marker_without_resolved_control_edit",
            (true, false, Some(_)) => "same_unrecognized_marker",
            _ => "same_replies_without_marker",
        };
        let mut report = json!({"format":"rigzen.h90-working-check","version":1,"offline_only":true,
            "slot":self.slot,"status":status,"before":{"edit_marker":a.edit_marker,"against_saved":self.against_saved},
            "after":{"edit_marker":b.edit_marker,"against_saved":after.against_saved},
            "manifest_bytes_equal":a.manifest==b.manifest,"target_profile_checked":a.profile.is_some(),
            "playlist_payload_unchanged":list_equal,"working_payload_unchanged":working_equal,
            "working_frame_unchanged":a.working_sha256==b.working_sha256,
            "saved_files_compared":a.entries.len(),"changed_saved_positions":changed,
            "observations_match":same,"repeated_marked_control_difference":marked,
            "independent_reads_proven":false,"user_edit_proven":false,"physical_preservation_proven":false,
            "clean_state_proven":false,"device_write_allowed":false});
        report["comparison_id"] = digest(&serde_json::to_vec(&(
            "rigzen.h90-working-check.v1",
            &a.manifest,
            &b.manifest,
            &report,
        ))?)
        .into();
        Ok(report)
    }
}

#[cfg(test)]
impl WorkingObservation {
    pub(super) fn test_capture(p: &Playlist, syx: Vec<u8>) -> Result<(Self, Playlist)> {
        let mut observed = tests::from_snapshot(p.clone(), syx)?;
        observed.inventory = observed
            .inventory
            .with_profile(p.profile.clone().context("missing synthetic target")?)?;
        let inventory = observed.inventory.clone();
        Ok((observed, inventory))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::h90::{builder, install::guarded_target};
    use serde_json::json;

    pub(super) fn sample(marker: Option<u8>, mix: Option<f32>) -> Result<WorkingObservation> {
        model(guarded_target()?, marker, mix)
    }
    pub(super) fn mix_sample(marker: Option<u8>, mix: Option<f32>) -> Result<WorkingObservation> {
        let p = super::super::device::tests::guarded_mix(Some(14.))?;
        let mut o = model(p.clone(), marker, mix)?;
        o.inventory = o.inventory.with_profile(p.profile.unwrap())?;
        Ok(o)
    }
    pub(super) fn model(
        p: Playlist,
        marker: Option<u8>,
        mix: Option<f32>,
    ) -> Result<WorkingObservation> {
        let syx = builder::working_example(
            &p.list,
            p.entries.values().map(|e| (&e.ids, e.name.as_str())),
            &p.entries[&99].raw,
            marker,
            mix,
        )?;
        from_snapshot(p, syx)
    }

    pub(super) fn observation(
        p: &Playlist,
        marker: Option<u8>,
        values: &[([u32; 3], f32)],
    ) -> Result<(WorkingObservation, Vec<u8>)> {
        let raw = builder::working_values(
            &p.list,
            p.entries.values().map(|e| (&e.ids, e.name.as_str())),
            &p.entries[&99].raw,
            marker,
            values,
        )?;
        let mut obs = from_snapshot(p.clone(), raw.clone())?;
        obs.inventory = obs.inventory.with_profile(p.profile.clone().unwrap())?;
        Ok((obs, raw))
    }
    pub(super) fn from_snapshot(p: Playlist, syx: Vec<u8>) -> Result<WorkingObservation> {
        let report =
            json!({"source":"live_working_program","sysex":sysex::inspect(&syx)?,"saved_files":99});
        let mut files = p
            .entries
            .iter()
            .map(|(slot, e)| (format!("{slot:02}.pgm90"), e.raw.to_vec()))
            .collect::<BTreeMap<_, _>>();
        files.insert("report.json".into(), serde_json::to_vec(&report)?);
        let manifest = digest(&syx);
        files.insert("snapshot.syx".into(), syx);
        WorkingObservation::from_capture(manifest, &files)
    }

    #[test]
    fn working_edit_needs_a_real_control_difference_and_all_ninety_nine_saves() -> Result<()> {
        let initial = sample(Some(1), Some(83.25))?;
        let mut other = sample(Some(1), Some(83.25))?;
        let r = initial.compare(&other, true)?;
        assert_eq!(r["repeated_marked_control_difference"], true);
        assert_eq!(
            r["before"]["against_saved"]["differences"][0]["key"],
            "mmix"
        );
        assert_eq!(
            r["after"]["against_saved"]["differences"][0]["working"],
            83.25
        );
        assert_eq!(r["independent_reads_proven"], false);
        assert_eq!(r["physical_preservation_proven"], false);
        assert!(!r.to_string().contains(&initial.inventory.list));
        other
            .inventory
            .entries
            .insert(9, other.inventory.entries[&99].clone());
        assert!(initial.compare(&other, true).is_err());
        assert_eq!(
            initial.compare(&other, false)?["changed_saved_positions"],
            json!([9])
        );
        other.inventory.list = "different".into();
        assert!(initial.compare(&other, false).is_err());
        let changed = sample(Some(1), Some(83.2501))?;
        assert!(initial.compare(&changed, true).is_err());
        assert_eq!(
            initial.compare(&changed, false)?["working_payload_unchanged"],
            false
        );
        for (marker, value) in [(Some(1), None), (Some(0), Some(83.25)), (None, Some(83.25))] {
            let unsupported = sample(marker, value)?;
            assert!(unsupported.compare(&unsupported, true).is_err());
            assert_eq!(
                unsupported.compare(&unsupported, false)?["observations_match"],
                true
            );
            assert!(initial.compare(&unsupported, true).is_err());
        }
        Ok(())
    }
}
