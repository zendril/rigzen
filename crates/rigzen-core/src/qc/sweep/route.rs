//! A single traced path. The expected wire images are made from the original
//! bytes, never by re-encoding a decoded preset (which loses unknown fields).
use super::{Isolation, scene_index};
use crate::qc::{
    Snapshot,
    edit::{fields, messages, number},
    parse_binary,
    preset::{Block, Preset},
};
use anyhow::{Context, Result, ensure};
use prost::{Message, encoding::WireType};
use serde::Serialize;

pub(crate) const USB_INPUT: u8 = 8; // mono USB 5
pub(crate) const USB_OUTPUT: u8 = 15; // stereo USB 7/8
const MULTI_OUT: u8 = 19;
const ROW_THREE: u32 = 16;
const FX_LOOP: u32 = 13008;
const ADAPTIVE_GATE: u32 = 16007;
const DOUBLER: u32 = 16011;

#[derive(Serialize)]
pub(crate) struct Route {
    pub input_row: u32,
    pub output_row: u32,
    pub input_gain_db: f64,
    pub output_db: f64,
    pub pan: f64,
    pub loop_active: Option<bool>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub checked_blocks: Vec<String>,
    #[serde(skip)]
    pub original: Vec<u8>,
    #[serde(skip)]
    pub output_only: Vec<u8>,
    #[serde(skip)]
    pub usb: Vec<u8>,
}

// CorOS 4.1 block families with no external I/O. Exclude internal routing,
// loopers, synths, sidechain gates, unknown models and individual sends/returns.
fn inline_model(id: u32) -> bool {
    matches!(id,
        0..=6 | 8..=15 | 18 | 21..=30 | 32..=52 |
        1001..=1002 | 1008..=1009 | 1011 | 1017..=1020 | 1027..=1028 |
        1038..=1042 | 1045 | 1063..=1064 | 1079..=1084 | 1089..=1128 |
        1130..=1152 | 1154..=1194 | 2010..=2022 | 3000..=3001 | 3004 | 3006..=3008 |
        4000..=4008 | 5001 | 5004..=5005 | 5007 | 5011..=5030 | 6001..=6036 |
        7000..=7004 | 7006..=7009 | 7014..=7015 | 7021..=7047 |
        8000..=8001 | 8003 | 8006..=8019 | 8021 | 8023..=8041 | 9010 | 9012..=9014 | 9017..=9022 |
        12000..=12026 | 12028..=12089 | 12100 | 12114..=12116 | 14000..=14001 |
        16001..=16003 | 16005..=16006 | 16009..=16014 | 16016 | 18001 | 18004 | 18006..=18019 |
        21001..=21009 | 24001..=24008 | 29001..=29008 |
        32000..=32013 | 32015..=32026 | 32028..=32089 | 32100 | 33001..=33009)
}

fn value(snapshot: &Snapshot, key: &str, scene: usize) -> Result<f64> {
    let v = if let Some(values) = snapshot.static_controls.get(key) {
        let first = values.first().context("missing static lane control")?;
        ensure!(
            values.iter().all(|v| v == first),
            "ambiguous static lane control"
        );
        first
    } else {
        snapshot
            .scene_controls
            .get(key)
            .and_then(|s| s.get(scene))
            .context("missing scene lane control")?
    };
    let raw = v
        .get("float_value")
        .and_then(|f| f.as_f64())
        .context("invalid lane value")?;
    ensure!((0.0..=1.0).contains(&raw), "invalid normalized lane value");
    Ok(raw)
}

// These dynamic menus are stored in each grid. Their length varies with
// preceding blocks, so the same normalized float can mean different things.
fn follows_input(block: &Block, snapshot: &Snapshot, address: &str) -> Result<bool> {
    let index = match (block.hash, block.params.len()) {
        (ADAPTIVE_GATE, 3) => 1,
        (DOUBLER, 7) => 4,
        _ => return Ok(false),
    };
    let selector = &block.params[index];
    let labels = &selector.dynamic_steps;
    if block.sidechain_sink_flag != Some(true)
        || block.sidechain_source_flag != Some(false)
        || selector.scene_mode
        || selector.expression.unwrap_or(0) != 0
        || selector.param_values.len() != 8
        || !(14..=45).contains(&labels.len())
        || labels[0] != "Off"
        || labels[1] != "Follow Input"
        || labels[2] != "Input 1"
        || labels[8] != "USB input 5"
        || labels[2..].iter().any(|s| s == "Follow Input")
    {
        return Ok(false);
    }
    // value() also requires identical finite values across all stored scenes.
    let position = value(snapshot, &format!("{address}.param[{index}]"), 0)?;
    Ok(position as f32 == 1.0 / (labels.len() - 1) as f32)
}

fn only_top_input_is_source(preset: &Preset) -> bool {
    preset.side_chain_follow_exists == Some(true)
        && preset.chains.iter().enumerate().all(|(index, lane)| {
            matches!(&lane.input_control[..], [input]
                if (input.sidechain_source_flag == Some(true)) == (index == 0)
                    && input.sidechain_sink_flag != Some(true))
                && lane
                    .output_control
                    .iter()
                    .chain(&lane.splitter)
                    .chain(&lane.combined_splitter)
                    .chain(&lane.mixer)
                    .all(|block| {
                        block.sidechain_source_flag != Some(true)
                            && block.sidechain_sink_flag != Some(true)
                    })
        })
}

fn display(snapshot: &Snapshot, key: &str, scene: usize) -> Result<f64> {
    let raw = value(snapshot, key, scene)?;
    snapshot
        .parameters
        .get(key)
        .and_then(|p| p.range.display(raw))
        .context("unknown lane control")
}

fn port_offset(data: &[u8], row: usize, tag: u32, expected: u8) -> Result<usize> {
    let chains = messages(&fields(data, 0..data.len())?, 11)?;
    let chain = fields(data, chains.get(row).context("missing lane")?.clone())?;
    ensure!(
        !chain.iter().any(|f| f.tag == 14) || number(data, &chain, 14)? == row as u64,
        "non-positional QC lane"
    );
    let mut candidates = chain.iter().filter(|f| f.tag == tag);
    let field = candidates.next().context("missing endpoint")?;
    ensure!(
        field.wire == WireType::Varint
            && candidates.next().is_none()
            && data[field.body.clone()] == [expected],
        "ambiguous endpoint encoding"
    );
    Ok(field.body.start)
}

pub(crate) fn check_midi(snapshot: &Snapshot, isolation: Isolation) -> Result<()> {
    let mut count = 0;
    for (table, messages) in &snapshot.midi {
        for m in messages.iter().filter(|m| m.kind != 0) {
            count += 1;
            ensure!(
                table == "midi_messages"
                    && m.kind == 3
                    && m.channel == 1
                    && m.param1 == u32::MAX
                    && m.param2 == u32::MAX
                    && isolation
                        .h90_slot
                        .is_some_and(|slot| u32::from(slot) == m.param3.saturating_add(1))
                    && count == 1,
                "unsupported preset MIDI. Only one checked H90 load PC on channel 1 is allowed"
            );
        }
    }
    Ok(())
}

impl Route {
    /// CorOS can stamp the working grid's modified and minimum-compatible
    /// versions on the first edit of an older preset. Build the only other
    /// allowed image. Never mask dates, author data, IDs or unknown fields.
    pub(crate) fn matches(expected: &[u8], actual: &[u8]) -> Result<bool> {
        if expected == actual {
            return Ok(true);
        }
        let root = fields(expected, 0..expected.len())?;
        let mut ranges = Vec::new();
        for tag in [23, 24] {
            let spans = messages(&root, tag)?;
            let [span] = spans.as_slice() else {
                return Ok(false);
            };
            let old = &expected[span.clone()];
            // Factory grids can be built from release or "-dev" tags.
            // Require the full git-describe suffix for either build form.
            let mut build = old.split(|&b| b == b'-');
            let release = build.next().context("missing QC release")?;
            if let Some(number) = build.next() {
                let number = if number == b"dev" {
                    let Some(count) = build.next() else {
                        return Ok(false);
                    };
                    count
                } else {
                    number
                };
                let Some(hash) = build.next().and_then(|s| s.strip_prefix(b"g")) else {
                    return Ok(false);
                };
                if !(1..=6).contains(&number.len())
                    || !number.iter().all(u8::is_ascii_digit)
                    || !(7..=40).contains(&hash.len())
                    || !hash.iter().all(u8::is_ascii_hexdigit)
                    || build.next().is_some()
                {
                    return Ok(false);
                }
            }
            let parts = release.split(|b| *b == b'.').collect::<Vec<_>>();
            if parts.len() != 3
                || parts.iter().any(|part| {
                    part.is_empty() || part.len() > 3 || !part.iter().all(u8::is_ascii_digit)
                })
                || expected[span.start - 1] as usize != old.len()
            {
                return Ok(false);
            }
            let version = parts
                .iter()
                .map(|v| {
                    std::str::from_utf8(v)?
                        .parse::<u16>()
                        .map_err(anyhow::Error::from)
                })
                .collect::<Result<Vec<_>>>()?;
            if version.as_slice() > [4, 1, 0].as_slice() {
                return Ok(false);
            }
            ranges.push(span.start - 1..span.end);
        }
        ranges.sort_by_key(|r| std::cmp::Reverse(r.start));
        let mut stamped = expected.to_vec();
        for range in ranges {
            stamped.splice(range, *b"\x054.1.0");
        }
        Ok(stamped == actual)
    }

    pub(crate) fn plan(data: &[u8], scene: char, isolation: Isolation) -> Result<Self> {
        let scene = scene_index(scene)? as usize;
        let snapshot = parse_binary(data)?;
        check_midi(&snapshot, isolation)?;
        let preset = Preset::decode(data)?;
        let first = &preset.chains[0];
        let last = if first.out_portid == ROW_THREE { 2 } else { 0 };
        ensure!(
            first.in_portid == 1 && preset.chains[last].out_portid == u32::from(MULTI_OUT),
            "expected Input 1 to Multi Out on row 1 or row 1 feeding row 3"
        );
        let mut loop_active = None;
        let single_source = only_top_input_is_source(&preset);
        let mut checked_blocks = Vec::new();
        let mut blocks = 0;
        for (index, lane) in preset.chains.iter().enumerate() {
            let row = index + 1;
            let connected = index == 0 || index == last;
            if !connected {
                ensure!(
                    lane.in_portid == 0
                        && matches!(lane.out_portid, 0 | 19)
                        && lane.models.iter().all(|b| b.hash == 0),
                    "extra path or blocks on row {row}"
                );
            } else if index != 0 {
                // A row-3 continuation retains the dormant Input 1 value.
                ensure!(matches!(lane.in_portid, 0 | 1), "unexpected row-3 source");
            }
            ensure!(
                lane.split_control_points.len() <= 1
                    && lane
                        .split_control_points
                        .iter()
                        .all(|s| s.split == -1 && s.mix == -1),
                "split or parallel routing on row {row}"
            );
            ensure!(
                matches!(&lane.output_control[..], [ctrl] if ctrl.hash==23000)
                    && matches!(&lane.input_control[..], [ctrl] if ctrl.hash==28000),
                "unknown lane controls on row {row}"
            );
            for ctrl in lane.input_control.iter().chain(&lane.output_control) {
                ensure!(
                    ctrl.params.iter().all(|p| p.expression.unwrap_or(0) == 0),
                    "expression-controlled lane on row {row}"
                );
            }
            let output = format!("R{row}.output_control[0]");
            ensure!(
                value(&snapshot, &format!("{output}.param[3]"), scene)? == 0.0,
                "solo on row {row}"
            );
            if connected {
                ensure!(
                    value(&snapshot, &format!("{output}.param[2]"), scene)? == 0.0,
                    "mute on the test path, row {row}"
                );
            }
            for (column, model) in lane.models.iter().enumerate() {
                let address = format!("R{row}C{}", column + 1);
                let bypass = &preset.bypass[index].columns[column];
                let bypassed_doubler = model.hash == DOUBLER
                    && bypass.scenes.len() == 8
                    && bypass.scenes[scene].bypass
                    && model
                        .bypass_expression
                        .iter()
                        .all(|e| e.expression.unwrap_or(0) == 0)
                    && model.expression_bypass_info.is_empty();
                let disabled_doubler = bypassed_doubler
                    && bypass.scene_mode == Some(false)
                    && bypass.scenes.iter().all(|s| s.bypass);
                let follow = single_source
                    && ((model.hash == ADAPTIVE_GATE && index == 0)
                        || (bypassed_doubler && bypass.scene_mode == Some(true)))
                    && follows_input(model, &snapshot, &address)?;
                ensure!(
                    (model.sidechain_sink_flag != Some(true) || disabled_doubler || follow)
                        && model.sidechain_source_flag != Some(true),
                    "sidechain routing on row {row}"
                );
                if disabled_doubler && model.sidechain_sink_flag == Some(true) {
                    checked_blocks.push(format!("{address} Doubler bypassed in all scenes"));
                } else if follow && bypassed_doubler {
                    checked_blocks.push(format!(
                        "{address} Doubler bypassed in selected scene, Follow Input"
                    ));
                }
                if model.hash == ADAPTIVE_GATE && follow {
                    checked_blocks.push(format!("{address} Adaptive Gate follows the top input"));
                } else if model.hash == 27000 {
                    // Looper X can address physical sockets independently of
                    // the lane. Only accept its last-slot Grid configuration.
                    ensure!(
                        column == 7 && index == last && model.params.len() == 24,
                        "unsupported Looper X layout"
                    );
                    for i in [0, 1, 2, 3, 4, 5, 6, 7, 17, 19, 20] {
                        let p = &model.params[i];
                        ensure!(
                            p.expression.unwrap_or(0) == 0
                                && !p.scene_mode
                                && value(&snapshot, &format!("{address}.param[{i}]"), scene)?
                                    == 0.0,
                            "Looper X must use Grid routing with action switches, clock start and pre-roll off"
                        );
                    }
                    checked_blocks.push(format!("{address} Looper X in Grid mode"));
                } else if model.hash == FX_LOOP {
                    ensure!(
                        isolation.h90_slot.is_some() && loop_active.is_none(),
                        "a single stereo FX Loop requires --h90-slot and H90 readback"
                    );
                    let key = format!("R{row}C{}.bypass", column + 1);
                    let flags = snapshot
                        .scene_controls
                        .get(&key)
                        .context("missing FX Loop state")?;
                    ensure!(
                        snapshot.bypass_modes.get(&key) == Some(&true)
                            || flags.iter().all(|v| v == &flags[0]),
                        "ambiguous FX Loop state"
                    );
                    loop_active = Some(!flags[scene].as_bool().context("unknown FX Loop state")?);
                } else {
                    ensure!(
                        inline_model(model.hash),
                        "unsupported block {} on row {row}",
                        model.hash
                    );
                }
                blocks += usize::from(model.hash != 0);
            }
        }
        ensure!(blocks > 0, "empty signal path");
        let input = port_offset(data, 0, 1, 1)?;
        let output = port_offset(data, last, 2, MULTI_OUT)?;
        let mut output_only = data.to_vec();
        output_only[output] = USB_OUTPUT;
        let mut usb = output_only.clone();
        usb[input] = USB_INPUT;
        let key = format!("R{}.output_control[0]", last + 1);
        Ok(Self {
            input_row: 1,
            output_row: (last + 1) as u32,
            input_gain_db: display(&snapshot, "R1.input_control[0].param[3]", scene)?,
            output_db: display(&snapshot, &format!("{key}.param[0]"), scene)?,
            pan: display(&snapshot, &format!("{key}.param[1]"), scene)?,
            loop_active,
            checked_blocks,
            original: data.to_vec(),
            output_only,
            usb,
        })
    }
}
