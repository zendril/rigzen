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

impl PortableProgram {
    pub(crate) fn rehearse(&self, receiver: &str, binding: &str) -> Result<Value> {
        let scope = builder::offline_ids(receiver).scope;
        let references = self
            .names()
            .map(|name| builder::offline_ids(&format!("{scope}/effect/{name}")).program);
        let bound = |purpose: &str| Ids {
            scope: scope.clone(),
            references: references.clone(),
            ..builder::offline_ids(&format!("{binding}/{purpose}"))
        };
        let stage = bound("stage");
        let saved = bound("saved");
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
