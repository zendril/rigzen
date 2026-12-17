//! Separate directory vacancy from a structurally neutral working grid.
//! Only an unsaved observation can use a placeholder for an absent or empty name.
//! The original bytes remain pinned and are never replaced or sent.
use super::super::{Definition, Model, States};
use crate::qc::{preset::Preset, wire::VacantGrid};
use anyhow::{Result, ensure};
use prost::Message;
use serde_json::{Value, json};

pub(crate) fn decode_working(bytes: &[u8]) -> Result<Definition> {
    let parsed = Preset::decode(bytes)?;
    if !parsed.name.is_empty() {
        return Definition::read(bytes);
    }
    // An untouched local position can start with one explicitly empty
    // name. Never drop duplicate, noncanonical or later name fields.
    let rest = bytes.strip_prefix(&[18, 0]).unwrap_or(bytes);
    ensure!(
        !crate::qc::edit::fields(rest, 0..rest.len())?
            .iter()
            .any(|f| f.tag == 2),
        "ambiguous empty QC name field"
    );
    let mut named = vec![18, 1, b'_'];
    named.extend_from_slice(rest);
    Definition::read(&named)
}

pub(super) fn simple(m: &Model) -> bool {
    !m.sidechain_source.unwrap_or(false)
        && !m.sidechain_sink.unwrap_or(false)
        && m.parameters
            .iter()
            .all(|p| p.expression.is_none() && matches!(p.values, States::Shared(_)))
        && m.bypass_expression
            .iter()
            .all(|e| matches!(e.expression, None | Some(0)))
}

fn inspect(d: &Definition) -> Vec<String> {
    let mut issues = d.installation_layout_gaps();
    if d.default_scene != 'A' {
        issues.push("default_scene_not_a".into());
    }
    if !d.midi.on_load.is_empty() || !d.midi.general.is_empty() || !d.midi.general_v2.is_empty() {
        issues.push("existing_midi".into());
    }
    if !d.stomps.assignments.is_empty()
        || !d.stomps.labels.is_empty()
        || !d.stomps.single_labels.is_empty()
        || !d.stomps.momentary.is_empty()
    {
        issues.push("existing_stomp_data".into());
    }
    for (i, row) in d.rows.iter().enumerate() {
        let mut issue = |why| issues.push(format!("R{}.{why}", i + 1));
        if row.cells.iter().any(Option::is_some) {
            issue("occupied_cell");
        }
        if (row.input_port, row.output_port) != (0, 0)
            && !(i == 0 && (row.input_port, row.output_port) == (1, 19))
        {
            issue("unrecognized_ports");
        }
        if !(row.split_points.is_empty()
            || matches!(row.split_points.as_slice(),[point] if point.split== -1 && point.mix== -1))
            || row.split_bypass.iter().chain(&row.mix_bypass).any(|v| *v)
        {
            issue("existing_split");
        }
        if ![
            Some(&row.input),
            Some(&row.output),
            row.splitter.as_ref(),
            row.combined_splitter.as_ref(),
            row.mixer.as_ref(),
        ]
        .into_iter()
        .flatten()
        .all(simple)
        {
            issue("lane_assignment");
        }
    }
    if !simple(&d.tempo_program) {
        issues.push("tempo_assignment".into());
    }
    if d.firmware.modified != crate::firmware::COROS
        || crate::firmware::check_qc_tags(&json!(d.firmware)).is_err()
    {
        issues.push("unverified_grid_firmware".into());
    }
    issues
}

pub(crate) fn blank_review(observation: &VacantGrid, mut report: Value) -> Value {
    let mut issues = match decode_working(observation.working_grid()) {
        Ok(d) => inspect(&d),
        Err(_) => vec!["unsupported_working_projection".to_owned()],
    };
    if report["dirty"] != false {
        issues.push("unsaved_changes".into());
    }
    if report["active_scene"] != "A" {
        issues.push("active_scene_not_a".into());
    }
    report["structural_checks_passed"] = issues.is_empty().into();
    report["blockers"] = issues.into();
    report["model_defaults_verified"] = false.into();
    report
}

#[cfg(test)]
mod tests {
    use super::super::super::tests::{install_grid, neutral_grid};
    use super::*;

    #[test]
    fn explicitly_empty_title_is_a_working_only_placeholder() -> Result<()> {
        let mut grid = Preset::decode(neutral_grid()?.as_slice())?;
        grid.name.clear();
        let omitted = grid.encode_to_vec();
        let explicit = [&[18u8, 0][..], &omitted].concat();
        assert_eq!(
            decode_working(&explicit)?.encode()?,
            decode_working(&omitted)?.encode()?
        );
        assert!(Definition::read(&explicit).is_err());
        for invalid in [
            [&[18, 0][..], &explicit].concat(),
            [&[18, 1, b'X'][..], &explicit].concat(),
            [&[18, 128, 0][..], &omitted].concat(),
            [&omitted[..], &[18, 0][..]].concat(),
        ] {
            assert!(decode_working(&invalid).is_err());
        }
        Ok(())
    }

    #[test]
    fn empty_cells_do_not_hide_stomps_existing_midi_or_an_extra_route() -> Result<()> {
        let mut d = Definition::read(&neutral_grid()?)?;
        let source = Definition::read(&install_grid("Example"))?;
        let mut populated = d.clone();
        populated.stomps = source.stomps;
        populated.midi = source.midi;
        let issues = inspect(&populated);
        assert!(issues.contains(&"existing_midi".to_string()));
        assert!(issues.contains(&"existing_stomp_data".to_string()));
        assert!(inspect(&d).is_empty(), "{:?}", inspect(&d));
        let mut data = Preset::decode(d.encode()?.as_slice())?;
        data.name.clear();
        assert!(inspect(&decode_working(&data.encode_to_vec())?).is_empty());
        d.rows[1].input_port = 1;
        assert_eq!(inspect(&d), ["R2.unrecognized_ports"]);
        d.rows[1].input_port = 0;
        d.rows[0].mix_bypass[3] = true;
        assert_eq!(inspect(&d), ["R1.existing_split"]);
        Ok(())
    }
}
