//! Separate test points for legacy display knobs. These bounds identify
//! the widget. They do not define an input range, a label mapping or a
//! text-entry command. Never test feedback, transport or controller sources.
use super::{Row, Target, Value, matched};
use std::collections::BTreeMap;

pub(in crate::h90::install) struct Trial {
    pub target: Target,
    pub position: f32,
}

// Like the numeric registry, each row extends the firmware-specific
// comparison profile, which pins the product, version, object and saved key.
// Exclude selectors even when they have a numeric position. Some change
// routing (pre/post), a waveform, a scale or an entire sequence.
const KNOBS: &[(&str, u32, &str, f32, f32)] = &[
    ("Band Delay", 1, "Delay Mix", 0., 100.),
    ("CrushStation", 4, "Octaves", 0., 400.),
    ("Crystals", 1, "Pitch Mix", 0., 100.),
    ("Diatonic", 1, "Pitch Mix", 0., 100.),
    ("Diatonic", 2, "Pitch A", 0., 29.),
    ("Diatonic", 3, "Pitch B", 0., 29.),
    ("Digital Delay", 1, "Delay Mix", 0., 100.),
    ("DualVerb", 1, "A/B Mix", 0., 103.),
    ("DualVerb", 9, "Resonance", 0., 40.),
    ("Ducked Delay", 1, "Delay Mix", 0., 100.),
    ("Ducked Delay", 6, "Ratio", 2., 10.),
    ("EQ Compressor", 7, "Treble", -12., 12.),
    ("Filter Pong", 1, "Delay Mix", 0., 100.),
    ("H910 H949", 1, "Pitch Mix", 0., 100.),
    ("HarModulator", 1, "Pitch Mix", 0., 100.),
    ("HarModulator", 2, "Pitch A", 0., 72.),
    ("HarModulator", 3, "Pitch B", 0., 72.),
    ("HarPeggiator", 1, "Arp Mix", 0., 100.),
    ("Harmadillo", 4, "X-Overlap", 0., 200.),
    ("Harmadillo", 6, "Env Depth", 0., 200.),
    ("Harmadillo", 7, "Env Rate", 0., 200.),
    ("Harmadillo", 8, "Env X-Over", 0., 200.),
    ("HotSawz", 2, "Cutoff", 0., 1.),
    ("MicroPitch", 1, "Pitch Mix", 0., 100.),
    ("Mod Delay", 1, "Delay Mix", 0., 100.),
    ("MultiTap", 1, "Delay Mix", 0., 100.),
    ("Octaver", 2, "Oct-Fuzz Mix", 0., 100.),
    ("PitchFlex", 5, "Toe A", 0., 49.),
    ("PitchFlex", 6, "Toe B", 0., 49.),
    ("PitchFuzz", 3, "Pitch A", 0., 51.),
    ("PitchFuzz", 4, "Pitch B", 0., 51.),
    ("PitchFuzz", 5, "Pitch C", 0., 51.),
    ("Quadravox", 1, "Pitch Mix", 0., 100.),
    ("Quadravox", 2, "Pitch A", 0., 29.),
    ("Resonator", 6, "Note 1", 0., 36.),
    ("Resonator", 7, "Note 2", 0., 36.),
    ("Resonator", 8, "Note 3", 0., 36.),
    ("Resonator", 9, "Note 4", 0., 36.),
    ("Reverse", 1, "Delay Mix", 0., 100.),
    ("RingMod", 2, "Pitch", -1200., 1200.),
    ("Room", 4, "Reflection", 0., 100.),
    ("Rotary", 2, "Rot/Hrn Mix", 0., 198.),
    ("Sculpt", 1, "Band Mix", 0., 100.),
    ("Sculpt", 8, "Env Filter", 0., 99.),
    ("Synthonizer", 1, "Vox Mix", 0., 100.),
    ("Synthonizer", 6, "Attack A", 0., 20.),
    ("Synthonizer", 7, "Attack B", 0., 10.),
    ("TremoloVerb", 5, "Stereo Depth", 0., 200.),
    ("TriceraChorus", 7, "Detune", 0., 640.),
    ("Vintage Delay", 1, "Delay Mix", 0., 100.),
];

pub(super) fn proposal(
    algorithm: &str,
    row: &Row,
    controls: &[Value],
    fields: &BTreeMap<&str, &str>,
) -> Option<f32> {
    let position = row.position?;
    let tested = if position >= 0.5 { 0.25 } else { 0.75 };
    let resolution = row.resolution?;
    let checked = matched(row, controls)?;
    let saved_key = checked["key"].as_str()?;
    let key = (
        algorithm,
        row.address[2],
        row.name.as_str(),
        row.min,
        row.max,
    );
    if algorithm == "TremoloVerb"
        && row.address[2] == 5
        && (row.object != "tjknobs-knob3"
            || row.value != 200.
            || position != 1.
            || row.display.as_deref() != Some("99"))
    {
        return None;
    }
    if !KNOBS.contains(&key)
        || row.widget != 31
        || !row.legacy_position
        || !row.float
        || row.tempo
        || !row.object.starts_with("tjknobs-knob")
        || !row.choices.is_empty()
        || !row
            .display
            .as_ref()
            .is_some_and(|s| !s.is_empty() && !s.chars().any(char::is_control))
        || !(resolution > 0. && resolution <= 1.)
        || (tested / resolution).round() * resolution != tested
        || checked["status"] != "exact"
        || checked["saved"].as_f64()?.to_bits() != f64::from(row.value).to_bits()
        || !checked["linked"].as_object()?.is_empty()
        || fields.get(saved_key)? != &row.object.as_str()
        || controls.iter().filter(|r| r["key"] == saved_key).count() != 1
    {
        return None;
    }
    // Only try a starting point whose two recorded numbers round trip
    // exactly under the legacy linear scale. This is an exclusion test for
    // reversal risk. Neither the request nor the proof uses a derived scalar.
    let span = f64::from(row.max) - f64::from(row.min);
    let low = f64::from(row.min);
    if (((f64::from(row.value) - low) / span) as f32).to_bits() != position.to_bits()
        || ((f64::from(position) * span + low) as f32).to_bits() != row.value.to_bits()
    {
        return None;
    }
    Some(tested)
}
