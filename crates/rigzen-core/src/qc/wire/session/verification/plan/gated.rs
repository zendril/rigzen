//! v6 and v7. Compile one complete reversible sequence before its first
//! write. Recompute the same sequence for rehearsal and journal replay.
use super::*;
use crate::digest;
use std::collections::BTreeSet;

#[cfg(test)]
mod legacy;

pub struct Write {
    pub index: usize,
    pub target: f32,
    pub expected: Vec<u8>,
    pub intent: Value,
    pub readback: Value,
}

pub enum Exercise {
    Skip(Value),
    Test {
        initial: f32,
        writes: Vec<Write>,
        receipt: Value,
    },
}

pub fn exercise(
    trial: &Trial,
    ordinal: usize,
    grid: &[u8],
    verified: &BTreeSet<usize>,
) -> Result<Exercise> {
    let p = trial
        .probes
        .get(ordinal)
        .context("unknown QC trial control")?;
    let model = trial.id;
    // Check every pinned start on this fresh insertion before the first
    // scalar write. Repeat the same checks on offline journal replay.
    if ordinal == 0 {
        trial.check_room(grid, 2, 0, true)?;
        for field in &trial.probes {
            if let Some(expected) = field.measured_start {
                let (raw, _) = compare::scalar(grid, model, field.index, field.target)?;
                ensure!(
                    raw.to_bits() == expected.to_bits(),
                    "QC measured insertion changed for {model} {}",
                    field.key
                );
            }
        }
    }
    let skip = |why| {
        Exercise::Skip(json!({
            "skipped":why, "model":model, "index":p.index, "key":p.key
        }))
    };
    let mut sequence = vec![];
    if let Some(gate) = &p.gate {
        ensure!(
            p.index != gate.index
                && matches!(gate.required, 0.0 | 1.0)
                && trial.probes[..ordinal].iter().any(|q| q.index == gate.index
                    && q.key == gate.key
                    && q.gate.is_none()
                    && q.expected.to_bits() == gate.initial.to_bits()
                    && (q.expected == gate.required || q.target == gate.required)),
            "QC dependency must follow its verified binary switch"
        );
        if !verified.contains(&gate.index) {
            return Ok(skip("unverified_gate"));
        }
        let (actual, _) = compare::scalar(grid, model, gate.index, gate.required)?;
        ensure!(
            actual.to_bits() == gate.initial.to_bits(),
            "QC gate default changed"
        );
        if gate.initial != gate.required {
            sequence.push(("activate_gate", gate.index, gate.required));
        }
    }
    let Ok((initial, _)) = compare::scalar(grid, model, p.index, p.target) else {
        return Ok(skip("unsupported_native_field"));
    };
    if (p.measured_start.is_none() && !p.matches_insertion(initial)) || initial == p.target {
        return Ok(Exercise::Skip(json!({
            "skipped":"default_mismatch","model":model,"index":p.index,
            "key":p.key,"expected":p.expected,"read":initial
        })));
    }
    sequence.push(("probe", p.index, p.target));
    sequence.push(("restore", p.index, initial));
    if let Some(gate) = &p.gate
        && gate.initial != gate.required
    {
        sequence.push(("restore_gate", gate.index, gate.initial));
    }
    let mut writes: Vec<Write> = vec![];
    for (intent, index, target) in sequence {
        let before = writes.last().map_or(grid, |w| w.expected.as_slice());
        if index == p.index
            && let Some(gate) = &p.gate
        {
            let (active, _) = compare::scalar(before, model, gate.index, gate.required)?;
            ensure!(
                active.to_bits() == gate.required.to_bits(),
                "inactive QC mode"
            );
        }
        let (previous, expected) = compare::scalar(before, model, index, target)?;
        ensure!(before != expected, "redundant QC gate or control write");
        let intent = json!({"intent":intent,"model":model,"index":index,"probe_index":p.index,
            "from_bits":previous.to_bits(),"to_bits":target.to_bits(),"before":digest(before)});
        let readback = json!({"observed":"scalar_readback","model":model,"index":index,
            "probe_index":p.index,"sha256":digest(&expected)});
        writes.push(Write {
            index,
            target,
            expected,
            intent,
            readback,
        });
    }
    ensure!(
        writes.last().is_some_and(|w| w.expected == grid),
        "QC control and gate did not reverse exactly"
    );
    let receipt = json!({"verified":"shared_scalar","model":model,"index":p.index,
        "gate_required":p.gate.is_some(),"gate_activated":writes.len()==4,
        "insertion_bits":initial.to_bits(),"restored_sha256":digest(grid)});
    Ok(Exercise::Test {
        initial,
        writes,
        receipt,
    })
}

pub fn review(trials: &[Trial], review: &mut Value) -> Result<()> {
    let mut gated = 0;
    let mut activations = 0;
    let mut count = 0usize;
    for t in trials {
        let mut grid = rehearse::blank();
        grid.chains[2].models[0] = rehearse::synthetic(t);
        let bytes = grid.encode_to_vec();
        let mut verified = BTreeSet::new();
        for (i, p) in t.probes.iter().enumerate() {
            let Exercise::Test { writes, .. } = exercise(t, i, &bytes, &verified)? else {
                anyhow::bail!("synthetic QC gate or control could not be verified")
            };
            for w in &writes {
                count += 1;
                let scalar = rehearse_scalar(count as u64, 2, 0, w.index, w.target)?;
                ensure!(
                    scalar.to_bits() == w.target.to_bits(),
                    "QC gated encoding failed"
                );
            }
            gated += usize::from(p.gate.is_some());
            activations += usize::from(writes.len() == 4);
            verified.insert(p.index);
        }
    }
    // Every write receives a separate exact readback. Keep the largest
    // possible journal inside the same event bound enforced by replay.
    let controls = trials.iter().map(|t| t.probes.len()).sum::<usize>();
    ensure!(
        4 + trials.len() * 5 + controls + 2 * count <= 65536,
        "split this QC trial into smaller model batches"
    );
    review["method"] = json!(
        "Verify shared switches first. Test each dependent control in its required mode, restore its value and then restore its switch. Check every write on the disconnected row."
    );
    review["gated_control_tests"] = gated.into();
    review["max_gate_activations"] = activations.into();
    review["max_parameter_writes"] = count.into();
    review["rehearsal"]["request_encodings"] = (count + trials.len()).into();
    review["rehearsal"]["gate_activations"] = activations.into();
    Ok(())
}
