//! Routing clues in a declaration are independent of a working grid. Never
//! normalize a dynamic sidechain label against the catalog's menu length.
use super::*;

impl Catalog {
    pub(in crate::qc) fn sidechain_grid(&self, id: u32) -> Option<[u8; 32]> {
        self.6.sidechains.get(&id).copied()
    }

    pub(in crate::qc) fn record_sidechain_grid(&mut self, id: u32, grid: [u8; 32]) -> Result<()> {
        ensure!(
            self.sidechain_grid(id).is_none_or(|prior| prior == grid),
            "conflicting QC sidechain qualification grids"
        );
        self.6.sidechains.insert(id, grid);
        Ok(())
    }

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

    /// An identical label alone cannot establish that another model
    /// accepts this selector. Match the complete declared parameter
    /// including its type, default, dynamic menu, limits and other fields.
    pub(in crate::qc) fn matching_source_selector(&self, id: u32, reference: u32) -> Option<usize> {
        let (index, _) = self.sidechain_control(id)?;
        let (anchor, _) = self.sidechain_control(reference)?;
        let definitions = &self.0.definitions;
        let actual = definitions.layout(id, &mut vec![]).ok()?;
        let reference = definitions.layout(reference, &mut vec![]).ok()?;
        let field = *actual.get(index)?;
        (anchor == 6
            && field.name == "SOURCE"
            && field.default.as_deref() == Some("0")
            && field == *reference.get(anchor)?)
        .then_some(index)
    }

    // Qualification is narrower than ordinary SOURCE discovery. Require
    // the full fixed firmware declaration, this unit's insertion evidence
    // and the specific companion field where one is declared.
    pub(in crate::qc) fn check_trial_sidechain(
        &self,
        id: u32,
        index: usize,
        name: &str,
        display: Option<&str>,
        mono: bool,
    ) -> Result<()> {
        let fields = self.0.definitions.layout(id, &mut vec![])?;
        let p = fields.get(index).context("missing trial sidechain")?;
        let (at, labels) = self
            .sidechain_control(id)
            .context("not a declared QC sidechain")?;
        let fixed = "Off,Follow Input,In 1,In 2,In 1/2,Ret 1,Ret 2,Ret 1/2,USB 5,USB 6,USB 7,USB 8,USB 5/6,USB 7/8";
        let mut expected = vec![fixed.to_owned()];
        expected.extend((0..31).map(|n| format!("R{}C{}", n / 8 + 1, n % 8 + 1)));
        let mut properties = BTreeMap::from([
            ("dynamic".to_owned(), "true".to_owned()),
            ("max".into(), "44".into()),
            ("min".into(), "0".into()),
            ("steps".into(), "45".into()),
            ("stepNames".into(), expected.join(",")),
        ]);
        if let Some(pos) = display {
            properties.insert("displayPos".into(), pos.into());
            properties.insert("expAssignable".into(), "false".into());
        }
        let model = &self.0.definitions.models[&id];
        ensure!(
            at == index
                && labels.len() == 45
                && p.name == name
                && p.default.as_deref() == Some("0")
                && p.fields == properties
                && p.replace.is_none()
                && model.metadata.len() == if mono { 2 } else { 1 }
                && model.metadata.get("sidechain_in").map(String::as_str) == mono.then_some("5")
                && self
                    .1
                    .get(&id)
                    .is_some_and(|m| m.bypass || !m.settings.is_empty())
                && self.2.is_some(),
            "QC sidechain declaration changed or this unit is missing the model trial"
        );
        if mono {
            let input = fields.get(5).context("missing Doubler INPUT")?;
            ensure!(
                input.name == "INPUT"
                    && input.kind == "switch"
                    && input.default.as_deref() == Some("1")
                    && input.replace.is_none()
                    && input.fields
                        == BTreeMap::from([
                            ("max".into(), "2".into()),
                            ("min".into(), "0".into()),
                            ("stepNames".into(), "Left,Mono,Right".into()),
                            ("steps".into(), "3".into())
                        ]),
                "unexpected Doubler INPUT declaration"
            );
        }
        Ok(())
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
            if let Some(trial) = crate::tone::catalog_session::sidechain_trial_scope(self, id) {
                row["sidechain"]["qualification"] = trial;
            }
            if detail {
                row["sidechain"]["declared_sources"] = json!(choices);
            }
        }
    }
}
