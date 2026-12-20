//! Resolve only the two complete, independently observed Multivoicer groups.
//! An ordinary scalar trial must never include any of these addresses.
use super::*;

const MODEL: u32 = 18012;

pub(in crate::qc) struct GroupTrial {
    // Selector first. The other four entries are readback expectations on
    // activation. Only the verified VOICING reversal writes their defaults.
    pub fields: [(usize, f32, f32); 5],
    pub labels: Value,
    pub observed: BTreeMap<String, Value>,
}

impl Catalog {
    pub(in crate::qc) fn multivoicer_group(&self, key: &str) -> Result<GroupTrial> {
        let spec = self.spec(MODEL)?;
        ensure!(
            spec.generated() && spec.coupled.len() == 2,
            "require both observed Multivoicer groups on this firmware"
        );
        let group = spec
            .coupled
            .iter()
            .find(|g| g.selector == key)
            .context("choose VOICING or MIDI CH on Multivoicer")?;
        let selector = if key == "VOICING" { VOICING } else { MIDI };
        let members =
            Self::coupled_settings(MODEL, selector).context("unknown Multivoicer selector")?;
        let params = self.0.definitions.layout(MODEL, &mut vec![])?;
        let mut fields = [(0, 0., 0.); 5];
        let mut values = Vec::new();
        for (field, i) in fields
            .iter_mut()
            .zip(std::iter::once(selector).chain(members.iter().copied()))
        {
            let p = params[i];
            let name = p.name.as_str();
            let Some(Domain::Choice { choices, .. }) = Domain::draft_menu(p) else {
                anyhow::bail!("missing Multivoicer menu");
            };
            let exact = |labels: &BTreeMap<&str, &str>| -> Result<f32> {
                let label = labels.get(name).context("missing Multivoicer field")?;
                let mut indices = choices.iter().enumerate().filter(|(_, s)| *s == label);
                let index = indices.next().context("unknown Multivoicer label")?.0;
                ensure!(
                    indices.next().is_none() && choices.len() >= 2,
                    "ambiguous Multivoicer label"
                );
                Ok(index as f32 / (choices.len() - 1) as f32)
            };
            let from = exact(&group.insertion)?;
            let to = exact(&group.observed)?;
            ensure!(from != to, "redundant Multivoicer field");
            *field = (i, from, to);
            values.push(
                json!({"index":i,"key":name, "from":group.insertion[name],"to":group.observed[name],
                "from_bits":from.to_bits(),"to_bits":to.to_bits(),"direct_write":i==selector}),
            );
        }
        ensure!(values.len() == 5, "incomplete Multivoicer group");
        Ok(GroupTrial {
            fields,
            labels: Value::Array(values),
            observed: group
                .observed
                .iter()
                .map(|(&key, &value)| (key.to_owned(), value.into()))
                .collect(),
        })
    }

    /// The two protocols are different. VOICING Off retains all four
    /// intervals. MIDI CH Off restores the four active switches itself.
    pub(in crate::qc) fn multivoicer_restore_writes(&self, key: &str) -> Option<usize> {
        let proof = self.7.get(key)?;
        match key {
            "VOICING" if !proof.off_restored && proof.direct_restored => Some(5),
            "MIDI CH" if proof.off_restored => Some(1),
            _ => None,
        }
    }

    /// Keep a verified selector trial separate from individual control
    /// evidence. Off need not restore the four implicit changes.
    pub(in crate::qc) fn record_multivoicer(
        &mut self,
        device: &str,
        key: &str,
        restored: bool,
        journal: &[u8],
        direct: bool,
    ) -> Result<()> {
        self.check_trial_device(device)?;
        self.multivoicer_group(key)?;
        if direct {
            self.retained_voicing_journal(device)?;
            ensure!(
                key == "VOICING" && !restored,
                "invalid direct Multivoicer restoration"
            );
            self.7
                .get_mut(key)
                .context("missing prior Multivoicer trial")?
                .direct_restored = true;
            return Ok(());
        }
        ensure!(
            self.7
                .get(key)
                .is_none_or(|trial| trial.off_restored == restored),
            "conflicting Multivoicer reversal observations"
        );
        self.2 = Some(device.to_owned());
        self.7
            .entry(key.to_owned())
            .or_insert_with(|| super::super::super::SelectorTrial {
                off_restored: restored,
                journal: crate::digest(journal),
                direct_restored: false,
            });
        Ok(())
    }

    pub(in crate::qc) fn retained_voicing_journal(&self, device: &str) -> Result<&str> {
        self.check_trial_device(device)?;
        self.7
            .get("VOICING")
            .filter(|trial| !trial.off_restored)
            .map(|trial| trial.journal.as_str())
            .context("first supply a verified VOICING trial with four retained settings")
    }
}
