//! Offline save coverage on one recalled example. No destination selection,
//! generated identities, edit permissions or synthetic working observations.
use super::*;
use crate::h90::tone::NativeLibrary;

#[path = "assignments.rs"]
mod assignments;

impl LiveSession {
    pub(super) fn writer(&self, library: &Library) -> Result<NativeLibrary> {
        let writer = NativeLibrary::new(library)?;
        // Reopen exactly the pinned, independently recalled source. Never
        // substitute a different example to make a proposed field editable.
        writer
            .compile(&serde_json::to_vec(&self.source)?, None)?
            .verify_saved_for(&self.current.inventory, self.current.slot)?;
        Ok(writer)
    }

    fn project(&self, writer: &NativeLibrary, settings: &[(&Target, f32)]) -> Result<()> {
        let source = self.draft_source(settings)?;
        let draft = writer.compile(&serde_json::to_vec(&source)?, None)?;
        let playlist = &self.current.inventory;
        let profile = playlist.device_profile()?;
        let ids = &playlist.entries[&self.current.slot].ids;
        let bytes = draft.build_with(profile, ids)?;
        draft.verify_saved(profile, &bytes, &bytes)?;
        self.check_draft(&draft, settings, Check::Proposed)?;
        Ok(())
    }

    /// Try each ordinary probe independently against the original saved file.
    /// A successful probe establishes one value on this pinned example only.
    pub fn controls_with_saving(&self, library: &Library) -> Result<Value> {
        Ok(self.discovery(library)?.0)
    }

    /// Plan the same ordinary working changes offered by discovery. No
    /// destination, native import, or automatic bypass change is included.
    pub fn save_trial(&self, library: &Library) -> Result<LiveRequest> {
        ensure!(
            self.chain == self.selection,
            "start an H90 save trial immediately after recall"
        );
        self.discovery(library)?
            .1
            .context("no combined H90 save trial on this program")
    }

    fn discovery(&self, library: &Library) -> Result<(Value, Option<LiveRequest>)> {
        let writer = self.writer(library)?;
        let mut report = self.controls()?;
        self.describe_assignments(&writer, &mut report)?;
        let rows = report["controls"]
            .as_array_mut()
            .context("missing H90 controls")?;
        let mut eligible = [0_usize; 2];
        let mut total = [0_usize; 2];
        let mut knobs = Vec::new();
        let mut gains = Vec::new();
        let mut skipped = Vec::new();
        let mut source = None;
        // A conditional control can move between the live and read-only
        // lists after a selector change. Match by address, never by order.
        for row in rows {
            let target = self
                .targets
                .iter()
                .find(|t| row["address"] == json!(t.address))
                .context("missing H90 save probe target")?;
            let knob = target.address[1] == 6;
            let group = usize::from(knob);
            total[group] += 1;
            let result = if knob && target.draft_control.is_none() {
                if source.is_none() {
                    source = Some(writer.compile(&serde_json::to_vec(&self.source)?, None)?);
                }
                if let Some(requirement) = source
                    .as_ref()
                    .and_then(|draft| taper::requirement(&draft.program, target))
                {
                    row["save_restriction"] = "unverified_taper".into();
                    row["taper_requirement"] = requirement;
                    skipped.push(json!({"side":target.side, "control":target.control,"reason":"unverified_taper"}));
                }
                "no_native_field"
            } else if let Some(value) = target.probe() {
                if self.project(&writer, &[(target, value)]).is_ok() {
                    eligible[group] += 1;
                    if target.micropitch_shape() {
                        // The saved field can round trip offline, but the alternate
                        // label cannot yet be rebound on a fresh selection.
                        row["save_restriction"] = json!("dependent_label");
                        skipped.push(json!({"side":target.side,"control":target.control,"reason":"dependent_label"}));
                    } else if let Some(advice) = recall_checks::precision(target, value) {
                        row["save_restriction"] = if advice["known_nonexact_recall"] == true {
                            json!("known_nonexact_recall")
                        } else {
                            json!("position_rounding")
                        };
                        row["recall_check"] = advice.clone();
                        skipped.push(advice);
                    } else if target.standalone()
                        || target.measured_time()
                        || target.measured_key().is_some()
                    {
                        // Stutter requires its own working revision but permits
                        // unrelated saved edits when both amounts stay fixed.
                        if target.stutter_trigger() {
                            row["working_restriction"] = json!("standalone_revision");
                            row["save_restriction"] = json!("dependent_amounts");
                        } else {
                            row["save_restriction"] = json!("standalone_revision");
                        }
                        skipped.push(json!({"side":target.side,"control":target.control,"reason":"standalone_revision"}));
                    } else if knob {
                        knobs.push((target, value));
                    } else if target.control == "input_gain_db" && value < target.current {
                        gains.push((target, value));
                    }
                    "native_roundtrip"
                } else {
                    "native_check_failed"
                }
            } else {
                "no_probe"
            };
            row["save_probe"] = result.into();
            if row.get("additional_measured_point").is_some() {
                row["save_probe_value"] = json!(target.probe());
            }
            if let Some(label) = target.draft_control {
                row["draft_control"] = label.into();
            }
        }
        let mut coverage = json!({
            "scope":"independent_probes_on_recalled_source",
            "knobs":{"checked":total[1],"native_roundtrip":eligible[1]},
            "effect_settings":{"checked":total[0],"native_roundtrip":eligible[0]},
            "hardware_verified":false,"saves":0,"recall_verified":false,
            "test_revision":null
        });
        if !skipped.is_empty() {
            coverage["omitted_from_trial"] = Value::Array(skipped);
        }
        let mut intermittent = false;
        for row in report["read_only_controls"]
            .as_array_mut()
            .context("missing H90 read-only controls")?
        {
            if let Some(check) = recall_checks::subdivision(row) {
                intermittent |= check["known_intermittent_recall"] == true;
                row["recall_check"] = check;
            }
        }
        // Only offer a multi-control proposal at the start. A side with no
        // qualifying knobs may use a small input gain reduction. No bypass,
        // imports or selections. The operator reviews the exact revision.
        let mut proposal = None;
        if intermittent {
            coverage["trial_restriction"] = "unstored_subdivision".into();
        } else if self.chain == self.selection {
            // Leave the selector in the verified active mode when the
            // combined revision exercises an amount that requires it.
            let rows = wire_live::rows(&self.current.working_data)?;
            let selectors = knobs
                .iter()
                .filter_map(|(t, _)| Some((t.side, self.activation(t, &rows)?.selector)))
                .collect::<BTreeSet<_>>();
            knobs.retain(|(t, _)| !selectors.contains(&(t.side, t.control.as_str())));
            for (t, value) in gains {
                if !knobs.iter().any(|(knob, _)| knob.side == t.side) {
                    knobs.push((t, value));
                }
            }
            if (1..=64).contains(&knobs.len()) && self.project(&writer, &knobs).is_ok() {
                let changes = knobs
                    .iter()
                    .map(|&(t, v)| definition::observed(t, v))
                    .collect::<Result<_>>()?;
                let test = LiveRequest::Change { changes };
                let plan = self.plan(&test)?;
                ensure!(plan.len() == knobs.len(), "unexpected unchanged H90 probe");
                coverage["test_revision"] = serde_json::to_value(&test)?;
                proposal = Some(test);
                // A paired program can pass the combined check even when
                // one effect has no independent knob or available gain.
                // In particular, never enable or bypass it automatically.
                for side in ['A', 'B'] {
                    let Some(effect) = self.targets.iter().find(|t| t.side == side) else {
                        continue;
                    };
                    let selected = knobs.iter().filter(|(t, _)| t.side == side).count();
                    let basis = if selected == 0 {
                        "no_automatic_change"
                    } else if knobs
                        .iter()
                        .any(|(t, _)| t.side == side && t.address[1] == 6)
                    {
                        "knobs"
                    } else {
                        "reduced_input_gain"
                    };
                    coverage["test_sides"][side.to_string()] = json!({
                        "algorithm":effect.algorithm,"changes":selected,"basis":basis
                    });
                }
            }
        }
        report["save_coverage"] = coverage;
        report["save_projection"] = self.project_revision(&writer, &[])?;
        Ok((report, proposal))
    }

    fn projected_settings(&self, steps: &[Move]) -> Result<Vec<(&Target, f32)>> {
        let mut net = self.changed_settings()?;
        for step in steps {
            let target = self
                .targets
                .iter()
                .find(|t| t.address == step.address)
                .context("missing projected H90 control")?;
            net.retain(|(t, _)| t.address != step.address);
            let expected = step.expected.scalar()?;
            if expected != target.current {
                net.push((target, expected));
            }
        }
        Ok(net)
    }

    /// Recompute advice for the complete audition on this selection.
    /// Keep this outside the recorded review, intent and verification.
    pub fn save_projection(&self, library: &Library) -> Result<Value> {
        self.project_revision(&self.writer(library)?, &[])
    }

    /// Include every remaining net change. Applying a second compatible
    /// revision cannot turn an earlier working-only edit into a saved field.
    fn project_revision(&self, writer: &NativeLibrary, steps: &[Move]) -> Result<Value> {
        if self.restore_only {
            return Ok(json!({"status":"restoration_required"}));
        }
        if !self.manual.is_empty() {
            return Ok(json!({"status":"manual_change"}));
        }
        let net = self.projected_settings(steps)?;
        if net.is_empty() {
            return Ok(json!({"status":"unchanged","net_changes":0}));
        }
        // An unrelated blocked field must not hide a known recall risk.
        let mut report = json!({"net_changes":net.len()});
        let warnings = net
            .iter()
            .filter_map(|(t, v)| recall_checks::precision(t, *v))
            .chain(self.read_only.iter().filter_map(recall_checks::subdivision))
            .collect::<Vec<_>>();
        if warnings.iter().any(|w| w["known_nonexact_recall"] == true) {
            report["save_restriction"] = json!("known_nonexact_recall");
        } else if warnings.iter().any(|w| w["check"] == "position_rounding") {
            report["save_restriction"] = json!("position_rounding");
        }
        if report.get("save_restriction").is_some() {
            report["new_save_blocked"] = true.into();
        }
        if !warnings.is_empty() {
            report["recall_checks"] = Value::Array(warnings);
        }
        if !net.iter().any(|(t, _)| t.micropitch_shape()) && self.project(writer, &net).is_ok() {
            report["status"] = "native_roundtrip".into();
            if report["new_save_blocked"] == true
                && let Some([warning]) = report["recall_checks"].as_array().map(Vec::as_slice)
            {
                report["reviewed_revisions"] = self.reviewed_revisions(writer, &net, warning);
            }
            return Ok(report);
        }
        let blocked = net
            .iter()
            .filter(|item| {
                item.0.micropitch_shape()
                    || self.project(writer, std::slice::from_ref(*item)).is_err()
            })
            .map(|(t, _)| json!({"side":t.side,"control":t.control}))
            .collect::<Vec<_>>();
        report["status"] = "working_only".into();
        report["combination_only"] = blocked.is_empty().into();
        report["blocked_changes"] = blocked.into();
        // A single explicit change, proposed or already auditioned, can
        // investigate preservation. Never stage or release a candidate.
        if let [(t, next)] = net.as_slice()
            && steps.len() <= 1
            && t.draft_control.is_none()
            && t.mode == "display"
            && let Ok(test) = self.taper_test(writer, t, *next)
        {
            report["preserved_taper_test"] = test;
            report["save_restriction"] = "unverified_taper".into();
        }
        Ok(report)
    }

    // Supply the entire set of overrides for a new audition, only after
    // replaying the pinned tone planner and checking its native projection.
    // A successful recall on another selection cannot supply these checks.
    fn reviewed_revisions(
        &self,
        writer: &NativeLibrary,
        net: &[(&Target, f32)],
        warning: &Value,
    ) -> Value {
        let Some(&(target, _)) = net
            .iter()
            .find(|(t, value)| recall_checks::precision(t, *value).as_ref() == Some(warning))
        else {
            return json!([]);
        };
        let mut candidates = vec![("leave_original", target.current)];
        if let Some(n) = warning["prior_exact_example_request"]["changes"][0]["value"].as_f64()
            && n != f64::from(target.current)
            && target.validate_requested(n).is_ok()
        {
            candidates.push(("prior_exact_example", n as f32));
        }
        Value::Array(
            candidates
                .into_iter()
                .filter_map(|(action, value)| {
                    self.review_revision(writer, net, target, value)
                        .ok()
                        .map(|mut item| {
                            item["action"] = action.into();
                            item
                        })
                })
                .collect(),
        )
    }

    fn review_revision(
        &self,
        writer: &NativeLibrary,
        net: &[(&Target, f32)],
        target: &Target,
        value: f32,
    ) -> Result<Value> {
        let mut settings = Vec::new();
        for &(t, prior) in net {
            let next = if t.address == target.address {
                value
            } else {
                prior
            };
            if next != t.current {
                recall_checks::check_new_save(t, next)?;
                settings.push(definition::observed(t, next)?);
            }
        }
        let tone = LiveTone::parse(&serde_json::to_vec(&json!({
            "format":"rigzen.h90.live-tone","version":1,"program":self.source,
            "settings":settings
        }))?)?;
        let request = self.tone_request(&tone)?;
        let actual = self.projected_settings(&self.plan(&request)?.steps)?;
        ensure!(
            actual.len() == settings.len()
                && actual.iter().all(|(t, value)| {
                    !t.micropitch_shape()
                        && settings.iter().any(|s| {
                            s.side == t.side
                                && s.control == t.control
                                && (s.value as f32).to_bits() == value.to_bits()
                        })
                }),
            "alternate H90 revision differs from the reviewed controls"
        );
        if !actual.is_empty() {
            self.project(writer, &actual)?;
        }
        Ok(json!({
            "basis":"original_pinned_program","side":target.side,"control":target.control,
            "value":value,"settings":settings,
            "status":if actual.is_empty() { "unchanged" } else { "native_roundtrip" },
            "auditioned":false,"recall_verified":false,"device_writes":0,
            "automatic_substitution":false,"save_authorized":false
        }))
    }

    fn taper_test(&self, writer: &NativeLibrary, t: &Target, next: f32) -> Result<Value> {
        let mut draft = writer.compile(&serde_json::to_vec(&self.source)?, None)?;
        let [bank, 6, index] = t.address else {
            anyhow::bail!("expected H90 knob")
        };
        let field = draft.program.effects[bank as usize]
            .preserved_taper_test(&t.algorithm, t.side, index, next)
            .context("no checked H90 taper layout")?;
        let playlist = &self.current.inventory;
        let profile = playlist.device_profile()?;
        let ids = &playlist.entries[&self.current.slot].ids;
        let bytes = draft.build_with(profile, ids)?;
        draft.verify_saved(profile, &bytes, &bytes)?;
        let checked = self.check_draft(&draft, &[(t, next)], Check::Proposed)?;
        ensure!(
            checked[0]["saved_field"] == field,
            "different H90 taper field"
        );
        Ok(
            json!({"scope":"offline_only","preserved_field":format!("{field}_denormalized_pretaper"),
            "changed_scalar":checked[0],"unrelated_bytes_preserved":true,
            "save_allowed":false,"hardware_verified":false,"recall_verified":false}),
        )
    }
}

impl LiveRevision {
    /// Supplement the working review with an offline advisory. No change to
    /// the reviewed delivery, recorded journal, edit ID or save authorization.
    pub fn preview_with_saving(&self, session: &LiveSession, library: &Library) -> Result<Value> {
        ensure!(
            self.chain == session.chain && self.before == session.current.working_data,
            "H90 preview belongs to a different working state"
        );
        let mut review = self.review.clone();
        if review["require_restoration"] == false {
            review["save_projection"] =
                session.project_revision(&session.writer(library)?, &self.steps)?;
        }
        Ok(review)
    }
}

#[test]
fn reviewed_revision_preserves_every_other_override_and_never_authorizes_a_save() -> Result<()> {
    let rig = super::super::tests::Rig::new()?;
    let session = rig.session()?;
    let writer = session.writer(&rig.library)?;
    let knob = |index| {
        session
            .targets
            .iter()
            .find(|t| t.address == [0, 6, index])
            .unwrap()
    };
    let mix = knob(0);
    let size = knob(2);
    let net = [(mix, 23.), (size, 32.)];
    let original = session.review_revision(&writer, &net, mix, mix.current)?;
    assert_eq!(
        original["settings"],
        json!([{"side":"A","control":"Size","value":32.}])
    );
    let revised = session.review_revision(&writer, &net, mix, 22.)?;
    assert_eq!(revised["status"], "native_roundtrip");
    assert_eq!(revised["settings"][0]["value"], 22.);
    assert_eq!(revised["settings"][1], original["settings"][0]);
    for report in [&revised, &original] {
        assert_eq!(report["device_writes"], 0);
        assert_eq!(report["save_authorized"], false);
        assert_eq!(report["auditioned"], false);
        assert_eq!(report["recall_verified"], false);
    }
    let unchanged = session.review_revision(&writer, &net[..1], mix, mix.current)?;
    assert_eq!(unchanged["status"], "unchanged");
    assert_eq!(unchanged["settings"], json!([]));
    assert!(session.review_revision(&writer, &net, mix, 1000.).is_err());
    assert_eq!(
        session.reviewed_revisions(
            &writer,
            &net,
            &json!({"check":"position_rounding","known_nonexact_recall":true})
        ),
        json!([])
    );
    assert_eq!(
        session.save_projection(&rig.library)?["status"],
        "unchanged"
    );
    Ok(())
}
