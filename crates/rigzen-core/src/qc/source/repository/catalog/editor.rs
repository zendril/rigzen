//! Compare names against the checked catalog. No change to model permissions.
use super::*;

impl Catalog {
    /// Multiple documents may describe the same plugin family. A candidate
    /// needs a unique association in both directions across the entire input.
    pub fn editor_evidence(
        &self,
        editor_version: &str,
        documents: &[(String, BTreeSet<String>)],
    ) -> Result<Value> {
        ensure!(version(editor_version), "expected an exact editor release");
        ensure!(
            (1..=256).contains(&documents.len()),
            "invalid mapping count"
        );
        let mut groups = BTreeMap::<_, BTreeSet<_>>::new();
        for (slug, names) in documents {
            ensure!(
                (1..=64).contains(&slug.len())
                    && slug
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
                    && !names.is_empty(),
                "invalid editor mapping"
            );
            groups.entry(slug).or_default().extend(names.iter());
        }
        let mut index = BTreeMap::<_, Vec<_>>::new();
        for (&id, model) in &self.0.definitions.models {
            index
                .entry(&model.name)
                .or_default()
                .push((id, model.plugin, model.sku));
        }
        let mut associations = BTreeMap::<u32, usize>::new();
        let mut rows = Vec::new();
        for (slug, names) in groups {
            let mut evidence = BTreeMap::<_, Vec<_>>::new();
            let (mut missing, mut ambiguous, mut untagged) = (0, 0, 0);
            for name in &names {
                match index.get(name).map(Vec::as_slice) {
                    None => missing += 1,
                    Some([(_, None, _)]) => untagged += 1,
                    Some([(id, Some(plugin), sku)]) => {
                        evidence
                            .entry(*plugin)
                            .or_default()
                            .push(json!({"id":id,"sku":sku}));
                    }
                    _ => ambiguous += 1,
                }
            }
            for id in evidence.keys() {
                *associations.entry(*id).or_default() += 1;
            }
            let candidate = evidence
                .keys()
                .copied()
                .next()
                .filter(|_| evidence.len() == 1);
            rows.push((
                candidate,
                json!({"mapping":slug,"distinct_names":names.len(),
                "missing":missing,"ambiguous":ambiguous,"without_direct_plugin":untagged,
                "exact_name_evidence":evidence}),
            ));
        }
        let families: Vec<_> = rows
            .into_iter()
            .map(|(candidate, mut row)| {
                row["candidate_plugin_id"] = json!(candidate.filter(|id| associations[id] == 1));
                row
            })
            .collect();
        Ok(json!({"format":"rigzen.qc-editor-evidence","version":1,
            "editor_version":editor_version,"coros":self.0.firmware,"catalog_sha256":self.0.sha256,
            "mapping_documents":documents.len(),"families":families,
            "ownership_verified":false,"device_write_allowed":false}))
    }
}
