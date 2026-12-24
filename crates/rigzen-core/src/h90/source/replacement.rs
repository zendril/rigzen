//! A single simulated destination. Allocate fresh device, effect-directory
//! and program identities independently of the private source.
use super::*;

#[derive(Default)]
struct Receiver {
    slot: Option<Vec<u8>>,
}

impl Receiver {
    fn recall(&self, source: &PortableProgram, expected: &Ids) -> Result<()> {
        let bytes = self.slot.as_deref().context("empty H90 replacement")?;
        let (actual, _) = Ids::read(bytes)?;
        ensure!(actual == *expected, "H90 replacement identity changed");
        // Reopen the saved slot as a new program. Re-project all controls,
        // properties and mappings without retaining the staged definition.
        let recalled = NativeProgram::decode(bytes)?;
        recalled.verify_readback(bytes, &actual)?;
        let read = PortableProgram::from_native(&recalled, source.names())?;
        ensure!(
            serde_json::to_value(read)? == serde_json::to_value(source)?,
            "H90 replacement recalled different settings"
        );
        Ok(())
    }

    fn apply(&mut self, source: &PortableProgram, stage: &Ids, saved: &Ids) -> Result<Value> {
        if self.slot.is_some() {
            self.recall(source, saved)?;
            return Ok(json!({"configuration_operations":0,"creates":0,"recall_matches":true}));
        }
        let identities = [
            &stage.program,
            &stage.sides[0],
            &stage.sides[1],
            &saved.program,
            &saved.sides[0],
            &saved.sides[1],
        ];
        ensure!(
            stage.scope == saved.scope
                && stage.references == saved.references
                && identities
                    .iter()
                    .all(|id| **id != stage.scope && !stage.references.contains(id))
                && identities.into_iter().collect::<BTreeSet<_>>().len() == identities.len(),
            "H90 replacement assignment changed the directory or reused identities"
        );
        let program = source.compile()?;
        let staged = program.build_with(stage)?;
        let received = NativeProgram::decode(&staged)?;
        let readback = received.build_with(saved)?;
        program.verify_readback(&readback, saved)?;
        self.slot = Some(readback);
        self.recall(source, saved)?;
        Ok(
            json!({"configuration_operations":1,"creates":1,"saved_settings_match":true,
            "recall_matches":true,"identities_reassigned":true,
            "assignments":program.effects.each_ref().map(|e|e.assignments.len()),"routing":program.routing}),
        )
    }
}

impl crate::h90::source::Definition {
    // The standalone playlist rehearsal uses a single synthetic unit.
    // Rebind its independently decoded result to this receiver and slot.
    pub(crate) fn simulated_slot(&self, receiver: &str, binding: &str) -> Result<Vec<u8>> {
        let scope = builder::offline_ids(receiver).scope;
        let reference = |side: &crate::h90::source::Side| -> Result<String> {
            let name = match &side.algorithm {
                Some(a) => {
                    BOOK.code(a.code)
                        .context("unknown simulated algorithm")?
                        .name
                }
                None => BOOK.thru.name,
            };
            Ok(builder::offline_ids(&format!("{scope}/effect/{name}")).program)
        };
        builder::build_with(
            self,
            &Ids {
                references: [reference(&self.a)?, reference(&self.b)?],
                scope,
                ..builder::offline_ids(&format!("{binding}/saved"))
            },
        )
    }

    pub(crate) fn simulated_position(bytes: &[u8], receiver: &str, binding: &str) -> Result<bool> {
        let (ids, _) = Ids::read(bytes)?;
        let target = builder::offline_ids(&format!("{binding}/saved"));
        Ok(ids.scope == builder::offline_ids(receiver).scope
            && ids.program == target.program
            && ids.sides == target.sides)
    }
}

impl PortableProgram {
    fn simulated_ids(&self, receiver: &str, binding: &str) -> (Ids, Ids) {
        let scope = builder::offline_ids(receiver).scope;
        let references = self
            .names()
            .map(|name| builder::offline_ids(&format!("{scope}/effect/{name}")).program);
        let bound = |purpose: &str| Ids {
            scope: scope.clone(),
            references: references.clone(),
            ..builder::offline_ids(&format!("{binding}/{purpose}"))
        };
        (bound("stage"), bound("saved"))
    }

    pub(crate) fn simulate_save(&self, receiver: &str, binding: &str) -> Result<Vec<u8>> {
        let (stage, saved) = self.simulated_ids(receiver, binding);
        let mut target = Receiver::default();
        target.apply(self, &stage, &saved)?;
        target.slot.context("missing simulated save")
    }

    pub(crate) fn verify_simulated_save(
        &self,
        receiver: &str,
        binding: &str,
        bytes: &[u8],
    ) -> Result<()> {
        let (_, saved) = self.simulated_ids(receiver, binding);
        Receiver {
            slot: Some(bytes.to_vec()),
        }
        .recall(self, &saved)
    }

    pub(crate) fn rehearse(&self, receiver: &str, binding: &str) -> Result<Value> {
        let (stage, saved) = self.simulated_ids(receiver, binding);
        let mut target = Receiver::default();
        let first = target.apply(self, &stage, &saved)?;
        let repeat = target.apply(self, &stage, &saved)?;
        Ok(
            json!({"format":"rigzen.h90.replacement","version":1,"mode":"simulation",
            "firmware":self.firmware,"algorithms":self.names(),"first":first,"repeat":repeat,
            "device_access":false,"device_writes":0,"device_write_allowed":false,
            "hardware_verified":false,"saved_on_device":false,"recall_verified":false,"audio_verified":false}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::h90::builder::Object;

    #[test]
    fn portable_objects_preserve_links_and_reject_incomplete_layouts_and_drift() -> Result<()> {
        let base = Tone::parse(EXAMPLE.as_bytes())?.definition()?.encode()?;
        let mut program = NativeProgram::decode(&base)?;
        let effect = &mut program.effects[0];
        effect.payload = None;
        effect.code = 0;
        effect.label = "Synthetic delay".into();
        effect.assignments.truncate(1);
        effect.assignments[0].target = "Mix-obj".into();
        for name in [
            "Mix",
            "Delay",
            "FeedBack",
            "Depth",
            "LFORate",
            "LFOShape",
            "DELAYMODE",
            "PitchJumpInterval",
            "Tap2DelayDivision",
        ] {
            let fields = match name {
                "Delay" => vec![(0, 1, 399.991_f32.to_bits()), (2, 3, 7)],
                "LFORate" => vec![(0, 1, 1.25_f32.to_bits()), (1, 1, 0.3175_f32.to_bits())],
                "Mix" | "FeedBack" | "Depth" => vec![(0, 1, 25_f32.to_bits())],
                _ => vec![(0, 3, 1)],
            };
            effect.objects.push(Object {
                name: format!("{name}-obj"),
                properties: fields,
            });
        }
        let names = ["Bouquet Delay", "Thru"];
        let source = PortableProgram::from_native(&program, names)?;
        let report = source.report()?;
        assert!(PortableProgram::parse(&report["definition"])?.compile()? == program);
        let knobs = &report["editable_controls"]["A"];
        assert_eq!(knobs["Mod Depth"]["key"], "Depth-obj");
        let edit = |control: &str| Adjustment {
            at: "A".into(),
            control: control.into(),
            value: json!(42),
            scene: None,
        };
        for protected in ["Mix", "LFO Rate", "Delay", "Depth-obj"] {
            assert!(knobs.get(protected).is_none());
            assert!(source.revised(&[edit(protected)]).is_err());
        }
        let next = source.revised(&[edit("Mod Depth")])?;
        let mut expected = program.clone();
        expected.effects[0].objects[3].properties[0].2 = 42_f32.to_bits();
        assert!(next.compile()? == expected);
        let changes = source.working_changes(&next)?;
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].control, "Mod Depth");
        assert_eq!(changes[0].value, 42.);
        assert!(next.working_changes(&next.revised(&changes)?)?.is_empty());
        expected.effects[0].objects[4].properties[1].2 = 0.5_f32.to_bits();
        assert!(
            source
                .working_changes(&PortableProgram::from_native(&expected, names)?)
                .is_err()
        );
        let stage = builder::offline_ids("stage");
        let saved = Ids {
            scope: stage.scope.clone(),
            references: stage.references.clone(),
            ..builder::offline_ids("saved")
        };
        let mut target = Receiver::default();
        assert!(target.apply(&source, &stage, &stage).is_err());
        assert!(target.slot.is_none());
        target.apply(&source, &stage, &saved)?;
        let mut drift = program.clone();
        drift.effects[0].objects[1].properties[1].2 = 8;
        let changed = drift.build_with(&saved)?;
        target.slot = Some(changed.clone());
        assert!(target.recall(&source, &saved).is_err());
        assert!(target.apply(&source, &stage, &saved).is_err());
        assert_eq!(target.slot.unwrap(), changed);
        program.effects[0].assignments[0].data[8] = 2;
        assert!(PortableProgram::from_native(&program, names).is_err());
        program.effects[0].assignments.clear();
        program.effects[0].objects.pop();
        assert!(PortableProgram::from_native(&program, names).is_err());
        Ok(())
    }
}
