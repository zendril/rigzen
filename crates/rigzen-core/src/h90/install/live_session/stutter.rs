//! Restricted binary selectors need one complete exercise per address.
//! The saved program is never edited. Stutter also needs both dependent
//! amounts at their original values before changing trigger mode.
use super::*;
use wire_live::Row;

impl LiveSession {
    // Keep each dependent amount in its current mode until its original
    // value has been written and verified. No other restore order changes.
    pub(super) fn restore_targets(&self) -> impl Iterator<Item = &Target> {
        self.targets
            .iter()
            .filter(|t| !t.guarded_choice())
            .chain(self.pending_position.iter())
            .chain(self.targets.iter().filter(|t| t.guarded_choice()))
    }

    pub(super) fn trigger_available(&self, t: &Target, row: &Row, item: &mut Value) -> bool {
        if t.stutter_trigger() {
            item["choices"] = json!(["Chance", "Envelope"]);
        }
        let known = t.matches_choice(row) && !self.manual.protects(t);
        if known && self.tested_menus.contains(&t.address) {
            return true;
        }
        item["editable"] = false.into();
        item["assignment_count"] = 0.into();
        item["reason"] = if known {
            "requires_exercise"
        } else {
            "requires_selector"
        }
        .into();
        if known
            && !self.restore_only
            && self.manual.is_empty()
            && wire_live::same(&self.baseline, &self.current.working_data).is_ok()
        {
            item["exercise_only"] = json!({"side":t.side,"control":t.control,"value":t.probe()});
        }
        false
    }

    // Require a fresh, standalone selector movement. Editing the affected
    // amounts can follow a confirmed mode change in a separate revision.
    pub(super) fn check_trigger(
        &self,
        target: &Target,
        row: &Row,
        rows: &[Row],
        request: &LiveRequest,
        earlier: &[Move],
    ) -> Result<()> {
        let bank = target.address[0];
        ensure!(target.matches_choice(row), "unverified H90 selector");
        match request {
            LiveRequest::Exercise { changes } => {
                ensure!(changes.len() == 1, "exercise the H90 selector alone")
            }
            LiveRequest::Change { changes } => ensure!(
                changes.len() == 1 && self.tested_menus.contains(&target.address),
                "exercise the H90 selector first, then change it alone"
            ),
            LiveRequest::Restore {} => (),
            _ => anyhow::bail!("invalid H90 selector request"),
        }
        if !target.stutter_trigger() {
            // A measured dependent must be back at its starting point
            // before the selector can leave its current mode.
            for amount in self.targets.iter().filter(|t| t.address[0] == bank) {
                if self
                    .activation(amount, rows)
                    .is_some_and(|a| a.selector == target.control)
                {
                    let row = rows
                        .iter()
                        .find(|r| r.address == amount.address)
                        .context("missing H90 selector dependency")?;
                    let restoring = matches!(request, LiveRequest::Restore {})
                        && earlier.iter().any(|step| {
                            step.address == amount.address && step.reverse
                                && matches!(&step.expected, Expected::Measured(point)
                                    if point.row.value == amount.current && point.row.position == amount.position)
                        });
                    ensure!(
                        !self.manual.protects(amount)
                            && ((row.value == amount.current && row.position == amount.position)
                                || restoring),
                        "restore the dependent H90 setting before changing its selector"
                    );
                }
            }
            return Ok(());
        }
        for index in [4, 5] {
            let address = [bank, 6, index];
            let amount = self
                .targets
                .iter()
                .find(|t| t.address == address)
                .context("missing H90 Stutter trigger amount")?;
            let current = rows
                .iter()
                .find(|r| r.address == address)
                .context("missing H90 Stutter amount observation")?;
            // A full restore plans against the original observation of this
            // revision. Delivery cannot advance until each step reads back
            // exactly. A Change request must never rely on another step.
            let restoring = matches!(request, LiveRequest::Restore {})
                && earlier.iter().any(|step| {
                    step.address == address
                        && step.reverse
                        && !step.repeat
                        && matches!(step.expected, Expected::Scalar(v) if v == amount.current)
                });
            ensure!(
                !self.manual.protects(amount) && (current.value == amount.current || restoring),
                "restore H90 Stutter Chance and Env Sens separately before changing Trigger Mode"
            );
        }
        Ok(())
    }
}

impl LiveRevision {
    // Called only after notification checks, repeated forward readback,
    // exact reversal, final working read and preservation of all saved slots.
    pub(super) fn confirm_trigger(&self, session: &mut LiveSession) {
        if self.review["request"]["operation"] != "exercise"
            || self.review.get("interrupted_after").is_some()
        {
            return;
        }
        if let [forward, reverse] = self.steps.as_slice()
            && let [first, last] = self.evidence.as_slice()
            && forward.repeat
            && !forward.reverse
            && reverse.reverse
            && !reverse.repeat
            && forward.address == reverse.address
            && first["verified"] == true
            && first["repeat_sha256"].is_string()
            && last["verified"] == true
            && let Some(target) = session
                .targets
                .iter()
                .find(|t| t.address == forward.address && t.guarded_choice())
            && matches!(forward.expected, Expected::Scalar(v) if Some(v) == target.probe())
            && matches!(reverse.expected, Expected::Scalar(v) if v == target.current)
        {
            session.tested_menus.insert(forward.address);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::Rig;
    use super::*;

    fn request(exercise: bool, extra: bool) -> LiveRequest {
        let mut changes = vec![LiveChange {
            side: 'A',
            control: "Trigger Mode".into(),
            value: 0.,
        }];
        if extra {
            changes.push(LiveChange {
                side: 'A',
                control: "Chance".into(),
                value: 17.,
            });
        }
        if exercise {
            LiveRequest::Exercise { changes }
        } else {
            LiveRequest::Change { changes }
        }
    }

    #[test]
    fn only_a_complete_standalone_exercise_confirms_the_same_side() -> Result<()> {
        let mut session = Rig::new()?.session()?;
        // The shared fixture supplies a real exercise shape. Test its
        // receipt predicate separately from the Stutter binding checks.
        let mut receipt = session.plan(&LiveRequest::Exercise {
            changes: vec![LiveChange {
                side: 'A',
                control: "Mix".into(),
                value: 19.,
            }],
        })?;
        let mut rows = vec![];
        session.targets.clear();
        for (index, object, label, value) in [
            (3, "TRIGMODE-obj", "Trigger Mode", 1.),
            (4, "CHANCE-obj", "Chance", 13.),
            (5, "ENVSENS-obj", "Env Sens", 24.),
        ] {
            let address = [0, 6, index];
            let float = index != 3;
            rows.push(Row {
                address,
                object: object.into(),
                name: label.into(),
                float,
                value,
                choices: if float {
                    vec![]
                } else {
                    vec!["Chance".into(), "Envelope".into(), "Manual".into()]
                },
                min: 0.,
                max: if float { 100. } else { 2. },
                default: None,
                resolution: Some(1.),
                widget: if float { 1 } else { 19 },
                tempo: false,
                legacy_position: false,
                position: None,
                display: None,
            });
            session.targets.push(Target {
                address,
                side: 'A',
                control: label.into(),
                algorithm: "Stutter".into(),
                current: value,
                draft_control: None,
                min: 0.,
                max: if float { 100. } else { 1. },
                step: (!float).then_some(1.),
                mode: if float { "float" } else { "choice" }.into(),
                unit: if float { "raw" } else { "index" }.into(),
                position: None,
                default: None,
                points: None,
            });
        }
        let trigger = session.targets[0].clone();
        assert_eq!(trigger.probe(), Some(0.));
        let mut other = trigger.clone();
        other.current = 0.;
        assert_eq!(other.probe(), Some(1.));
        for value in [-1., 0.5, 2., 1.00000001] {
            assert!(trigger.validate_requested(value).is_err());
        }
        let mut report = json!({});
        assert!(!session.trigger_available(&trigger, &rows[0], &mut report));
        assert_eq!(report["exercise_only"]["value"], 0.);
        assert_eq!(report["choices"], json!(["Chance", "Envelope"]));
        session.check_trigger(&trigger, &rows[0], &rows, &request(true, false), &[])?;
        assert!(
            session
                .check_trigger(&trigger, &rows[0], &rows, &request(true, true), &[])
                .is_err()
        );
        assert!(
            session
                .check_trigger(&trigger, &rows[0], &rows, &request(false, false), &[])
                .is_err()
        );
        receipt.evidence = vec![
            json!({"verified":true,"repeat_sha256":"test"}),
            json!({"verified":true}),
        ];
        receipt.confirm_trigger(&mut session);
        assert_eq!(session.tested_menus, BTreeSet::new());
        for step in &mut receipt.steps {
            step.address = trigger.address;
        }
        receipt.confirm_trigger(&mut session);
        assert_eq!(session.tested_menus, BTreeSet::new());
        receipt.steps[0].expected = Expected::Scalar(0.);
        receipt.steps[1].expected = Expected::Scalar(1.);
        receipt.review["interrupted_after"] = json!(2);
        receipt.confirm_trigger(&mut session);
        assert_eq!(session.tested_menus, BTreeSet::new());
        receipt
            .review
            .as_object_mut()
            .unwrap()
            .remove("interrupted_after");
        receipt.evidence[1]["verified"] = false.into();
        receipt.confirm_trigger(&mut session);
        assert_eq!(session.tested_menus, BTreeSet::new());
        receipt.evidence[1]["verified"] = true.into();
        receipt.confirm_trigger(&mut session);
        assert_eq!(session.tested_menus, BTreeSet::from([trigger.address]));
        assert!(session.trigger_available(&trigger, &rows[0], &mut json!({})));
        session.check_trigger(&trigger, &rows[0], &rows, &request(false, false), &[])?;
        assert!(
            session
                .check_trigger(&trigger, &rows[0], &rows, &request(false, true), &[])
                .is_err()
        );
        let state = |index, rows: &[Row]| {
            let s = session.activation(&session.targets[index], rows).unwrap();
            (s.describe()["active"].as_bool(), s.editable())
        };
        assert_eq!(state(1, &rows), (Some(false), true));
        assert_eq!(state(2, &rows), (Some(true), true));
        rows[0].value = 0.;
        assert_eq!(state(1, &rows), (Some(true), true));
        assert_eq!(state(2, &rows), (Some(false), false));
        rows[1].value += 1.;
        assert!(
            session
                .check_trigger(&trigger, &rows[0], &rows, &LiveRequest::Restore {}, &[])
                .is_err()
        );
        // A player switched Envelope to Chance and then adjusted Chance.
        // Its exact restoration must precede the selector in a full return.
        let restore = LiveRequest::Restore {};
        let mut moves = vec![];
        let mut summary = vec![];
        for t in session.restore_targets() {
            let row = rows.iter().find(|r| r.address == t.address).unwrap();
            if row.value == t.current {
                continue;
            }
            if t.guarded_choice() {
                session.check_trigger(t, row, &rows, &restore, &moves)?;
                assert!(
                    session
                        .check_trigger(t, row, &rows, &request(false, false), &moves)
                        .is_err()
                );
            }
            push(
                &mut moves,
                &mut summary,
                t,
                row.value,
                t.current,
                Movement::Restore,
            )?;
        }
        assert_eq!(summary.len(), 2);
        assert_eq!(summary[0]["control"], "Chance");
        assert_eq!(summary[1]["control"], "Trigger Mode");
        moves[0].expected = Expected::Scalar(rows[1].value);
        assert!(
            session
                .check_trigger(&trigger, &rows[0], &rows, &restore, &moves)
                .is_err()
        );
        rows[0].value = 2.;
        assert_eq!(state(1, &rows), (None, false));
        assert_eq!(state(2, &rows), (None, false));
        assert!(
            session
                .check_trigger(&trigger, &rows[0], &rows, &request(false, false), &[])
                .is_err()
        );
        Ok(())
    }
}
