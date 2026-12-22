//! An explicit controller-free copy on the opposite side. Never guess whether
//! a source code has the same meaning after a swap. Original examples, their
//! assignment edits, and ordinary automatic reference selection are unchanged.
use super::*;

impl NativeLibrary {
    pub(super) fn transfer(
        &self,
        side: char,
        bank: &mut Bank,
        transfer: Transfer,
    ) -> Result<(Effect, native_assignment::Changes)> {
        ensure!(
            bank.assignments.is_none() && bank.controls.is_empty(),
            "a controller-free side transfer accepts shared effect settings only"
        );
        let mut sources = self
            .examples
            .get(&bank.algorithm)
            .context("missing H90 transfer algorithm")?
            .iter()
            .filter(|ex| {
                ex.reference.side != side
                    && match &transfer.without_controllers {
                        Origin::Pinned(pin) => &ex.reference == pin,
                        Origin::Program(number) => ex.reference.program == *number,
                    }
            });
        let source = sources
            .next()
            .context("missing or stale H90 opposite-side reference")?;
        ensure!(sources.next().is_none(), "ambiguous H90 side transfer");
        let unbound = Example {
            reference: source.reference.clone(),
            effect: source.without_controllers(&bank.algorithm)?,
        };
        let copy = unbound.shared_settings(bank)?;
        bank.reference = Some(Reference::Detached(Transfer {
            without_controllers: Origin::Pinned(source.reference.clone()),
        }));
        let changes = native_assignment::changes(&source.effect, &copy);
        Ok((copy, changes))
    }
}

impl Example {
    pub(super) fn without_controllers(&self, name: &str) -> Result<Effect> {
        use crate::h90::{Buffer, comparison::legacy_knobs};
        let mut copy = self.effect.clone();
        ensure!(
            !copy.assignments.is_empty() && copy.objects.is_empty(),
            "expected a mapped legacy effect"
        );
        if BOOK.named(name).is_some() {
            native_assignment::detach_registered(name, self.reference.side, &mut copy)?;
            return Ok(copy);
        }
        let raw = copy.payload.as_mut().context("missing H90 payload")?;
        let fields = Buffer::algorithm(raw)?;
        let knobs =
            legacy_knobs(name, &self.effect, &fields).context("unidentified H90 knob layout")?;
        ensure!(
            !fields.values().any(|v| v.is_array() || v.is_object()),
            "nested H90 payload"
        );
        for rec in &copy.assignments {
            ensure!(
                native_edit::known_controller(rec)
                    && (knobs.values().any(|obj| *obj == rec.target)
                        || rec.target == "alg-hotknob-obj"),
                "unrecognized H90 controller target"
            );
        }
        // Mirrors are optional, and can persist independently of records.
        // Require each pair to be complete and on a known numbered knob.
        for (key, value) in &fields {
            let Some(base) = ["_start_exp", "_end_exp", "_hot_switch"]
                .iter()
                .find_map(|s| key.strip_suffix(s))
            else {
                continue;
            };
            ensure!(
                knobs.contains_key(base)
                    && value.as_f64().is_some_and(|n| (0.0..=1.0).contains(&n))
                    && (key.ends_with("_hot_switch")
                        || fields.contains_key(&format!("{base}_start_exp"))
                            && fields.contains_key(&format!("{base}_end_exp"))),
                "unresolved H90 controller mirror"
            );
            native_assignment::mirror(raw, key, None)?;
        }
        copy.assignments.clear();
        Ok(copy)
    }
}
