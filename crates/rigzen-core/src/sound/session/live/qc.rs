//! Convert only the supported addresses of a *complete* QC definition
//! back to ordinary tone edits. Rebuild every field before device access.
use super::*;

pub(super) fn changes(key: &Key, base: &Doc, desired: &Doc) -> Result<Vec<Adjustment>> {
    if base.same(desired) {
        return Ok(vec![]);
    }
    // Compare at native precision, but feed the player's original decimal
    // to the working editor (the normalized readback may have more digits).
    let Configuration::Resolved(source) = &desired.sound.configuration else {
        anyhow::bail!("expected a resolved QC grid")
    };
    let grid = source.qc.clone().context("missing independent QC grid")?;
    let authored = serde_json::to_value(crate::qc::source::author::Preset::take(grid)?)?;
    let mut edits = Vec::new();
    for (path, change) in diff(&base.fields, &desired.fields) {
        let parts = path.split('/').skip(1).collect::<Vec<_>>();
        let unsupported = || anyhow::anyhow!("unsupported live QC difference at {path}");
        let (at, control, scope) = match parts.as_slice() {
            ["blocks", at, "controls", key, scope @ ..] => (at.to_string(), *key, scope),
            ["blocks", at, "bypass", scope @ ..] => (at.to_string(), "bypass", scope),
            [
                "rows",
                row,
                lane @ ("input" | "output" | "mixer"),
                "controls",
                key,
                scope @ ..,
            ] => (
                format!("R{}.{lane}", row.parse::<usize>()? + 1),
                *key,
                scope,
            ),
            _ => return Err(unsupported()),
        };
        let mut add = |scene, value: &Value| {
            edits.push(Adjustment {
                at: at.clone(),
                control: control.replace("~1", "/").replace("~0", "~"),
                value: value.clone(),
                scene,
            });
        };
        let value = authored.pointer(&path).ok_or_else(unsupported)?;
        match scope {
            [] if !change.from.is_object() && value.is_object() => {
                // Promoting a shared value to a scene table must not
                // replace any other scene by omission.
                for scene in 'A'..='H' {
                    add(
                        Some(scene),
                        value.get(scene.to_string()).ok_or_else(unsupported)?,
                    );
                }
            }
            [] => add(None, value),
            [letter] => add(Some(letter.parse()?), value),
            _ => return Err(unsupported()),
        }
    }
    ensure!(
        base.adjust(key, &edits)?.same(desired),
        "live QC settings cannot reproduce the complete requested definition"
    );
    Ok(edits)
}
