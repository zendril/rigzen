//! Independent files have no captured directory. Only a complete typed
//! layout may supply the saved keys for the ordinary native control checks.
use super::*;

fn bindings(name: &str, side: char, effect: &Effect) -> Result<Controls> {
    if name == BOOK.thru.name || name == "Mute" {
        return Ok(Controls::new());
    }
    if let Some(raw) = &effect.payload {
        let fields = Buffer::algorithm(raw)?;
        ensure!(
            registered(name, effect, &fields).is_some()
                || portable_layout(name, side, effect, &fields),
            "unverified independent H90 layout"
        );
        return Ok(payload_controls(name, side, effect, raw).unwrap_or_default());
    }
    // Require every registered object and its saved type before using the
    // saved names. A partial example alone cannot establish a directory.
    crate::h90::comparison::native_controls::portable_objects(name, effect)?;
    if name == "Even-Vibe" {
        return Ok(reviewed::even_vibe(side, effect).unwrap_or_default());
    }
    let keys = effect.objects.iter().map(|o| o.name.as_str()).collect();
    Ok(object_controls(name, effect, &keys))
}

pub(in super::super) fn describe_portable(
    names: [&str; 2],
    program: &NativeProgram,
) -> Result<Value> {
    let describe = |i: usize, side| -> Result<Value> {
        let controls = bindings(names[i], side, &program.effects[i])?;
        Ok(Value::Object(
            controls
                .into_iter()
                .map(|(label, control)| {
                    let mut info = control.describe();
                    info["current"] = json!(control.original);
                    (label.to_owned(), info)
                })
                .collect(),
        ))
    };
    Ok(json!({"A":describe(0,'A')?, "B":describe(1,'B')?}))
}

pub(in super::super) fn revise_portable(
    effect: &mut Effect,
    name: &str,
    side: char,
    edits: &[&Adjustment],
    seen: &mut BTreeSet<(char, &'static str)>,
) -> Result<()> {
    let available = bindings(name, side, effect)?;
    let changes = edits
        .iter()
        .map(|edit| {
            let label = match BOOK.named(name).filter(|model| model.code == effect.code) {
                Some(model) => model.control_by_name(&edit.control)?.name,
                None => edit.control.as_str(),
            };
            let control = available.get(label).with_context(|| {
                format!("assigned or protected H90 control {side}.{label}. Check editable_controls")
            })?;
            ensure!(seen.insert((side, control.key)), "duplicate H90 knob");
            let value = control.value(&serde_json::from_value(edit.value.clone())?)?;
            Ok((control, value))
        })
        .collect::<Result<Vec<_>>>()?;
    apply_controls(effect, name, &available, changes)
}

/// Recover numeric edits only through a shared, verified label and native
/// key. The caller must replay them and check the complete program.
pub(in super::super) fn portable_changes(
    name: &str,
    side: char,
    before: &Effect,
    after: &Effect,
    changes: &mut Vec<Adjustment>,
) -> Result<()> {
    if before == after {
        return Ok(());
    }
    let current = bindings(name, side, before)?;
    let desired = bindings(name, side, after)?;
    for (label, old) in current {
        let Some(next) = desired.get(label) else {
            continue;
        };
        if next.key != old.key || next.original == old.original {
            continue;
        }
        // A display endpoint can lie just outside its decimal range when
        // widened from f32. Accept only an input that encodes to identical bits.
        let raw = next.original;
        let value = [f64::from(raw), raw.to_string().parse()?]
            .into_iter()
            .find(|v| {
                old.value(&ControlValue::Number(*v))
                    .is_ok_and(|n| n.to_bits() == raw.to_bits())
            })
            .with_context(|| format!("unverified H90 setting for {side}.{label}"))?;
        changes.push(Adjustment {
            at: side.to_string(),
            control: label.into(),
            value: json!(value),
            scene: None,
        });
    }
    Ok(())
}
