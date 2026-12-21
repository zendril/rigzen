//! The MicroPitch Shape menu switches the adjacent rate label between
//! Mod Rate and Mod Sens. The selector and both label properties form one
//! observed change. No other metadata, knob value or mapping may move.
use super::*;

fn labels(expected: f32) -> Result<(&'static str, &'static str)> {
    match expected {
        0. => Ok(("Mod Rate", "Mod Sens")),
        1. => Ok(("Mod Sens", "Mod Rate")),
        _ => anyhow::bail!("unverified H90 MicroPitch Shape transition"),
    }
}

fn selector(at: Address, fields: &Fields, scalar: f32) -> Result<()> {
    let row = describe(at, fields).context("missing H90 Shape menu")?;
    ensure!(
        matches!(at, [0..=1, 6, 6])
            && row.widget == 19
            && row.name == "Shape"
            && row.object == "shape-obj"
            && row.choices == ["-ENV", "LFO", "+ENV"]
            && row.resolution == Some(1.)
            && row.value == scalar,
        "wrong H90 MicroPitch Shape menu or transition"
    );
    Ok(())
}

fn take_label(at: Address, fields: &mut Fields, name: &str) -> Result<()> {
    let row = describe(at, fields).context("missing H90 MicroPitch rate control")?;
    ensure!(
        matches!(at, [0..=1, 6, 8])
            && row.object == "tjknobs-knob2"
            && row.widget == 31
            && (row.min, row.max) == (0., 100.)
            && row.name == name,
        "wrong H90 MicroPitch rate control"
    );
    for key in [-65536, 3] {
        ensure!(
            matches!(fields.remove(&key), Some(Property::Text(Some(v))) if v == name),
            "unexpected H90 MicroPitch label"
        );
    }
    Ok(())
}

pub(super) fn check_labels(
    at: Address,
    before: &mut Fields,
    after: &mut Fields,
    expected: f32,
) -> Result<()> {
    let (from, to) = labels(expected)?;
    take_label(at, before, from)?;
    take_label(at, after, to)?;
    ensure!(before == after, "unexpected H90 MicroPitch rate change");
    Ok(())
}

pub(in crate::h90) fn verify(
    before: &[u8],
    after: &[u8],
    events: &[u8],
    at: Address,
    expected: f32,
) -> Result<()> {
    labels(expected)?;
    let rate = [at[0], 6, 8];
    let mut changed = (false, false);
    differences(before, after, |key, old, new| {
        if key == at {
            selector(at, old, 1. - expected)?;
            selector(at, new, expected)?;
            changed.0 = true;
            Ok(Delta::Normal(expected))
        } else {
            ensure!(key == rate, "unrelated H90 MicroPitch change at {key:?}");
            changed.1 = true;
            Ok(Delta::MicroPitchLabel(expected))
        }
    })?;
    ensure!(changed == (true, true), "incomplete H90 Shape change");
    feedback_checked(events, after, at, expected, Feedback::Shape(rate))
}

pub(super) fn notification(
    key: Address,
    at: Address,
    rate: Address,
    notify: &Fields,
) -> Result<()> {
    ensure!(
        (key == at && notify.keys().copied().eq([0]))
            || (key == rate && notify.keys().copied().eq([-65536, 3])),
        "unexpected H90 Shape notification"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHAPE: Address = [1, 6, 6];
    const RATE: Address = [1, 6, 8];

    fn text(s: &str) -> Property {
        Property::Text(Some(s.to_owned()))
    }

    fn number(v: f32) -> Property {
        Property::Float(v.to_bits())
    }

    fn rate(name: &str) -> Fields {
        Fields::from([
            (-65536, text(name)),
            (-65535, number(0.)),
            (-65534, number(100.)),
            (-65526, text("tjknobs-knob2")),
            (-65520, Property::Integer(31)),
            (0, number(25.)),
            (1, number(0.25)),
            (2, text("25")),
            (3, text(name)),
        ])
    }

    #[test]
    fn shape_and_label_pairs_have_exact_addresses_and_directions() -> Result<()> {
        let mut menu = Fields::from([
            (-65536, text("Shape")),
            (-65535, number(0.)),
            (-65534, number(2.)),
            (-65533, number(1.)),
            (-65529, text("-ENV,LFO,+ENV")),
            (-65526, text("shape-obj")),
            (-65520, Property::Integer(19)),
            (0, Property::Integer(1)),
        ]);
        selector(SHAPE, &menu, 1.)?;
        assert!(selector(SHAPE, &menu, 0.).is_err());
        assert!(selector(RATE, &menu, 1.).is_err());
        menu.insert(-65529, text("LFO,-ENV,+ENV"));
        assert!(selector(SHAPE, &menu, 1.).is_err());
        let a = || rate("Mod Rate");
        let b = || rate("Mod Sens");
        check_labels(RATE, &mut a(), &mut b(), 0.)?;
        check_labels(RATE, &mut b(), &mut a(), 1.)?;
        for v in [1., 2.] {
            assert!(check_labels(RATE, &mut a(), &mut b(), v).is_err());
        }
        assert!(check_labels(SHAPE, &mut a(), &mut b(), 0.).is_err());
        for (key, field) in [
            (-65536, text("Mod Sens ")),
            (-65526, text("different")),
            (0, number(24.)),
            (1, number(0.5)),
            (2, text("26")),
            (3, text("Mod Rate")),
        ] {
            let mut changed = b();
            changed.insert(key, field);
            assert!(check_labels(RATE, &mut a(), &mut changed, 0.).is_err());
        }
        Ok(())
    }

    #[test]
    fn require_both_label_keys_and_only_the_target_integer() -> Result<()> {
        let x = Fields::from([(0, Property::Integer(0))]);
        let mut y = Fields::from([(-65536, text("Mod Sens")), (3, text("Mod Sens"))]);
        notification(SHAPE, SHAPE, RATE, &x)?;
        notification(RATE, SHAPE, RATE, &y)?;
        assert!(notification([0, 6, 8], SHAPE, RATE, &y).is_err());
        assert!(notification(SHAPE, SHAPE, RATE, &y).is_err());
        y.remove(&3);
        assert!(notification(RATE, SHAPE, RATE, &y).is_err());
        Ok(())
    }
}
