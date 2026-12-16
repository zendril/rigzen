use super::*;

fn example() -> Definition {
    Definition::read(&super::super::tests::grid()).unwrap()
}

#[test]
fn instruction_replay_reconstructs_typed_parameters_routing_and_zero_pc() {
    let d = example();
    let output = assemble(&d).unwrap();
    assert_eq!(output.bytes, super::super::tests::grid());
    assert_eq!(output.review["scene_bypass_values"], 8);
    let transport = &output.review["parameter_requests"];
    assert_eq!(transport["by_type"]["switch"], 8);
    assert_eq!(transport["transmitted"], false);
    assert!(
        transport["model_parameter_operations_skipped"]["protected_native"]
            .as_u64()
            .unwrap()
            > 0
    );
    assert_eq!(output.review["finish_scene"], "A");
    assert_eq!(output.review["default_scene"], "C");
    let steps: Vec<Operation> = serde_json::from_slice(&output.operations).unwrap();
    let mut seen = false;
    for s in &steps {
        if let Operation::Midi {
            table: Table::OnLoad,
            index: 5,
            message,
        } = s
        {
            assert_eq!((message.kind, message.param3), (3, 0));
            seen = true;
        }
    }
    assert!(seen);
    let mut no_pc = example();
    no_pc.midi.on_load.clear();
    let silent = assemble(&no_pc).unwrap();
    assert_ne!(silent.bytes, output.bytes);
    assert!(silent.review["operations"]["midi"].is_null());
}

#[test]
fn interrupted_or_reordered_scene_passes_never_yield_an_image() {
    for op in [
        "confirm_scene",
        "select_scene",
        "label",
        "color",
        "assign_bypass",
        "bypass",
        "value",
        "parameter",
        "inspect_unsaved",
    ] {
        let mut steps = Compiler::compile(&example()).unwrap();
        let i = steps
            .iter()
            .position(|s| serde_json::to_value(s).unwrap()["op"] == op)
            .unwrap();
        steps.remove(i);
        assert!(Grid::execute(steps).is_err(), "accepted missing {op}");
    }
    let mut steps = Compiler::compile(&example()).unwrap();
    let i = steps
        .iter()
        .position(|s| matches!(s, Operation::ConfirmScene { scene: 'F' }))
        .unwrap();
    steps[i] = Operation::ConfirmScene { scene: 'G' };
    assert!(Grid::execute(steps).is_err());
}

#[test]
fn duplicate_cells_wrong_models_and_duplicate_midi_are_rejected() {
    for op in [
        "insert",
        "value",
        "midi",
        "route",
        "assign_bypass",
        "default_scene",
    ] {
        let mut steps = Compiler::compile(&example()).unwrap();
        let i = steps
            .iter()
            .position(|s| serde_json::to_value(s).unwrap()["op"] == op)
            .unwrap();
        let repeated = serde_json::from_value(serde_json::to_value(&steps[i]).unwrap()).unwrap();
        steps.insert(i, repeated);
        assert!(Grid::execute(steps).is_err(), "accepted repeated {op}");
    }
    let mut steps = Compiler::compile(&example()).unwrap();
    let step = steps
        .iter_mut()
        .find(|s| {
            matches!(
                s,
                Operation::Value {
                    scene: Some('C'),
                    ..
                }
            )
        })
        .unwrap();
    if let Operation::Value { model, .. } = step {
        *model += 1;
    }
    assert!(Grid::execute(steps).is_err());
}
