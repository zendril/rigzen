//! A new direct numeric declaration needs an independent binding on
//! the other side of the edit. Never establish both halves in one file.
use super::*;

fn display<'a>(base: &'a DeviceProfile, name: &str, label: &str) -> Option<&'a Value> {
    ["display", "display_working", "display_objects"]
        .iter()
        .find_map(|&section| base.sections[section][name]["controls"].get(label))
}

fn compatible(base: &DeviceProfile, d: &Value, object: &Value) -> Option<()> {
    let name = d["algorithm"].as_str()?;
    let label = d["label"].as_str()?;
    let index = usize::try_from(d["index"].as_u64()?).ok()?;
    let native = &base.sections["native_profiles"]["effects"][name];
    let ctl = &native["controls"][index];
    let shown = display(base, name, label)?;
    let low = d["min"].as_f64()?;
    let high = d["max"].as_f64()?;
    let integer = shown["integer"] == true;
    // Never qualify a novel class of widget from a single observation.
    // A reviewed direct control with the same meaning and bounds must
    // already exist, independently of the candidate's section.
    let reviewed = base.sections["domains"].as_array()?.iter().any(|prior| {
        ["label", "widget", "unit", "min", "max", "step"]
            .into_iter()
            .all(|k| prior[k] == d[k])
    });
    // No implicit activation, tempo exception, alternate revision, menu
    // or saved position. Compare the full saved object and working domain.
    (reviewed
        && d["widget"] == 1
        && native["product"].is_null()
        && object.as_str()?.ends_with("-obj")
        && base.sections["native_controls"][name]["codes"] == json!([native["code"]])
        && ctl["object"] == *object
        && ctl["saved"] == *object
        && ctl["kind"] == "float"
        && shown["kind"] == "number"
        && shown["requires"].is_null()
        && shown["step"].is_null()
        && shown["min"].as_f64()? == low
        && shown["max"].as_f64()? == high
        && f64::from(low as f32) == low
        && f64::from(high as f32) == high
        && d["unit"] == shown["unit"].as_str().unwrap_or("raw")
        && (if integer {
            d["step"] == 1
        } else {
            d["step"].is_null()
        })
        && !base.sections["activation"].as_array()?.iter().any(|a| {
            a["algorithm"] == name && (a["selector"] == label || a["controls"].get(label).is_some())
        }))
    .then_some(())
}

fn case(inventory: &Inventory, base: &DeviceProfile, d: &Value, object: &Value, op: &str) -> Value {
    let compatible = compatible(base, d, object).is_some();
    let proof = inventory.rows.iter().find(|r| {
        r.kind == "h90_knob"
            && d["algorithm"] == r.model
            && d["label"] == r.control
            && r.evidence["index"] == d["index"]
            && r.stages.live == Supported
            && r.stages.reverse == Supported
            && r.evidence["exercise_replayed"] == true
            && r.evidence["mode"] == "float"
            && r.evidence["min"].as_f64() == d["min"].as_f64()
            && r.evidence["max"].as_f64() == d["max"].as_f64()
            && r.evidence["step"].as_f64() == d["step"].as_f64()
            && r.evidence["unit"] == d["unit"]
            && r.evidence["activation"].is_null()
            && r.evidence["assignment_count"].as_u64().unwrap_or(0) == 0
            && r.evidence["dependent_label"].is_null()
            && r.evidence["save_restriction"].is_null()
            && r.evidence["allowed_values"].is_null()
            && r.evidence["save_probe"] == "native_roundtrip"
    });
    json!({"operation":op,"algorithm":d["algorithm"],"index":d["index"],"control":d["label"],
        "passed":compatible && proof.is_some(),"example":proof.map(|r|&r.id),
        "reason":if !compatible {"incompatible_binding"}else if proof.is_none(){"needs_reversal_and_native_probe"}else{"reversal_and_native_probe"}})
}

pub(super) fn check(
    inventory: &Inventory,
    base: &DeviceProfile,
    remaining: &mut DeviceProfile,
    cases: &mut Vec<Value>,
) -> Result<()> {
    let previous = base.sections["domains"]
        .as_array()
        .context("missing H90 domains")?;
    let current = remaining
        .sections
        .get_mut("domains")
        .unwrap()
        .as_array_mut()
        .unwrap();
    current.retain(|d| {
        if previous
            .iter()
            .any(|v| v["algorithm"] == d["algorithm"] && v["index"] == d["index"])
        {
            return true;
        }
        let name = d["algorithm"].as_str().unwrap_or_default();
        let label = d["label"].as_str().unwrap_or_default();
        let object = &base.sections["native_controls"][name]["objects"][label];
        cases.push(case(inventory, base, d, object, "working_float"));
        false
    });
    for (name, profile) in remaining
        .sections
        .get_mut("native_controls")
        .unwrap()
        .as_object_mut()
        .unwrap()
    {
        let Some(map) = profile.get_mut("objects").and_then(Value::as_object_mut) else {
            continue;
        };
        let saved = &base.sections["native_controls"][name]["objects"];
        map.retain(|label, object| {
            if saved.get(label).is_some() {
                return true;
            }
            let Some(d) = previous
                .iter()
                .find(|v| v["algorithm"] == name.as_str() && v["label"] == label.as_str())
            else {
                return true;
            };
            cases.push(case(inventory, base, d, object, "native_float"));
            false
        });
    }
    Ok(())
}
