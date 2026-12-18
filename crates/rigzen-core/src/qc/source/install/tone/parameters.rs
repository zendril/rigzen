//! Musical values at the boundary of an authored QC tone. Neither a
//! display label nor a catalog default is a working observation.
use super::*;
use crate::qc::catalog::Scale;

#[cfg(test)]
mod tests;

// The target archive projection only retains a subset of model metadata.
// Never treat the absence of a field here as proof about a real target.
pub(super) fn catalog_limits() -> Value {
    json!({"point_tables_verified":false,"dynamic_behavior_verified":false,
        "numeric_entry_steps_verified":false,"device_rounding_verified":false,
        "insertion_values_observed":false})
}

pub(super) fn describe(
    field: &mut Value,
    control: &models::Control,
    index: usize,
    target: Option<&Value>,
) {
    let author = field["shared"] == true || field["scenes"] == true;
    let input = match control.domain {
        Domain::Continuous { .. } if author => Some("number"),
        Domain::Switch { .. } if author => Some("boolean"),
        Domain::Mic if author => Some("factory_selector"),
        _ => None,
    };
    // This is the scope of the exact key. A cabinet's separately named
    // working_level, when present, has its own interval and permissions.
    let session = match target {
        _ if !author => "unsupported",
        None => "requires_catalog",
        Some(t) if t["status"] == "checked_declarations" => "requires_session_checks",
        Some(_) => "blocked_by_catalog",
    };
    field["access"] = json!({
        "inspect": if matches!(control.domain, Domain::Native{..}) { "native" } else { "display" },
        "author":input, "tone_session":session,
        "direct_edit":{"shared":control.live(false),"scenes":control.live(true)}
    });
    let Some(target) = target else { return };
    let declaration = &target["controls"][index];
    if declaration.is_null() {
        field["catalog_status"] = "unavailable".into();
        field["catalog_default_status"] = "unavailable".into();
        return;
    }
    for key in [
        "status",
        "conflict",
        "default",
        "default_value",
        "default_status",
        "resolved_constants",
        "symbolic_tokens",
    ] {
        field[format!("catalog_{key}")] = declaration[key].clone();
    }
}

pub(super) fn validate_number(at: &str, key: &str, scale: Scale<'_>, x: &Value) -> Result<()> {
    // The caller already resolved the exact unit-bearing key and mode.
    // Do not interpret a string, a step count or a normalized knob position.
    ensure!(
        x.as_f64().is_some_and(|v| scale.accepts(v, scale.unit)),
        "{at} {key} requires a number in {}..={} {}{}",
        scale.min,
        scale.max,
        scale.unit,
        scale
            .step_size
            .map(|s| format!(" in steps of {s}"))
            .unwrap_or_default()
    );
    Ok(())
}

/// Only normalize exact whole numbers. Fractional input, even if it
/// rounds to the same f32 as a shorter number, remains the player's intent.
pub(super) fn canonicalize(doc: &mut Document) {
    fn number(value: &mut Value) {
        if value.is_f64()
            && let Some(x) = value.as_f64()
            && x.fract() == 0.
            && x.abs() <= (1_u64 << 53) as f64
        {
            *value = (x as i64).into();
        }
    }

    for controls in doc
        .blocks
        .values_mut()
        .map(|block| &mut block.controls)
        .chain(doc.lanes.values_mut())
    {
        for value in controls.values_mut() {
            match value {
                Value::Object(table) => table.values_mut().for_each(number),
                scalar => number(scalar),
            }
        }
    }
}
