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
            if *col == Slot::MIXER {
                continue;
            }
            let scale = &self.controls[col].numeric[name];
            if let Some((mode, polarity)) = scale.mode() {
                let key = (*col, Key::Numeric(mode.to_owned(), None));
                ensure!(
                    result.contains_key(&key) && result.get(&key) == requested.get(&key),
                    "manual mode change at {} {mode} conflicts with {name}. Refresh or adopt the switch before editing",
                    binding::at(*col)
                );
                let active = Raw::Number(polarity.to_bits());
                let rank = if result[&key] == active && actual.get(&key) == Some(&active) {
                    1
                } else if result[&key] == active {
                    2
                } else {
                    ensure!(
                        !self.draft.doc.blocks[&binding::at(*col)]
                            .controls
                            .contains_key(name)
                            && actual.get(&key) == Some(&active),
                        "QC mode {mode} must be active to adjust {name}"
                    );
                    0
                };
                ranks.insert((*col, name.clone()), rank);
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
