use super::*;
use crate::qc::source::repository::tests::synthetic_repo;

impl Catalog {
    pub(in crate::qc) fn synthetic_looper_repo() -> Vec<u8> {
        let mut params = String::new();
        for p in layout::reviewed() {
            let mut attrs = p.fields;
            attrs.insert("name".into(), p.name);
            attrs.insert("type".into(), p.kind);
            attrs.insert("defaultValue".into(), p.default.unwrap());
            params.push_str("<Parameter");
            for (k, v) in attrs {
                params.push_str(&format!(r#" {k}="{v}""#));
            }
            params.push_str("/>");
        }
        synthetic_repo(&format!(
            r#"<?xml version="1.0" ?><Models><Category id="27" name="Loopers"><Model id="27000" name="Looper X">{params}</Model></Category></Models>"#
        ))
    }
}

#[test]
fn looper_isolated_trial_requires_every_reviewed_declaration_even_for_neighbors() -> Result<()> {
    let fresh = || Catalog::from_target(&Catalog::synthetic_looper_repo());
    let mut c = fresh()?;
    assert_eq!(c.looper_trial()?.probes.len(), 8);
    assert!(!c.extended_candidates().contains(&ID));
    assert!(c.trial_for_schema(ID, 5)?.probes.is_empty());
    assert!(c.trial_for_schema(ID, 6)?.probes.is_empty());
    c.0.definitions.categories.get_mut(&27).unwrap().name = Some("Other".into());
    assert!(c.looper_trial().is_err());
    for n in 0..14 {
        let mut c = fresh()?;
        let m = c.0.definitions.models.get_mut(&ID).unwrap();
        match n {
            0 => m.name.push(' '),
            1 => m.category = 17,
            2 => m.params.swap(13, 14),
            3 => m.params[21].kind = "switch".into(),
            4 => m.params[18].fields.get_mut("stepNames").unwrap().push(' '),
            5 => m.params[16].default = Some("0".into()),
            6 => m.params[0].fields.clear(),
            7 => m.params[17].name = "PRE ROLL".into(),
            8 => m.params[19].default = Some("1".into()),
            9 => m.params[15]
                .fields
                .get_mut("stepNames")
                .unwrap()
                .clone_from(&"Sync,Free".into()),
            10 => {
                m.params[20]
                    .fields
                    .insert("linkedSceneMode".into(), "0".into());
            }
            11 => {
                m.params.pop();
            }
            12 => m.parent = Some(12),
            _ => {
                m.params[22].fields.insert("dynamic".into(), "true".into());
            }
        }
        assert!(c.looper_trial().is_err(), "accepted layout mutation {n}");
    }
    Ok(())
}
