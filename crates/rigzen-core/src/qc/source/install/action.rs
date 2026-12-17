//! The only working-grid messages admitted by an unsaved build. The
//! receiver is an independent readback, never the request itself.
use super::*;
use crate::qc::{edit, preset::Preset, wire};

#[derive(Serialize)]
#[serde(tag = "operation", rename_all = "snake_case")]
pub(super) enum Action {
    Ports { row: u8, input: u32, output: u32 },
    Split { row: u8, points: Split },
    Insert { row: u8, column: u8, model: u32 },
    Setting { change: Operation },
    FactoryMic { selection: tone::FactoryMic },
    OnLoad { message: MidiMessage },
}

impl Action {
    pub(super) fn request(&self, id: u64, scene: char) -> Result<(u16, Vec<u8>)> {
        ensure!(id > 0, "invalid QC message ID");
        if let Self::OnLoad { message } = self {
            ensure!(scene == 'A', "QC load settings require Scene A");
            return Ok((wire::MIDI_SETTINGS, on_load::request(id, *message)?));
        }
        let (command, body) = match self {
            Self::FactoryMic { selection } => {
                ensure!(scene == 'A', "microphones require Scene A");
                (wire::GRID, sparse::factory_mic(id, selection)?)
            }
            Self::Setting {
                change:
                    Operation::Value {
                        scene: expected, ..
                    }
                    | Operation::Bypass {
                        scene: expected, ..
                    },
            } if expected.is_some_and(|s| s != scene) => {
                anyhow::bail!("wrong scene for QC setting")
            }
            Self::Setting {
                change:
                    op @ (Operation::Parameter { .. }
                    | Operation::AssignBypass { .. }
                    | Operation::Value { .. }),
            } => (wire::GRID, sparse::one(id, op)?),
            _ => grid_requests::one(id, scene, self)?,
        };
        ensure!(
            matches!(
                command,
                wire::GRID | wire::SCENE | wire::SCENE_LABEL | wire::SCENE_COLOR
            ),
            "forbidden QC working command"
        );
        ensure!(
            wire::check_report(command, &body)? == body,
            "QC framing changed"
        );
        Ok((command, body))
    }

    pub(super) fn scene_after(&self, scene: char) -> char {
        if let Self::Setting {
            change: Operation::SelectScene { scene },
        } = self
        {
            *scene
        } else {
            scene
        }
    }

    pub(super) fn compare(&self, old: &[u8], new: &[u8], target: &Definition) -> Result<()> {
        self.compare_inner(old, new, Some(target))
    }

    /// Initial tone placement has IDs and routing only. There is no complete
    /// target grid until the device has returned every inserted model.
    pub(super) fn compare_placement(&self, old: &[u8], new: &[u8], approved: &Value) -> Result<()> {
        match self {
            Self::Ports { .. } => {}
            Self::Split { row: 2, points } => ensure!(
                approved["split_and_merge_zero_based"] == json!([points.split, points.mix]),
                "unapproved tone split"
            ),
            Self::Insert { row, column, model } => ensure!(
                approved["grid"][format!("R{}C{}", row + 1, column + 1)] == *model,
                "unapproved tone insertion"
            ),
            _ => anyhow::bail!("tone placement cannot edit settings"),
        }
        self.compare_inner(old, new, None)
    }

    fn compare_inner(&self, old: &[u8], new: &[u8], target: Option<&Definition>) -> Result<()> {
        // The portable projection intentionally omits personal fields.
        // Check them independently, including explicit zero-length values.
        ensure!(
            identity(old)? == identity(new)?,
            "QC preset metadata changed during construction"
        );
        let previous = start::decode_working(old)?;
        let observed = start::decode_working(new)?;
        let gaps = observed.installation_layout_gaps();
        ensure!(gaps.is_empty(), "unverified QC model layout: {gaps:?}");
        let mut p = Preset::decode(previous.encode()?.as_slice())?;
        let actual = Preset::decode(observed.encode()?.as_slice())?;
        match self {
            Self::OnLoad { message } => {
                ensure!(
                    target.is_some_and(|s| s.midi.on_load.get(&0) == Some(message))
                        && on_load::expected(old, *message)? == new,
                    "QC MIDI readback differs from the reviewed single-entry change"
                );
                return Ok(());
            }
            Self::Ports { row, input, output } => {
                let lane = &mut p.chains[usize::from(*row)];
                ensure!(
                    (lane.in_portid, lane.out_portid) != (*input, *output),
                    "QC ports already set"
                );
                lane.in_portid = *input;
                lane.out_portid = *output;
            }
            Self::Split { row, points } => {
                let lane = &mut p.chains[usize::from(*row)];
                ensure!(
                    matches!(lane.split_control_points.as_slice(),[s] if s.split == -1 && s.mix == -1),
                    "pre-existing QC split"
                );
                lane.split_control_points = vec![points.clone()];
            }
            Self::Insert { row, column, model } => {
                let (r, c) = (usize::from(*row), usize::from(*column));
                ensure!(previous.rows[r].cells[c].is_none(), "QC cell is occupied");
                let cell = observed.rows[r].cells[c]
                    .as_ref()
                    .context("QC did not insert a model")?;
                ensure!(
                    cell.model.id == *model && matches!(cell.bypass, States::Shared(_)),
                    "wrong QC model or preassigned bypass"
                );
                if let Some(target) = target {
                    let expected = target.rows[r].cells[c]
                        .as_ref()
                        .context("missing planned QC cell")?;
                    ensure!(expected.model.id == *model, "QC source model changed");
                }
                // Copy only into the local comparison, never into a device
                // payload. Every inserted default comes from the QC.
                p.chains[r].models[c] =
                    preset::Block::decode(actual.chains[r].models[c].encode_to_vec().as_slice())?;
                p.bypass[r].columns[c] =
                    preset::Bypass::decode(actual.bypass[r].columns[c].encode_to_vec().as_slice())?;
            }
            Self::Setting {
                change: Operation::SelectScene { .. },
            } => {}
            Self::FactoryMic { selection } => ensure!(
                checkpoint::apply(&mut p, selection.operation())?,
                "ineffective QC microphone change"
            ),
            Self::Setting { change } => ensure!(
                checkpoint::apply(&mut p, change)?,
                "unverified or ineffective QC control change"
            ),
        }
        if !matches!(self, Self::Setting { .. } | Self::FactoryMic { .. }) {
            // Derived layout codes can change with actual DSP placement.
            // Never set them. Require the requested pair before settings.
            p.layout_code_1.clone_from(&actual.layout_code_1);
            p.layout_code_2.clone_from(&actual.layout_code_2);
        }
        ensure!(
            p.encode_to_vec() == actual.encode_to_vec(),
            "QC readback did not match the single requested change"
        );
        Ok(())
    }
}

pub(super) fn identity(data: &[u8]) -> Result<Vec<(u32, prost::encoding::WireType, &[u8])>> {
    Ok(edit::fields(data, 0..data.len())?
        .into_iter()
        .filter(|f| matches!(f.tag, 2 | 3 | 4 | 8 | 9 | 12 | 25 | 26))
        .map(|f| (f.tag, f.wire, &data[f.body]))
        .collect())
}
