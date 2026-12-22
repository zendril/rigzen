//! The complete CorOS 4.1.0 declaration accepted by the isolated Looper
//! trial. Protect the hidden commands, routing, clock and neighboring
//! fields as well as the eight menus. A changed table needs a new review.
use super::*;
use crate::qc::source::repository::Parameter;

fn scalar(name: &str, default: &str, fields: &[(&str, &str)]) -> Parameter {
    Parameter {
        name: name.into(),
        kind: "float".into(),
        replace: None,
        default: Some(default.into()),
        fields: fields.iter().map(|&(k, v)| (k.into(), v.into())).collect(),
    }
}

fn menu(name: &str, kind: &str, default: &str, names: &str) -> Parameter {
    let count = names.split(',').count();
    let mut p = scalar(
        name,
        default,
        &[
            ("min", "0"),
            ("max", &(count - 1).to_string()),
            ("steps", &count.to_string()),
            ("stepNames", names),
        ],
    );
    p.kind = kind.into();
    p
}

pub(super) fn reviewed() -> Vec<Parameter> {
    let mut params: Vec<_> = [
        "RECORD OVERDUB",
        "PLAY STOP",
        "UNDO",
        "DUPLICATE",
        "ONE SHOT",
        "HALF SPEED",
        "PUNCH",
        "REVERSE",
    ]
    .map(|name| {
        let mut p = menu(name, "switch", "0", "Off,On");
        p.fields.insert("hidden".into(), "true".into());
        p
    })
    .into();
    for name in ["PLAYBACK LEVEL", "OVERDUB LEVEL"] {
        params.push(scalar(
            name,
            "0",
            &[
                ("min", "-60"),
                ("max", "0"),
                ("min_string", "OFF"),
                ("skew", "3.8018"),
                ("steps", "201"),
                ("units", "dB"),
            ],
        ));
    }
    for (name, default, off) in [
        ("HIGH PASS", "20", "min_string"),
        ("LOW PASS", "20000", "max_string"),
    ] {
        params.push(scalar(
            name,
            default,
            &[
                ("min", "20"),
                ("max", "20000"),
                (off, "OFF"),
                ("showAsInteger", "true"),
                ("skew", "LOG_SKEW"),
                ("steps", "1001"),
                ("units", "Hz"),
            ],
        ));
    }
    params.push(scalar(
        "THRESHOLD",
        "-40.0",
        &[
            ("min", "-60.0"),
            ("max", "0.0"),
            ("min_string", "OFF"),
            ("skew", "1.8018"),
            ("steps", "201"),
            ("units", "dB"),
        ],
    ));
    // Route and clock are reserved positions, outside the configuration
    // menus. Fill the gaps around them in native parameter order.
    let mut menus = RULES.looper_menus.iter();
    for index in 13..23 {
        let mut p = match index {
            17 => menu(
                "ROUTING MODE",
                "rotarySwitch",
                "0",
                "Grid,In 1,In 2,Ret 1,Ret 2,In 1/2,Ret 1/2,Out1,Out2,Out3,Out4,Out1/2,Out3/4,Multi",
            ),
            19 => menu("MIDI CLOCK START", "switch", "0", "OFF,ON"),
            _ => {
                let Some(m) = menus.next().filter(|m| m.index == index) else {
                    return vec![];
                };
                menu(m.name, m.kind, &m.default.to_string(), m.labels)
            }
        };
        if index >= 18 {
            p.fields.insert("expAssignable".into(), "false".into());
        }
        if index == 18 {
            p.fields.insert("units".into(), String::new());
        }
        params.push(p);
    }
    params
}

pub(super) fn require(index: &Index) -> Result<()> {
    let model = index.models.get(&ID).context("missing Looper X")?;
    ensure!(
        model.category == 27
            && model.name == "Looper X"
            && index
                .categories
                .get(&27)
                .is_some_and(|c| c.name.as_deref() == Some("Loopers") && c.hidden.is_none())
            && model.metadata.is_empty()
            && model.parent.is_none()
            && model.plugin.is_none()
            && model.sku.is_none()
            && model.params == reviewed(),
        "Looper X needs the exact reviewed CorOS 4.1.0 model, category, layout and choice labels"
    );
    Ok(())
}
