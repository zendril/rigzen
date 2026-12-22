//! A hand-edited switch must never silently change the meaning of a revision.
use super::*;

impl Binding {
    pub(super) fn order_modes(
        &self,
        steps: &mut [Step],
        actual: &Settings,
        result: &Settings,
        requested: &Settings,
    ) -> Result<()> {
        // When changing modes, first restore an old override while its
        // mode is active, then move the switch, then edit the new value.
        // The compiler has already rejected opposite simultaneous modes.
        let mut ranks = BTreeMap::new();
        for step in steps.iter() {
            let Step::Edit((col, Key::Numeric(name, None)), _) = step else {
                continue;
            };
            if col.is_mixer() {
                continue;
            }
            let scale = &self.controls[col].numeric[name];
            if scale.modes().next().is_none() {
                continue;
            }
            let (mut was_active, mut active) = (true, true);
            for (mode, _, polarity) in scale.modes() {
                let key = (*col, Key::Numeric(mode.to_owned(), None));
                ensure!(
                    result.contains_key(&key) && result.get(&key) == requested.get(&key),
                    "manual mode change at {} {mode} conflicts with {name}. Refresh or adopt the switch before editing",
                    binding::at(*col)
                );
                let required = Raw::Number(polarity.to_bits());
                was_active &= actual.get(&key) == Some(&required);
                active &= result[&key] == required;
            }
            let rank = if active && was_active {
                1
            } else if active {
                3
            } else {
                ensure!(
                    !self.draft.doc.blocks[&binding::at(*col)]
                        .controls
                        .contains_key(name)
                        && was_active,
                    "QC mode must be active to adjust {name}"
                );
                0
            };
            ranks.insert((*col, name.clone()), rank);
        }
        // If both prerequisites move together, retain the tested v15
        // activation order, or its reverse for a removed override. Never
        // let lexical key order pick an unobserved intermediate mode.
        for (&col, scope) in &self.controls {
            for (name, scale) in &scope.numeric {
                let mut modes = scale.modes();
                let (Some((a, _, x)), Some((b, _, y))) = (modes.next(), modes.next()) else {
                    continue;
                };
                if !ranks.contains_key(&(col, name.clone()))
                    && !self.draft.doc.blocks[&binding::at(col)]
                        .controls
                        .contains_key(name)
                {
                    continue;
                }
                let first = (col, Key::Numeric(a.to_owned(), None));
                let second = (col, Key::Numeric(b.to_owned(), None));
                if actual.get(&first) == result.get(&first)
                    || actual.get(&second) == result.get(&second)
                {
                    continue;
                }
                let activating = result.get(&first) == Some(&Raw::Number(x.to_bits()))
                    && result.get(&second) == Some(&Raw::Number(y.to_bits()));
                let order = if activating { [a, b] } else { [b, a] };
                for (rank, mode) in [1, 2].into_iter().zip(order) {
                    ensure!(
                        ranks
                            .insert((col, mode.to_owned()), rank)
                            .is_none_or(|old| old == rank),
                        "conflicting QC prerequisite order on {}",
                        binding::at(col)
                    );
                }
            }
        }
        steps.sort_by_key(|step| match step {
            Step::Edit((col, Key::Numeric(name, None)), _) => {
                ranks.get(&(*col, name.clone())).copied().unwrap_or(1)
            }
            _ => 1,
        });
        Ok(())
    }
}
