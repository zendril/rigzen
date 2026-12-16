//! Read-only descriptions. A label here does not supply an edit conversion.
//! A selector is valid only on an exact native float32 step.
use serde_json::Value;

pub(super) enum Observation {
    Switch(&'static str),
    Selector(&'static str, &'static [&'static str]),
    Mic,
    Raw(&'static str, &'static str),
}

const NOTES: &[&str] = &[
    "1/64T", "1/64", "1/32T", "1/64D", "1/32", "1/16T", "1/32D", "1/16", "1/8T", "1/16D", "1/8",
    "1/4T", "1/8D", "1/4", "1/2T", "1/4D", "1/2", "1/1T", "1/2D", "1/1", "1/1D",
];
const SLOPE: &[&str] = &[
    "Flat", "-6", "-12", "-18", "-24", "-30", "-36", "-42", "-48",
];

pub(super) fn choice(value: &Value, choices: &'static [&'static str]) -> Option<&'static str> {
    let raw = value.get("float_value")?.as_f64()? as f32;
    if !(0.0..=1.0).contains(&raw) {
        return None;
    }
    let last = (choices.len() - 1) as f32;
    let step = (raw * last).round();
    (raw == step / last).then_some(())?;
    choices.get(step as usize).copied()
}

pub(super) fn read_only(model: u32, index: usize) -> Option<Observation> {
    use Observation::*;
    Some(match (model, index) {
        (45, 1) => Switch("BOOST"),
        (45, 2) => Switch("MUTE TRIG"),
        (46, 3) => Selector("MODEL", &["TS", "BB"]),
        (1028, 0) => Switch("FAT"),
        (1028, 1) => Switch("C45"),
        (1028, 3) => Switch("VOICE"),
        (1028, 4) => Switch("SAT"),
        (1139, 7..=9) => Raw("DUMMY", "reserved"),
        (1181 | 1183, 1) => Switch("BRIGHT"),
        (1183, 0) => Selector("INPUT", &["NORMAL", "FET"]),
        (1183, 2) => Switch("MID"),
        (4003, 0) => Selector("HPF SLOPE", SLOPE),
        (4003, 2) => Selector("LPF SLOPE", SLOPE),
        (4005, 11) => Raw("Q", "hidden_control"),
        (5005, 6) | (6012, 23) | (28000, 2) => Raw("GAIN REDUCTION", "meter"),
        (5011, 3) => Switch("HIGH CUT"),
        (6012, 1) => Switch("SYNC L"),
        (6012, 2) => Selector("SYNC NOTE L", NOTES),
        (6012, 6) => Switch("SYNC R"),
        (6012, 7) => Selector("SYNC NOTE R", NOTES),
        (6012, 14) => Switch("LINK FBACK"),
        (6012, 15) | (8012, 8) | (13008, 3) => Switch("TRAILS"),
        (6012, 17) => Selector("DYN MODE", &["Off", "Duck", "Gate"]),
        (6012, 24) => Raw("STEREO WIDTH", "hidden_control"),
        (7024, 2) => Switch("SYNC"),
        (7024, 3) => Selector("SYNC NOTE", &NOTES[7..]),
        (7024, 5) => Selector("TYPE", &["CE2-C", "CE1-C", "CE1-V"]),
        (10002 | 10004, 1) => Selector("STEREO", &["Normal", "Split"]),
        (10004, 0) => Selector("TYPE", &["Balance", "A/B", "Crossover"]),
        (10004, 3) => Raw("LEVEL TO A", "unverified_limits"),
        (10004, 4) => Raw("LEVEL TO B", "unverified_limits"),
        (10004, 5) => Raw("FREQUENCY", "unverified_limits"),
        (10004, 6) => Selector("MODE", &["Regular", "Invert"]),
        (11000, 4) => Switch("PHASE"),
        (11000, 6) => Raw("SPLIT MODE", "hidden_control"),
        (12025 | 12033 | 12036 | 12079 | 12081 | 32078, i) => match i {
            0 | 8 => Switch("MIC BYPASS"),
            1 | 9 => Mic,
            2 | 10 => Raw("LEVEL", "unverified_cab_level_limits"),
            6 | 14 => Switch("POLARITY"),
            7 | 15 => Switch("GRID MODE"),
            19 | 20 if matches!(model, 12025 | 12033 | 12036) => Raw("IR NAME", "asset_reference"),
            _ if matches!(model, 12025 | 12033 | 12036) => return None,
            19 => Raw("ROOM MIX", "hidden_control"),
            20 => Raw("PRE DELAY", "hidden_control"),
            21 => Raw("REV HI PASS", "hidden_control"),
            22 => Raw("REV LOW PASS", "hidden_control"),
            23 => Selector("ROOM SIZE", &["Small", "Med", "Large"]),
            24 => Switch("ROOM LEFT"),
            26 => Switch("ROOM RIGHT"),
            28 => Switch("PLUGIN MODE"),
            29 | 30 => Raw("IR NAME", "asset_reference"),
            _ => return None,
        },
        (13008, 0) => Raw("SEND LEV", "unverified_loop_limits"),
        (13008, 1) => Raw("RET LEV", "unverified_loop_limits"),
        (16005, 2) => Switch("PHASE INVERT"),
        (18001, 1) => Raw("PITCH COARSE", "unverified_quantization"),
        (18001, 2) => Raw("PITCH FINE", "unverified_quantization"),
        (23000, 2) => Switch("MUTE"),
        (23000, 3) => Switch("SOLO"),
        (24003, 5) => Raw("FREQ", "unresolved_LOG_SKEW"),
        (24003, 7) => Raw("RESO", "unresolved_LOG_SKEW"),
        (28000, 1) => Switch("BYPASS"),
        _ => return None,
    })
}
