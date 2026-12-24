//! A separate private library definition for one currently assigned
//! controller. The working target remains read-only throughout.
use super::*;
use crate::source::Adjustment;
use std::collections::BTreeMap;

// An addition was authored over an empty pin. Discover it by compiling
// the actual restore and identifying the one record it removes. Neither
// the displayed name nor a matching knob number proves the origin.
fn additions(
    writer: &NativeLibrary,
    source: &Value,
    bank: &str,
    index: usize,
    selected: &Effect,
) -> Result<BTreeMap<String, Value>> {
    let mut offers = BTreeMap::new();
    let Some(assignments) = source[bank]["assignments"].as_object() else {
        return Ok(offers);
    };
    for (label, declaration) in assignments {
        let Some(mapping) = declaration.get("add") else {
            continue;
        };
        let restore = Adjustment {
            at: format!("{bank}.assignments"),
            control: label.clone(),
            value: json!({"restore":true}),
            scene: None,
        };
        let pinned = writer.compile(&serde_json::to_vec(source)?, Some(&[restore]))?;
        let after = &pinned.program.effects[index].assignments;
        let before = &selected.assignments;
        let removed = before
            .iter()
            .find(|record| !after.contains(record))
            .context("missing authored H90 controller")?;
        ensure!(
            after.len() + 1 == before.len()
                && before
                    .iter()
                    .filter(|record| record.target != removed.target)
                    .eq(after)
                && !offers.contains_key(&removed.target),
            "ambiguous authored H90 controller"
        );
        offers.insert(
            removed.target.clone(),
            json!({
                "origin":"authored_addition","current":mapping,"draft_control":label,
                "records":1,"preserve":true,"remove":true,"replace":false,"restore":true,
                "restore_target":"unassigned_pinned_reference","working_write":false
            }),
        );
    }
    Ok(offers)
}

impl LiveSession {
    fn assignment_source(&self, writer: &NativeLibrary) -> Result<Value> {
        ensure!(
            !self.restore_only && self.manual.is_empty(),
            "resolve interrupted or protected H90 work before making an assignment draft"
        );
        let net = self.changed_settings()?;
        if !net.is_empty() {
            // Assignment drafts must not turn an unsafe working change
            // into a separately importable library program.
            self.check_new_save()?;
            self.project(writer, &net)
                .context("the current H90 edits cannot be kept in a draft")?;
        }
        let source = self.draft_source(&net)?;
        let result = writer.compile(&serde_json::to_vec(&source)?, None)?;
        ensure!(
            !result.guarded_position && !result.guarded_selector,
            "save or restore the exercised H90 setting before changing assignments"
        );
        Ok(source)
    }

    pub(super) fn describe_assignments(
        &self,
        writer: &NativeLibrary,
        report: &mut Value,
    ) -> Result<()> {
        let rows = report["read_only_controls"]
            .as_array_mut()
            .context("missing H90 settings")?;
        if !rows.iter().any(|row| row["reason"] == "assigned") {
            return Ok(());
        }
        let profile = self.current.inventory.device_profile()?;
        let original = parse_native(&self.current.inventory.entries[&self.current.slot].raw)?;
        let source = self.assignment_source(writer);
        let ready = source.is_ok();
        for (index, side) in ['A', 'B'].into_iter().enumerate() {
            let bank = if index == 0 { "a" } else { "b" };
            let Some(name) = self.source[bank]["algorithm"].as_str() else {
                continue;
            };
            let effect = Effect::read(&original, index)?;
            let options = effect.assignment_drafts(name, side, profile);
            let authored = match &source {
                Ok(s) => additions(writer, s, bank, index, &effect),
                Err(_) => Ok(BTreeMap::new()),
            };
            for row in rows
                .iter_mut()
                .filter(|r| r["reason"] == "assigned" && r["side"] == json!(side))
            {
                let mut offer = json!({"working_write":false,"preserve":ready});
                let current = self
                    .current
                    .working
                    .controls
                    .iter()
                    .find(|c| row["address"] == json!(c.address))
                    .context("missing H90 assigned control")?;
                let mut matches = options
                    .iter()
                    .filter(|(object, _, _)| object == &current.object);
                let candidate = matches.next();
                if !ready {
                    offer["reason"] = "current_work_requires_resolution".into();
                } else if row["assignment_count"] == 0 {
                    offer["reason"] = "no_saved_assignment".into();
                } else if !row["control"].is_string() || matches.next().is_some() {
                    offer["preserve"] = false.into();
                    offer["reason"] = "ambiguous_assignment".into();
                } else if let Ok(added) = &authored
                    && let Some(added) = added.get(&current.object)
                {
                    if row["assignment_count"] == 1 {
                        offer = added.clone();
                    } else {
                        offer["reason"] = "ambiguous_assignment".into();
                    }
                } else if authored.is_err() {
                    offer["reason"] = "unverified_assignment_origin".into();
                } else if let Some((_, label, info)) = candidate {
                    let count = info["records"].as_u64().unwrap_or(1);
                    if row["assignment_count"].as_u64() == Some(count)
                        && options.iter().filter(|(_, l, _)| l == label).count() == 1
                    {
                        offer = info.clone();
                        offer["draft_control"] = label.clone().into();
                        offer["records"] = count.into();
                        offer["preserve"] = true.into();
                        offer["replace"] = info.get("current").is_some().into();
                    } else {
                        offer["reason"] = "ambiguous_assignment".into();
                    }
                } else {
                    offer["reason"] = "unverified_assignment_layout".into();
                }
                row["assignment_draft"] = offer;
            }
        }
        Ok(())
    }

    /// Resolve by the displayed name on this exact selection, then pass
    /// the independently verified draft label to the normal authoring path.
    /// No selection, persistent import or working revision is produced.
    pub fn assignment_draft(
        &self,
        library: &Library,
        name: &str,
        side: char,
        control: &str,
        assignment: Value,
        setting: Option<Value>,
    ) -> Result<Value> {
        let writer = self.writer(library)?;
        let mut source = self.assignment_source(&writer)?;
        let original_name = source["name"]
            .as_str()
            .context("missing H90 program name")?;
        ensure!(
            !name.trim().eq_ignore_ascii_case(original_name.trim()),
            "choose a different name for the H90 assignment draft"
        );
        let mut report = self.controls()?;
        self.describe_assignments(&writer, &mut report)?;
        let mut rows = report["read_only_controls"]
            .as_array()
            .context("missing H90 controls")?
            .iter()
            .filter(|r| {
                r["reason"] == "assigned" && r["side"] == json!(side) && r["control"] == control
            });
        let row = rows
            .next()
            .context("expected an assigned H90 control on this selection")?;
        ensure!(rows.next().is_none(), "ambiguous assigned H90 control");
        let offer = &row["assignment_draft"];
        let action = if assignment == json!({"preserve":true}) {
            "preserve"
        } else if assignment == json!({"restore":true}) {
            "restore"
        } else if assignment == json!({"remove":true}) {
            "remove"
        } else if assignment == json!({"remove_all":true}) {
            "remove_all"
        } else {
            "replace"
        };
        ensure!(
            offer[action] == true,
            "unavailable H90 {action} for {side}.{control} on this reference"
        );
        ensure!(
            setting.is_none()
                || (matches!(action, "remove" | "remove_all")
                    && offer["setting_after_removal"].is_object()
                    && setting.as_ref().is_some_and(|v| v.is_number()
                        || (v.is_string()
                            && offer["setting_after_removal"]["kind"] == "choice"
                            && offer["setting_after_removal"]["choices"]
                                .as_array()
                                .is_some_and(|labels| labels.contains(v))))),
            "setting requires removal from a target with a checked post-removal domain"
        );

        source["name"] = name.into();
        let base = serde_json::to_vec(&source)?;
        let original = writer.compile(&base, None)?;
        let addition = offer["origin"] == "authored_addition";
        let mut revised = if action == "preserve" {
            original.report().clone()
        } else {
            let label = offer["draft_control"]
                .as_str()
                .context("missing verified H90 assignment label")?;
            let at = if side == 'A' {
                "a.assignments"
            } else {
                "b.assignments"
            };
            let change = |value| Adjustment {
                at: at.into(),
                control: label.into(),
                value,
                scene: None,
            };
            // Removing an authored mapping means returning to the vacant
            // pin. A remove instruction would address a nonexistent record.
            let mut edits = vec![change(if addition {
                json!({"restore":true})
            } else {
                assignment
            })];
            if let Some(value) = setting {
                edits.push(Adjustment {
                    at: side.to_string(),
                    control: label.into(),
                    value,
                    scene: None,
                });
            }
            let draft = writer.compile(&base, Some(&edits))?;
            let bank = usize::from(side == 'B');
            let object = &self
                .current
                .working
                .controls
                .iter()
                .find(|c| row["address"] == json!(c.address))
                .context("missing verified H90 target")?
                .object;
            let before = &original.program.effects[bank];
            let after = &draft.program.effects[bank];
            ensure!(
                original.program.effects[1 - bank] == draft.program.effects[1 - bank]
                    && before
                        .assignments
                        .iter()
                        .filter(|r| r.target != *object)
                        .eq(after.assignments.iter().filter(|r| r.target != *object)),
                "unrelated H90 assignment changed"
            );
            // Recompile the explicit inverse against both definitions. The
            // native writer clears any knob override enabled by removal.
            let inverse = [change(json!({"restore":true}))];
            let yaml = draft.report()["yaml"]
                .as_str()
                .context("missing H90 draft")?;
            let restored = writer.compile(yaml.as_bytes(), Some(&inverse))?;
            let reference = writer.compile(&base, Some(&inverse))?;
            ensure!(
                restored.program == reference.program,
                "H90 assignment restoration differs from pinned reference"
            );
            let mut result = draft.report().clone();
            result["assignment_restore"] = json!({
                "scope":"pinned_reference","verified_offline":true,"yaml":restored.report()["yaml"],
                "changes":[{"at":at,"control":label,"value":{"restore":true}}]
            });
            if addition {
                ensure!(
                    !after.assignments.iter().any(|r| r.target == *object),
                    "authored H90 assignment was not removed"
                );
                let add = json!({"add":offer["current"]});
                let reapplied = writer.compile(yaml.as_bytes(), Some(&[change(add.clone())]))?;
                ensure!(
                    reapplied.program == original.program,
                    "could not recover the selected H90 addition"
                );
                result["assignment_restore"]["target_assigned"] = false.into();
                result["assignment_reapply"] = json!({
                    "scope":"selected_assignment","verified_offline":true,"yaml":reapplied.report()["yaml"],
                    "changes":[{"at":at,"control":label,"value":add}]
                });
            }
            result
        };
        revised["assignment_draft"] = json!({"side":side,"control":control,"action":action,
            "working_write":false,"retained_live_changes":self.changed_settings()?.len()});
        if addition {
            revised["assignment_draft"]["origin"] = "authored_addition".into();
            revised["assignment_draft"]["pinned_assigned"] = false.into();
            revised["assignment_draft"]["result_assigned"] = (action == "preserve").into();
        }
        Ok(revised)
    }
}
