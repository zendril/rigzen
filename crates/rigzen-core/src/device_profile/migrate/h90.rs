use super::*;
use crate::h90::tone;

fn aliases(control: &Value) -> Result<[String; 3]> {
    let name = text(control, "name")?;
    let key = text(control, "key")?;
    let label = match text(control, "unit")? {
        "raw" | "" => format!("{name} [{key}]"),
        unit => format!("{name} ({unit}) [{key}]"),
    };
    Ok([name.into(), key.into(), label])
}

// Controls and controller assignments accept the same three spellings.
// Track the stable native key as well as the presentation in the file.
fn labels(source: &[Value], dest: &[Value]) -> Result<(Renames, Renames)> {
    ensure!(source.len() == dest.len(), "H90 control count changed");
    let mut aliases_by_key = Renames::new();
    let mut renames = Renames::new();
    for (a, b) in source.iter().zip(dest) {
        ensure!(
            except(a, &["name"]) == except(b, &["name"]),
            "unsupported H90 domain or key change for {}",
            a["name"]
        );
        for (old, new) in aliases(a)?.into_iter().zip(aliases(b)?) {
            let key = text(a, "key")?;
            ensure!(
                aliases_by_key
                    .insert(old.clone(), key.into())
                    .is_none_or(|k| k == key),
                "ambiguous H90 spelling {old}"
            );
            if old != new {
                renames.insert(old, new);
            }
        }
    }
    Ok((aliases_by_key, renames))
}

fn pin(
    changes: &mut Vec<Value>,
    parent: &mut Value,
    at: &str,
    table: &str,
    name: &str,
    explicit: bool,
    defaults: (&Value, &Value),
) -> Result<()> {
    let (old, new) = defaults;
    ensure!(
        explicit || !old.is_null(),
        "supply {at}.{name} explicitly in the source"
    );
    if old == new {
        return Ok(());
    }
    if !explicit {
        ensure!(
            parent.is_object() && (parent[table].is_null() || parent[table].is_object()),
            "invalid {at}.{table}"
        );
        parent[table][name] = old.clone();
    }
    changes.push(
        json!({"kind":if explicit {"explicit_override"} else {"preserve_default"},
        "at":at,"table":table,"control":name,"old_default":old,"new_default":new}),
    );
    Ok(())
}

fn settings(plan: &mut Migration<'_>, doc: &mut Value) -> Result<()> {
    let base = rows(&plan.active, "settings")?;
    for book in [plan.from, plan.to] {
        ensure!(
            rows(book, "settings")?.len() == base.len(),
            "H90 property count changed"
        );
    }
    for field in base {
        let property = |book| find(book, "settings", "key", &field["key"]);
        let a = property(plan.from)?;
        let b = property(plan.to)?;
        let domain = |f: &Value| except(f, &["default"]);
        ensure!(
            domain(a) == domain(field) && domain(b) == domain(field),
            "H90 property domain changed for {}",
            field["key"]
        );
        let key = text(field, "key")?;
        let defaults = (&a["default"], &b["default"]);
        if field.get("program").is_some() {
            let explicit = doc["program"].get(key).is_some();
            pin(
                &mut plan.changes,
                doc,
                "program",
                "program",
                key,
                explicit,
                defaults,
            )?;
        }
        if field.get("side").is_some() {
            for side in ["a", "b"] {
                if let Some(bank) = doc.get_mut(side) {
                    let explicit = bank["settings"].get(key).is_some();
                    pin(
                        &mut plan.changes,
                        bank,
                        side,
                        "settings",
                        key,
                        explicit,
                        defaults,
                    )?;
                } else {
                    ensure!(
                        defaults.0 == defaults.1,
                        "cannot preserve changed {key} on implicit H90 Thru"
                    );
                }
            }
        }
    }
    Ok(())
}

fn bank(
    plan: &mut Migration<'_>,
    side: &str,
    candidate: &mut Value,
    checked: &mut Value,
    program: bool,
) -> Result<()> {
    let key = candidate["algorithm"].clone();
    let target = plan.target(&key);
    let old = find(plan.from, "algorithms", "name", &key)?;
    let new = find(plan.to, "algorithms", "name", &target)?;
    let active = find(&plan.active, "algorithms", "code", &old["code"])?;
    let shape = |m: &Value| {
        let mut layout = except(m, &["name", "controls", "initial"]);
        // A fresh candidate intentionally drops historical test points.
        if let Some(trial) = layout.get_mut("working_mix_trial") {
            *trial = except(trial, &["verified_percent"]);
        }
        layout
    };
    ensure!(
        shape(old) == shape(active) && shape(new) == shape(active),
        "H90 algorithm identity, assignments or operation changed on {side}"
    );
    let source = rows(old, "controls")?;
    let dest = rows(new, "controls")?;
    let (aliases, renames) = labels(source, dest)?;
    let (target_aliases, projection) = labels(dest, rows(active, "controls")?)?;
    let mut explicit = BTreeSet::new();
    for table in ["controls", "assignments"] {
        if let Some(values) = candidate.get_mut(table) {
            let mut seen = BTreeSet::new();
            for name in values.as_object().context("expected H90 settings")?.keys() {
                let native = aliases
                    .get(name)
                    .with_context(|| format!("unknown H90 {side}.{name}"))?;
                ensure!(seen.insert(native.as_str()), "duplicate H90 {side}.{name}");
                ensure!(
                    target_aliases.get(renames.get(name).unwrap_or(name)) == Some(native),
                    "ambiguous H90 target {side}.{name}"
                );
            }
            if table == "controls" {
                explicit = seen;
            }
            rename(values, &renames)?;
        }
    }
    // Working requests and drafts contain partial overrides. They must
    // never acquire settings from an unrelated starting program.
    if program {
        for field in dest {
            let native = text(field, "key")?;
            pin(
                &mut plan.changes,
                candidate,
                side,
                "controls",
                text(field, "name")?,
                explicit.contains(native),
                (&old["initial"][native], &new["initial"][native]),
            )?;
        }
    }
    candidate["algorithm"] = target.clone();
    *checked = candidate.clone();
    checked["algorithm"] = active["name"].clone();
    for table in ["controls", "assignments"] {
        if let Some(values) = checked.get_mut(table) {
            rename(values, &projection)?;
        }
    }
    let names = source
        .iter()
        .zip(dest)
        .filter(|(a, b)| a["name"] != b["name"])
        .map(|(a, b)| Ok((text(a, "name")?.to_owned(), text(b, "name")?.to_owned())))
        .collect::<Result<_>>()?;
    plan.approve(side, &key, &key, &target, &names)
}

fn pair<'a>(book: &'a Value, doc: &Value, program: bool) -> Result<&'a Value> {
    let effects = json!([
        doc["a"]["algorithm"],
        doc["b"].get("algorithm").unwrap_or(&book["thru"]["name"])
    ]);
    let layout = find(book, "layouts", "effects", &effects)?;
    if program {
        let routing = doc.get("routing").cloned().unwrap_or(json!("series"));
        ensure!(
            rows(layout, "create")?.contains(&routing),
            "unsupported H90 routing"
        );
    }
    Ok(&layout["recipe"])
}

fn display(name: &str, from: &DeviceProfile, to: &DeviceProfile) -> Result<()> {
    let mut known = false;
    for key in ["display", "display_objects", "display_working"] {
        let active: Value = serde_json::from_str(section("h90", key))?;
        let a = from
            .sections
            .get(key)
            .context("missing H90 display section")?;
        let b = to
            .sections
            .get(key)
            .context("missing H90 display section")?;
        ensure!(
            a[name] == active[name] && b[name] == active[name],
            "H90 draft domains changed for {name}"
        );
        known |= active.get(name).is_some();
    }
    ensure!(known, "missing H90 draft profile for {name}");
    Ok(())
}

pub(super) fn migrate(
    plan: &mut Migration<'_>,
    doc: &mut Value,
    from: &DeviceProfile,
    to: &DeviceProfile,
) -> Result<&'static str> {
    let operation = match (
        text(doc, "format")?,
        doc.get("mode").and_then(Value::as_str).unwrap_or("program"),
    ) {
        ("rigzen.h90", "program") => "h90_program",
        ("rigzen.h90", "working") => "h90_working",
        ("rigzen.h90.draft", "program") => "h90_draft",
        _ => anyhow::bail!("expected an editable H90 definition"),
    };
    let program = operation == "h90_program";
    let draft = operation == "h90_draft";
    ensure!(
        plan.from["thru"] == plan.active["thru"] && plan.to["thru"] == plan.active["thru"],
        "H90 Thru changed"
    );
    if operation != "h90_working" {
        settings(plan, doc)?;
    }
    let mut checked = doc.clone();
    let original = (!draft)
        .then(|| pair(plan.from, doc, program))
        .transpose()?;
    for side in ["a", "b"] {
        let Some(candidate) = doc.get_mut(side) else {
            continue;
        };
        let name = text(candidate, "algorithm")?;
        if draft
            && !rows(plan.from, "algorithms")?
                .iter()
                .any(|a| a["name"] == name)
        {
            ensure!(
                !rows(plan.to, "algorithms")?
                    .iter()
                    .any(|a| a["name"] == name),
                "H90 draft type changed"
            );
            display(name, from, to)?;
        } else {
            bank(plan, side, candidate, &mut checked[side], program)?;
        }
    }
    let bytes = serde_json::to_vec(&checked)?;
    if let Some(source) = original {
        ensure!(
            *source == *pair(plan.to, doc, program)?
                && *source == *pair(&plan.active, &checked, program)?,
            "H90 layout changed"
        );
        tone::Tone::parse(&bytes)?;
    } else {
        tone::draft(&bytes, None, None, false)?;
    }
    Ok(operation)
}
