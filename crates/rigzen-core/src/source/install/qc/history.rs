//! Time-ordered archive review. A changed directory record narrows the
//! observation interval for that record only, never for an individual knob.
use super::{Context, Definition, Installer, Qc, Result, Value, compare, ensure, json};
use crate::digest;

impl Installer {
    pub fn qc_history(
        &self,
        position: u8,
        captures: impl IntoIterator<Item = Result<Qc>>,
    ) -> Result<Value> {
        let source = self.one_qc()?;
        let mut previous: Option<Qc> = None;
        let mut last_grid: Option<(u64, Definition)> = None;
        let mut active_preset = None;
        let mut snapshots = vec![];
        let mut intervals = vec![];
        let mut observed = vec![];
        let mut other = std::collections::BTreeSet::new();
        let mut last_selected = false;
        for (i, current) in captures.into_iter().enumerate() {
            ensure!(i < 128, "at most 128 QC history samples");
            let current = current.with_context(|| format!("QC history observation {}", i + 1))?;
            let (now, active, mut summary) = current.history_sample()?;
            let tracked = active == position;
            ensure!(
                i > 0 || tracked,
                "start with the tracked QC preset selected"
            );
            if let Some(old) = &previous {
                let (previous, _, _) = old.history_sample()?;
                ensure!(
                    previous.observed_us < now.observed_us
                        && previous.device == now.device
                        && previous.setlist == now.setlist,
                    "expected consecutive observations of the same QC and setlist in increasing time order"
                );
                let changed = previous
                    .records
                    .iter()
                    .zip(&now.records)
                    .enumerate()
                    .filter_map(|(idx, (a, b))| (a != b).then_some(idx))
                    .collect::<Vec<_>>();
                if !changed.is_empty() || previous.directory != now.directory {
                    let target = changed.contains(&usize::from(position));
                    other.extend(
                        changed
                            .iter()
                            .copied()
                            .filter(|p| *p != usize::from(position)),
                    );
                    intervals.push(json!({"after_us":previous.observed_us,"by_us":now.observed_us,
                        "gap_us":now.observed_us-previous.observed_us,"changed_positions":changed,
                        "tracked_record_changed":target,"directory_digest_changed":previous.directory!=now.directory}));
                }
            }
            if tracked {
                let (_, name, _) = current.clean_local_position()?;
                ensure!(
                    name == source.name
                        && active_preset.get_or_insert_with(|| now.preset.clone()) == &now.preset,
                    "changed QC preset identity, name or source"
                );
                let bytes = current.working_grid()?;
                let check = compare::qc_migration(source, bytes)?;
                let delta = last_grid
                    .as_ref()
                    .map(|(t, d)| -> Result<Value> {
                        let differences = compare::qc_migration(d, bytes)?;
                        Ok(json!({"after_us":t,"by_us":now.observed_us,"comparison":differences}))
                    })
                    .transpose()?;
                observed.push(json!({"observed_us":now.observed_us,"from_source":check,"since_previous_selection":delta}));
                last_grid = Some((now.observed_us, Definition::read(bytes)?));
            } else if let Some(key) = active_preset.as_ref() {
                ensure!(
                    key != &now.preset,
                    "QC tracked preset appeared at another position"
                );
            }
            summary["tracked_record_sha256"] = now.records[usize::from(position)].clone().into();
            snapshots.push(summary);
            last_selected = tracked;
            previous = Some(current);
        }
        ensure!(
            last_selected && observed.len() >= 2,
            "end on the tracked QC preset and provide at least two independent working observations"
        );
        let mut result = json!({"format":"rigzen.qc-history","version":1,"offline_only":true,
            "position":position,"source_sha256":self.fingerprint,
            "samples":snapshots,"working_observations":observed,"directory_change_intervals":intervals,
            "other_positions_with_observed_changes":other,"same_device_and_setlist_bindings":true,
            "session_firmware":crate::firmware::COROS,"firmware_update_proven":false,
            "record_change_proves_setting_change":false,"setting_change_time_proven":false,
            "cause_verified":false,"independent_saved_state_verified":false,"device_write_allowed":false});
        self.annotate(&mut result);
        result["history_id"] = digest(&serde_json::to_vec(&result)?).into();
        Ok(result)
    }
}
