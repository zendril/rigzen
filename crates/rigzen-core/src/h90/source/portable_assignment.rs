//! Controller edits on a fully checked, independent program only. Never infer
//! a binding from a raw local controller number or a display label.
use super::*;

const UNASSIGNED: &str = "unassigned";

struct Slot {
    target: &'static Binding,
    current: Option<(usize, Assignment)>,
}

fn slots(name: &str, side: char, effect: &Effect) -> BTreeMap<&'static str, Slot> {
    // Supplemental library rules can depend on a particular saved layout,
    // directory or original source. A detached file has none of those pins.
    if BOOK.named(name).is_none() || native_edit::preserved_assignments(name, side, effect) {
        return BTreeMap::new();
    }
    let occupied = editable(name, side, effect).unwrap_or_default();
    let empty = vacant(name, side, effect).unwrap_or_default();
    occupied
        .into_iter()
        .map(|(label, item)| {
            (
                label,
                Slot {
                    target: item.target,
                    current: Some((item.index, item.old)),
                },
            )
        })
        .chain(empty.into_iter().map(|(label, target)| {
            (
                label,
                Slot {
                    target,
                    current: None,
                },
            )
        }))
        .collect()
}

pub(in super::super) fn controller_assignments(names: [&str; 2], program: &NativeProgram) -> Value {
    let inspect = |index: usize, side| {
        let name = names[index];
        let effect = &program.effects[index];
        let slots = slots(name, side, effect);
        let known = slots.values().filter(|s| s.current.is_some()).count();
        let controls = slots
            .into_iter()
            .map(|(label, slot)| {
                let mut info = describe(slot.target);
                info["restore"] = false.into();
                info["current"] = match &slot.current {
                    Some((_, assignment)) => json!(assignment),
                    None => json!(UNASSIGNED),
                };
                info["actions"] = if slot.current.is_some() {
                    json!(["replace", "remove"])
                } else {
                    json!(["add"])
                };
                (label, info)
            })
            .collect::<BTreeMap<_, _>>();
        json!({"algorithm":name,"controls":controls,"protected_records":effect.assignments.len()-known,
            "file_only":true,"working_write":false})
    };
    json!({"a.assignments":inspect(0,'A'),"b.assignments":inspect(1,'B')})
}

// Both keys are required. Explicitly name an empty target on either side.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    expected: Value,
    set: Value,
}

fn mapping(value: Value, target: &Binding, side: char) -> Result<Option<(Assignment, Record)>> {
    if value == UNASSIGNED {
        return Ok(None);
    }
    ensure!(
        value.is_object(),
        "expected an H90 assignment object or \"unassigned\""
    );
    let assignment: Assignment = serde_json::from_value(value)?;
    let record = Record::from_mapping(&assignment.resolve_binding(target, side)?)?;
    Ok(Some((assignment, record)))
}

pub(in super::super) fn revise_file(
    effect: &mut Effect,
    name: &str,
    side: char,
    edits: &[&Adjustment],
    seen: &mut BTreeSet<(char, &'static str)>,
) -> Result<()> {
    let slots = slots(name, side, effect);
    let mut overrides = BTreeMap::new();
    let mut expected = effect
        .assignments
        .iter()
        .cloned()
        .map(Some)
        .collect::<Vec<_>>();
    let mut additions = BTreeMap::new();
    for edit in edits {
        let label = edit.control.as_str();
        let slot = slots.get(label).with_context(|| {
            format!("no independent H90 assignment at {side}.{label}. Check controller_assignments")
        })?;
        ensure!(
            seen.insert((side, slot.target.key)),
            "duplicate H90 control or assignment at {side}.{label}"
        );
        ensure!(
            edit.value.is_object(),
            "expected an H90 controller change with expected and set"
        );
        let request: Request = serde_json::from_value(edit.value.clone())?;
        let prior = mapping(request.expected, slot.target, side)?;
        let next = mapping(request.set, slot.target, side)?;
        ensure!(
            prior.is_some() || next.is_some(),
            "supply an H90 assignment to add, replace or remove"
        );
        let current = slot.current.as_ref().map(|(i, _)| &effect.assignments[*i]);
        if current == next.as_ref().map(|(_, r)| r) {
            continue;
        }
        ensure!(
            current == prior.as_ref().map(|(_, r)| r),
            "H90 assignment conflict at {side}.{label}. Inspect the current program again"
        );
        let change = match (&slot.current, next) {
            (Some((index, _)), Some((new, record))) => {
                expected[*index] = Some(record);
                new
            }
            (Some((index, _)), None) => {
                expected[*index] = None;
                Assignment::Remove { remove: true }
            }
            (None, Some((new, record))) => {
                additions.insert(label, record);
                Assignment::Add { add: Box::new(new) }
            }
            (None, None) => unreachable!("vacant target already matches removal"),
        };
        overrides.insert(label.to_owned(), change);
    }
    if !overrides.is_empty() {
        rewrite(effect, side, name, &overrides)?;
        // Verify each full record, including surviving order and endpoints.
        ensure!(
            effect
                .assignments
                .iter()
                .eq(expected.iter().flatten().chain(additions.values())),
            "unexpected H90 controller change on side {side}"
        );
    }
    Ok(())
}
