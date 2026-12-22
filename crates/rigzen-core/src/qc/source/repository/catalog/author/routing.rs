//! Routing clues in a declaration are independent of a working grid. Never
//! normalize a dynamic sidechain label against the catalog's menu length.
use super::*;

impl Catalog {
    pub(in crate::qc) fn sidechain_sources(&self, id: u32) -> Option<Vec<&str>> {
        self.sidechain_control(id).map(|(_, labels)| labels)
    }

    pub(in crate::qc) fn sidechain_control(&self, id: u32) -> Option<(usize, Vec<&str>)> {
        let index = &self.0.definitions;
        let model = index.models.get(&id)?;
        let raw = model.metadata.get("sidechain")?;
        let i = raw.parse::<usize>().ok()?;
        let fields = index.layout(id, &mut vec![]).ok()?;
        let p = fields.get(i)?;
        let get = |k: &str| p.fields.get(k).map(String::as_str);
        if self.0.firmware != crate::firmware::COROS
            || i.to_string() != *raw
            || p.kind != "comboBox"
            || get("dynamic") != Some("true")
            || !visible(get("hidden"))
            || get("min") != Some("0")
        {
            return None;
        }
        let labels = get("stepNames")?.split(',').collect::<Vec<_>>();
        ((2..=46).contains(&labels.len())
            && labels[0] == "Off"
            && labels[1] == "Follow Input"
            && labels
                .iter()
                .all(|s| !s.is_empty() && s.trim() == *s && s.len() <= 128)
            && labels.iter().collect::<BTreeSet<_>>().len() == labels.len()
            && get("steps")?.parse::<usize>().ok()? == labels.len()
            && get("max")?.parse::<usize>().ok()? == labels.len() - 1)
            .then_some((i, labels))
    }

    /// Full-size 4.1.0 (category 13). An unknown ID or renamed declaration
    /// stays unresolved. A send and a return are distinct physical jacks.
    pub(in crate::qc) fn external_jacks(
        id: u32,
        name: &str,
    ) -> Option<(&'static [u8], &'static [u8])> {
        RULES.external_jacks(id, name)
    }

    pub(in crate::qc::source::repository::catalog) fn describe_routing(
        &self,
        row: &mut Value,
        id: u32,
        detail: bool,
    ) {
        let Some(m) = self.0.definitions.models.get(&id) else {
            return;
        };
        if self.0.firmware != crate::firmware::COROS {
            return;
        }
        if m.category == 13
            && let Some((sends, returns)) = Self::external_jacks(id, &m.name)
        {
            row["external_io"] = json!({"sends":sends, "returns":returns, "wiring_verified":false});
        }
        if m.metadata.contains_key("sidechain") {
            let choices = self.sidechain_sources(id);
            row["sidechain"] = json!({
                "offline_authoring":choices.is_some() && self.classify(id).is_ok_and(|spec| spec.role == Role::Cell),
                "connected_edit":false, "dynamic_menu_verified":false,
                "requires":"actual grid menu and verified source and sink flags"
            });
            if row["sidechain"]["offline_authoring"] == true
                && let Some(scope) = crate::tone::catalog_session::sidechain_scope(self, id)
            {
                row["sidechain"]["connected_edit"] = true.into();
                row["sidechain"]["connected_scope"] = scope;
            }
            if detail {
                row["sidechain"]["declared_sources"] = json!(choices);
            }
        }
    }
}
