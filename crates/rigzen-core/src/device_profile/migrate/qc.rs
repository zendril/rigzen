use super::*;
use crate::tone::{Draft, Tone};

fn layout<'a>(book: &'a Value, model: &Value) -> Result<&'a [Value]> {
    rows(find(book, "layouts", "id", &model["layout"])?, "controls")
}

fn model(book: &Value, id: u32) -> Option<&Value> {
    book["models"].as_array()?.iter().find(|m| m["id"] == id)
}

fn id(key: &Value) -> Result<u32> {
    serde_json::from_value(key.clone()).context("expected QC model ID")
}

// The offline compiler owns lanes, routing and constants. An ID from a
// catalog must not shadow a changed or removed registered model either.
fn compatible(active: &Value, profile: &Value, id: u32) -> Result<()> {
    match (model(active, id), model(profile, id)) {
        (None, None) => Ok(()),
        (Some(a), Some(b))
            if except(a, &["readback"]) == except(b, &["readback"])
                && layout(active, a)? == layout(profile, b)? =>
        {
            Ok(())
        }
        _ => anyhow::bail!("unsupported QC registry change for model {id}"),
    }
}

fn routes(plan: &Migration<'_>, catalogs: Option<&(Catalog, Catalog)>) -> Result<()> {
    let diff = catalogs.map(|(a, b)| a.diff(b)).transpose()?;
    for profile in [plan.from, plan.to] {
        for field in ["constants", "tempo"] {
            ensure!(
                profile[field] == plan.active[field],
                "unsupported QC {field} change"
            );
        }
        for lane in rows(&plan.active, "models")?
            .iter()
            .filter(|m| m["role"] != "cell")
        {
            let id = id(&lane["id"])?;
            compatible(&plan.active, profile, id)?;
            if let Some(diff) = &diff {
                ensure!(
                    diff["changed"].get(id.to_string()).is_none()
                        && ["added", "removed", "unresolved_common_layouts"]
                            .iter()
                            .all(|key| diff[key]
                                .as_array()
                                .is_some_and(|v| !v.contains(&lane["id"]))),
                    "QC routing or lane declaration changed for model {id}"
                );
            }
        }
    }
    Ok(())
}

// Use the compiler's exact unit and index suffix. If the grouping of
// duplicate names changed, an index must not be guessed from the label.
fn keys(fields: &[Value], base: &[Value], published: &[Value]) -> Result<Vec<String>> {
    ensure!(
        fields.len() == base.len() && base.len() == published.len(),
        "QC control count changed"
    );
    let mut used = BTreeSet::new();
    fields
        .iter()
        .zip(base)
        .zip(published)
        .map(|((field, active), public)| {
            let name = text(field, "name")?;
            let original = text(active, "name")?;
            let suffix = text(public, "key")?
                .strip_prefix(original)
                .context("unknown QC key")?;
            ensure!(
                except(field, &["name"]) == except(active, &["name"])
                    && (name == original || field["build"] == true)
                    && fields.iter().filter(|p| p["name"] == name).count()
                        == base.iter().filter(|p| p["name"] == original).count(),
                "unsupported QC control or domain change for {name}"
            );
            let key = format!("{name}{suffix}");
            ensure!(used.insert(key.clone()), "ambiguous QC key {key}");
            Ok(key)
        })
        .collect()
}

fn standalone(
    plan: &mut Migration<'_>,
    at: &str,
    block: &mut Value,
    checked: &mut Value,
) -> Result<()> {
    let key = block["id"].clone();
    let target = plan.target(&key);
    let a = find(plan.from, "models", "id", &key)?;
    let b = find(plan.to, "models", "id", &target)?;
    let active = model(&plan.active, id(&key)?)
        .or(model(&plan.active, id(&target)?))
        .context("QC model lacks a supported compiler layout")?;
    let identity = |m: &Value| except(m, &["id", "layout", "name", "readback"]);
    ensure!(
        active["role"] == "cell"
            && identity(a) == identity(active)
            && identity(b) == identity(active),
        "unsupported QC model change at {at}"
    );
    let base = layout(&plan.active, active)?;
    let published = crate::tone::discover(Some(id(&active["id"])?), None)?;
    let fields = rows(&published["models"][0], "controls")?;
    let before = keys(layout(plan.from, a)?, base, fields)?;
    let after = keys(layout(plan.to, b)?, base, fields)?;
    let names = |dest: Vec<String>| -> Renames {
        before
            .iter()
            .cloned()
            .zip(dest)
            .filter(|(a, b)| a != b)
            .collect()
    };
    let renames = names(after);
    let projection = names(keys(base, base, fields)?);
    checked["id"] = active["id"].clone();
    if let Some(field) = checked.get_mut("model") {
        ensure!(*field == a["name"], "wrong source QC model at {at}");
        *field = active["name"].clone();
        block["model"] = b["name"].clone();
    }
    if let Some(values) = checked.get_mut("controls") {
        rename(values, &projection)?;
        rename(&mut block["controls"], &renames)?;
    }
    block["id"] = target;
    plan.approve(at, &key, &a["name"], &b["name"], &renames)
}

fn catalog_block(
    plan: &mut Migration<'_>,
    at: &str,
    block: &mut Value,
    pair: &(Catalog, Catalog),
) -> Result<()> {
    let key = block["id"].clone();
    let target = plan.target(&key);
    compatible(&plan.active, plan.from, id(&key)?)?;
    compatible(&plan.active, plan.to, id(&target)?)?;
    let a = pair.0.migration_model(id(&key)?)?;
    let b = pair.1.migration_model(id(&target)?)?;
    let identity = |m: &Value| except(m, &["id", "model", "parameters", "controls"]);
    ensure!(
        identity(&a) == identity(&b),
        "QC catalog dependencies or role changed at {at}"
    );

    // Require all effective declarations, including hidden and inherited
    // parameters. A display-key rename cannot change a mode or unit.
    let (old, new) = (rows(&a, "parameters")?, rows(&b, "parameters")?);
    let (source, dest) = (rows(&a, "controls")?, rows(&b, "controls")?);
    ensure!(
        old.len() == new.len() && source.len() == dest.len(),
        "QC catalog layout changed at {at}"
    );
    let mut renames = Renames::new();
    for (left, right) in source.iter().zip(dest) {
        let shape = |field: &Value| except(field, &["key", "catalog_default"]);
        ensure!(
            shape(left) == shape(right),
            "QC control domain or dependency changed at {at}.{}",
            left["key"]
        );
        if left["key"] != right["key"] {
            renames.insert(text(left, "key")?.into(), text(right, "key")?.into());
        }
    }
    for (i, (p, q)) in old
        .iter()
        .zip(new)
        .enumerate()
        .filter(|(_, pair)| pair.0 != pair.1)
    {
        let field = source
            .iter()
            .find(|c| c["index"] == i)
            .with_context(|| format!("protected QC declaration changed at {at} index {i}"))?;
        let label = text(field, "key")?;
        ensure!(
            except(p, &["name", "default"]) == except(q, &["name", "default"])
                && (p["name"] == q["name"] || renames.contains_key(label)),
            "unsupported QC declaration change at {at}.{label}"
        );
        if p["default"] != q["default"] {
            // Catalog defaults are not insertion observations. Never turn
            // them into requests, even for one omitted scene.
            let request = &block["controls"][label];
            ensure!(
                !request.is_null() && request.as_object().is_none_or(|map| map.len() == 8),
                "changed inherited QC default at {at}.{label}, specify every scene or a shared value"
            );
            plan.changes
                .push(json!({"kind":"explicit_override","at":at,"control":label,
                "old_default":p["default"],"new_default":q["default"]}));
        }
    }
    plan.approve(at, &key, &a["model"], &b["model"], &renames)?;
    block["id"] = target;
    if block.get("model").is_some() {
        block["model"] = b["model"].clone();
    }
    if let Some(values) = block.get_mut("controls") {
        rename(values, &renames)?;
    }
    Ok(())
}

pub(super) fn migrate(
    plan: &mut Migration<'_>,
    doc: &mut Value,
    catalogs: Option<&(Catalog, Catalog)>,
) -> Result<&'static str> {
    routes(plan, catalogs)?;
    let mut checked = doc.clone();
    if let Some((source, _)) = catalogs {
        Draft::validate_migration(&serde_json::to_vec(doc)?, source)?;
    }
    for (at, block) in doc
        .get_mut("blocks")
        .and_then(Value::as_object_mut)
        .context("expected QC blocks")?
    {
        if let Some(pair) = catalogs {
            catalog_block(plan, at, block, pair)?;
        } else {
            standalone(plan, at, block, &mut checked["blocks"][at])?;
        }
    }
    if let Some((_, dest)) = catalogs {
        if doc["catalog_sha256"] != dest.draft_sha() {
            plan.changes.push(
                json!({"kind":"catalog","before":doc["catalog_sha256"],"after":dest.draft_sha()}),
            );
            doc["catalog_sha256"] = dest.draft_sha().into();
        }
        Draft::validate_migration(&serde_json::to_vec(doc)?, dest)?;
        Ok("qc_catalog_draft")
    } else {
        // Both profiles were projected onto the same verified layout,
        // including every control, condition, role and routing declaration.
        Tone::parse(&serde_json::to_vec(&checked)?)?;
        Ok("qc_tone")
    }
}
