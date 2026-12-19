//! Prepare a compact set of pinned definitions for separately reviewed
//! trials. A case number has no relationship to a physical playlist slot.
use super::*;

impl NativeLibrary {
    /// Cover every available algorithm while respecting side-specific
    /// assignments. Use A-only and B-only examples first. Balance effects
    /// usable on either side to minimize the number of INIT slots needed.
    pub fn trial_cases(&self) -> Result<Vec<String>> {
        let mut a = Vec::new();
        let mut b = Vec::new();
        let mut either = Vec::new();
        for (name, choices) in &self.examples {
            let sides = ['A', 'B'].map(|side| choices.iter().any(|e| e.usable(side)));
            match sides {
                [true, false] => a.push(name),
                [false, true] => b.push(name),
                [true, true] => either.push(name),
                _ => bail!("no usable H90 library example"),
            }
        }
        for name in either {
            if a.len() <= b.len() {
                a.push(name);
            } else {
                b.push(name);
            }
        }
        ensure!(!a.is_empty(), "no verified H90 A effect");
        let count = a.len().max(b.len());
        ensure!(count <= 99, "more trials than H90 playlist positions");
        let mut covered = BTreeSet::new();
        let mut cases = Vec::with_capacity(count);
        for index in 0..count {
            let left = a[index % a.len()];
            let mut doc = json!({"format":draft::FORMAT,"version":1,
                "name":format!("RZ Check {:02}",index+1),"routing":"series",
                "a":{"algorithm":left}});
            covered.insert(left);
            if let Some(right) = b.get(index) {
                doc["b"] = json!({"algorithm":right});
                covered.insert(*right);
                if index % 2 == 1 {
                    doc["routing"] = "parallel".into();
                }
            }
            let draft = self.compile(&serde_json::to_vec(&doc)?, None)?;
            let mut edits = vec![json!({"at":"a.settings","control":"input_gain_db","value":-2})];
            if doc.get("b").is_some() {
                edits.push(json!({"at":"b.settings","control":"input_gain_db","value":-1}));
            }
            let changes = Adjustment::parse_list(&serde_json::to_vec(&edits)?)?;
            let apply = |item: &NativeDraft| {
                let yaml = item.report["yaml"]
                    .as_str()
                    .context("missing pinned H90 case")?;
                self.compile(yaml.as_bytes(), Some(&changes))
            };
            let revised = apply(&draft)?;
            let repeat = apply(&revised)?;
            ensure!(
                revised.program == repeat.program
                    && repeat.report["changed"] == false
                    && repeat.report["native_changed"] == false
                    && revised.names == draft.names,
                "H90 trial case changed on repeat"
            );
            cases.push(
                revised.report["yaml"]
                    .as_str()
                    .context("missing H90 case")?
                    .to_owned(),
            );
        }
        ensure!(
            covered.len() == self.examples.len(),
            "incomplete H90 trial coverage"
        );
        Ok(cases)
    }
}

#[test]
fn cases_are_stable_pinned_and_obey_side_constraints() -> Result<()> {
    let (mut lib, _) = super::tests::samples()?;
    let cases = lib.trial_cases()?;
    assert_eq!(cases, lib.trial_cases()?);
    let mut effects = BTreeSet::new();
    for yaml in cases {
        let draft = lib.compile(yaml.as_bytes(), None)?;
        for (i, name) in draft.names.iter().enumerate() {
            if name == BOOK.thru.name {
                continue;
            }
            let pin = &draft.report["definition"][["a", "b"][i]]["reference"];
            assert_eq!(pin["sha256"].as_str().unwrap().len(), 64);
            assert!(
                lib.examples[name]
                    .iter()
                    .any(|e| e.usable(['A', 'B'][i]) && pin["program"] == e.reference.program)
            );
            effects.insert(name.clone());
        }
    }
    assert_eq!(effects, lib.examples.keys().cloned().collect());
    lib.examples.retain(|_, choices| {
        choices.retain(|e| !e.usable('A'));
        !choices.is_empty()
    });
    assert!(lib.trial_cases().is_err());
    Ok(())
}
