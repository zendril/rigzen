//! This position spans a label boundary. Require the observed values,
//! positions, labels and display strings in either direction. A numeric
//! entry or a manual adjustment cannot opt into this verification.
use super::*;

fn endpoint(row: &Row, properties: &Fields) -> Result<bool> {
    ensure!(
        matches!(row.address, [0..=1, 6, 5])
            && row.legacy_position
            && [-65536, 3].into_iter().all(
                |k| matches!(properties.get(&k),Some(Property::Text(Some(name))) if *name==row.name)
            )
            && row.object == "tjknobs-knob3"
            && (row.min, row.max) == (0., 200.),
        "unexpected H90 depth control"
    );
    match (
        row.name.as_str(),
        row.value,
        row.position,
        match properties.get(&2) {
            Some(Property::Text(value)) => value.as_deref(),
            _ => None,
        },
    ) {
        ("Stereo Depth", 200., Some(1.), Some(" 99")) => Ok(true),
        ("Mono Depth", 50., Some(0.25), Some(" 50")) => Ok(false),
        _ => anyhow::bail!("unconfirmed H90 depth position or display"),
    }
}

pub(super) fn check(at: Address, old: &mut Fields, new: &mut Fields) -> Result<()> {
    let a = describe(at, old).context("missing H90 depth before movement")?;
    let b = describe(at, new).context("missing H90 depth after movement")?;
    ensure!(
        endpoint(&a, old)? != endpoint(&b, new)?,
        "unchanged H90 depth mode"
    );
    check_target(at, old, new, b.value)?;
    // Both complete legacy descriptors already require property 3 to
    // match the primary label. Only those two names may differ now.
    for k in [-65536, 3] {
        old.remove(&k);
        new.remove(&k);
    }
    ensure!(old == new, "unexpected H90 depth metadata");
    Ok(())
}

pub(in crate::h90) fn observed(
    before: &[u8],
    after: &[u8],
    events: &[u8],
    at: Address,
) -> Result<(Sample, Sample)> {
    let mut movement = None;
    differences(before, after, |key, a, b| {
        ensure!(key == at, "unexpected second H90 depth change");
        movement = Some((Sample::read(at, a)?, Sample::read(at, b)?));
        Ok(Delta::TremoloDepth)
    })?;
    let pair = movement.context("missing H90 depth change")?;
    feedback_checked(events, after, at, pair.1.row.value, Feedback::TremoloDepth)?;
    Ok(pair)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fields_for(stereo: bool) -> Fields {
        let text = |s: &str| Property::Text(Some(s.to_owned()));
        let value = |n: f32| Property::Float(n.to_bits());
        let label = if stereo { "Stereo Depth" } else { "Mono Depth" };
        Fields::from([
            (-65536, text(label)),
            (-65535, value(0.)),
            (-65534, value(200.)),
            (-65533, value(0.01)),
            (-65532, value(0.)),
            (-65531, text("unit")),
            (-65526, text("tjknobs-knob3")),
            (-65522, value(0.)),
            (-65521, value(1.)),
            (-65520, Property::Integer(31)),
            (-65518, Property::Integer(2)),
            (-65515, text("Effect")),
            (-65514, Property::Integer(1)),
            (0, value(if stereo { 200. } else { 50. })),
            (1, value(if stereo { 1. } else { 0.25 })),
            (2, text(if stereo { " 99" } else { " 50" })),
            (3, text(label)),
        ])
    }

    #[test]
    fn position_with_two_labels_requires_exact_values_and_metadata() -> Result<()> {
        let at = [1, 6, 5];
        for from in [false, true] {
            check(at, &mut fields_for(from), &mut fields_for(!from))?;
            assert!(check(at, &mut fields_for(from), &mut fields_for(from)).is_err());
        }
        assert!(check([1, 6, 4], &mut fields_for(true), &mut fields_for(false)).is_err());
        for k in [-65536, -65532, -65526, 0, 1, 2, 3] {
            let mut b = fields_for(false);
            b.insert(
                k,
                match k {
                    -65532 | 0 | 1 => Property::Float(0.5_f32.to_bits()),
                    _ => Property::Text(Some("50".into())),
                },
            );
            assert!(check(at, &mut fields_for(true), &mut b).is_err());
        }
        Ok(())
    }
}
