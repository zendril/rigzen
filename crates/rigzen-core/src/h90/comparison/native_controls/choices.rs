//! Reviewed zero-based integer choices on the supported firmware.
//! The active menu must match in full, including spelling and order.
//! Excludes feedback, controller sources, sync, transport and dependent modes.
use super::{Kind, PROFILES};

const ROOT: &str = "C,C#,D,D#,E,F,F#,G,G#,A,A#,B";
const SCALE: &str = "Major,Minor,Ionian,Dorian,Phrygian,Lydian,Mixolydian,Aeolian,Locrian,Harmonic Min,Harmonic Maj,Melodic Min";
const CHROMATIC: &str = "Major,Minor,Chromatic,Ionian,Dorian,Phrygian,Lydian,Mixolydian,Aeolian,Locrian,Harmonic Min,Harmonic Maj,Min Pent,Maj Pent,Whole,Melodic Min";
const GLIDE: &str = "-2oct,-P12,-P11,-1oct,-M7,-m7,-M6,-m6,-P5,-Tri,-P4,-M3,-m3,-M2,-m2,Uni,+m2,+M2,+m3,+M3,+P4,+Tri,+P5,+m6,+M6,+m7,+M7,+1oct,+P11,+P12,+2oct";
const VOCAL_GLIDE: &str = "-2oct,-P12,-P11,-1oct,-M7,-m7,-M6,-m6,-P5,-Tri,-P4,-M3,-m3,-M2,-m2,Unison,+m2,+M2,+m3,+M3,+P4,+Tri,+P5,+m6,+M6,+m7,+M7,+1oct,+P11,+P12,+2oct";
const VOICES: &str =
    "-1oct,-7th,-6th,-5th,-4th,-3rd,-2nd,Unison,+2nd,+3rd,+4th,+5th,+6th,+7th,+1oct";
const QUAD: &str = "Off,-2oct,-14th,-13th,-12th,-11th,-10th,-9th,-1oct,-7th,-6th,-5th,-4th,-3rd,-2nd,unison,+2nd,+3rd,+4th,+5th,+6th,+7th,+1oct,+9th,+10th,+11th,+12th,+13th,+14th,+2oct";
const SYNTH: &str = "-Oct,-M7,-m7,-M6,-m6,-P5,-Tri,-P4,-M3,-m3,-M2,-m2,Uni,+m2,+M2,+m3,+M3,+P4,+Tri,+P5,+m6,+M6,+m7,+M7,+Oct";
const WAVE: &str = "Saw,Square,Wide Pulse,Narrow Pulse,Triangle";
const GRAIN: &str = "Sine,Triangle,Square,Peak,Ramp Up,Ramp Down,Samp & Hold";
const BURST: &str = "-Oct,-P5,-P4,Unison,+P4,+P5,+Oct,Random Down,Random Up,Random All";
const PATHS: &str = "Off,A,B,A/B";

// Algorithm, group-six index, working label and ordered menu.
const MENUS: &[(&str, u32, &str, &str)] = &[
    ("Aggravate", 2, "Octave", "Off,On"),
    ("Aggravate", 3, "Thick", "Off,On,More On"),
    ("Aggravate", 8, "Env Shape", "Exponential,Linear"),
    (
        "Bouquet Delay",
        5,
        "LFO Shape",
        "Sine,Fat Sine,Triangle,Square,Saw,Ramp,Random",
    ),
    ("Bouquet Delay", 6, "Delay Mode", "LoFi,Modern"),
    ("Bouquet Delay", 7, "PitchJumpInterval", "m3,M3,P4,P5,Oct"),
    (
        "Bouquet Delay",
        8,
        "Stereo Tap",
        "None,1/16,1/8 Triplet,Dotted 1/16,1/8,1/4 Triplet,Dotted 1/8,1/4,5/16,1/2 Triplet,Dotted 1/4,7/16,1/2,9/16,10/16,Whole Triplet,11/16,Dotted 1/2,13/16,14/16,15/16",
    ),
    ("Cosmic Web", 7, "Pitch A", GLIDE),
    ("Cosmic Web", 8, "Pitch B", GLIDE),
    ("Cosmic Web", 13, "Reverse", PATHS),
    ("Cosmic Web", 14, "Crystals", PATHS),
    ("Cosmic Web", 15, "Ping Pong", PATHS),
    ("Diatonic", 8, "Quant", "Off,On"),
    ("Glitch", 1, "Interrupt", "Off,On"),
    (
        "Glitch",
        2,
        "Glitch Type",
        "Alias,Burst,Clock Jumps,Alias + Burst,Burst + Clock,Alias + Clock,All",
    ),
    (
        "Glitch",
        8,
        "Flux Dest",
        "Off,Alias,Burst,Clock Jumps,Alias + Burst,Burst + Clock,Alias + Clock,All",
    ),
    ("Glitch", 12, "Burst Pitch", BURST),
    ("Glitch", 13, "Clock Target", "8,9,12,16,18,24,32,36"),
    ("GrainMod", 10, "Trig Shape", GRAIN),
    ("GrainMod", 14, "Dur Shape", GRAIN),
    ("GrainMod", 18, "Filter Shape", GRAIN),
    ("Head Space", 2, "Speed", "Half,Full"),
    ("MicroPitch", 6, "Shape", "-ENV,LFO,+ENV"),
    ("PolyFlex", 3, "Shift A", GLIDE),
    ("PolyFlex", 4, "Flex A", GLIDE),
    ("PolyFlex", 6, "Shift B", GLIDE),
    ("PolyFlex", 7, "Flex B", GLIDE),
    ("PolySynth", 6, "LFO Dest", "Cutoff,Volume,Pitch,PWM,Detune"),
    (
        "PolySynth",
        9,
        "LFO Shape",
        "Sine,Triangle,Square,Peak,Ramp Up,Ramp Down,Random,Samp & Hold",
    ),
    ("PolySynth", 15, "Shift 1", SYNTH),
    ("PolySynth", 16, "Shift 2", SYNTH),
    ("PolySynth", 17, "Shift 3", SYNTH),
    ("PolySynth", 18, "Wave 1", WAVE),
    ("PolySynth", 19, "Wave 2", WAVE),
    ("PolySynth", 20, "Wave 3", WAVE),
    ("Polyphony", 3, "Shift A", GLIDE),
    ("Polyphony", 5, "Shift B", GLIDE),
    ("Polyphony", 13, "Inst Type", "Pitched,Percussive"),
    (
        "Prism Shift",
        1,
        "Arp Type",
        "Rising,Falling,Falling/Rising,Rising/Falling",
    ),
    (
        "Prism Shift",
        3,
        "Shift Type",
        "-1oct +1oct,-P4 +P5,-P5 +P4,+1oct +2oct,+P5 +P12,+P4 +P11",
    ),
    (
        "Prism Shift",
        4,
        "Arp Order",
        "L-M-H,L-H-M,M-L-H,M-H-L,H-L-M,H-M-L",
    ),
    ("Quadravox", 8, "Quant", "Off,On"),
    ("Quadravox+", 2, "Quant", "off,on"),
    ("Quadravox+", 3, "Root", ROOT),
    ("Quadravox+", 4, "Scale", SCALE),
    (
        "Quadravox+",
        8,
        "Spread",
        "AB......CD,A..B..C..D,A...BC...D,.A..BC..D.,..A.BC.D..,...ABCD...",
    ),
    ("Quadravox+", 9, "ShiftA", QUAD),
    ("Quadravox+", 10, "Shift B", QUAD),
    ("Quadravox+", 11, "ShiftC", QUAD),
    ("Quadravox+", 12, "Shift D", QUAD),
    ("Quadravox+", 18, "Glide A", GLIDE),
    ("Quadravox+", 19, "Glide B", GLIDE),
    ("Quadravox+", 20, "Glide C", GLIDE),
    ("Quadravox+", 21, "Glide D", GLIDE),
    (
        "SP2016 Reverb",
        1,
        "ReverbType",
        "Vntg St Room,Vntg Room,Vntg Plate,Mdrn St Room,Mdrn Room,Mdrn Plate",
    ),
    ("Sculpt", 11, "Stereo Mode", "Dual Mono,Split"),
    ("Spring", 4, "Spring Type", "Small,Large"),
    ("Spring", 9, "Tremolo", "Pre,Post"),
    ("Sticky Tape", 6, "Tape Speed", "1.875,3.75,7.5,15.0,30.0"),
    ("Stutter", 1, "Interrupt", "Off,On"),
    ("Stutter", 10, "Pitch", BURST),
    (
        "Stutter",
        15,
        "LFO Dest",
        "Smear,Detune,Filter,Smear+Detune,Smear+Filter,Detune+Filter,All",
    ),
    (
        "Stutter",
        18,
        "LFO Shape",
        "Sine,Triangle,Square,Peak,Ramp,Random,Samp & Hold",
    ),
    ("VocalShift", 1, "Root", ROOT),
    ("VocalShift", 2, "Scale", SCALE),
    ("VocalShift", 4, "Quant", "off,on"),
    ("VocalShift", 6, "Shift A", VOICES),
    ("VocalShift", 7, "Shift B", VOICES),
    ("VocalShift", 8, "Shift C", VOICES),
    ("VocalShift", 24, "Glide A", VOCAL_GLIDE),
    ("VocalShift", 25, "Glide B", VOCAL_GLIDE),
    ("VocalShift", 26, "Glide C", VOCAL_GLIDE),
    ("VocalShift", 30, "Latency", "High,Low"),
    ("VocalShift", 32, "Hold", "A,B,C,A+B,A+C,B+C,A+B+C"),
    ("VocalShiftMIDI", 1, "Root", ROOT),
    ("VocalShiftMIDI", 2, "Scale", CHROMATIC),
    ("VocalShiftMIDI", 4, "Quant", "off,on"),
    ("VocalShiftMIDI", 9, "Spread", "Narrow,Medium,Wide"),
    ("VocalShiftMIDI", 21, "Latency", "High,Low"),
    ("VocalTune", 0, "Root", ROOT),
    ("VocalTune", 1, "Scale", CHROMATIC),
    ("WeedWacker", 6, "Stage 2", "Off,On"),
];

pub(in crate::h90) fn menu(
    algorithm: &str,
    index: u32,
    object: &str,
    label: &str,
) -> Option<&'static str> {
    let expected = match (algorithm, index) {
        ("Spring", 4) => "styp-obj",
        ("Spring", 9) => "trpp-obj",
        _ => {
            let knob = PROFILES
                .effects
                .get(algorithm)?
                .controls
                .get(index as usize)?;
            // Legacy integer knobs store an ordinal in the algorithm JSON.
            // Never infer the saved key by stripping a suffix from an object.
            let saved = match (algorithm, index) {
                ("Diatonic" | "Quadravox", 8) => "Quant",
                ("MicroPitch", 6) => "shape",
                ("Sculpt", 11) => "stereo_mode",
                _ => &knob.object,
            };
            if knob.kind != Kind::Integer || knob.saved.as_deref() != Some(saved) {
                return None;
            }
            &knob.object
        }
    };
    if expected != object {
        return None;
    }
    MENUS.iter().find_map(|&(name, i, key, options)| {
        ((name, i, key) == (algorithm, index, label)).then_some(options)
    })
}

/// Saved object effects use the same reviewed ordinals. A library caller
/// still has to prove the directory, saved type and absence of a mapping.
pub(in crate::h90) fn object_menus(
    algorithm: &str,
    code: u32,
) -> impl Iterator<Item = (&'static str, &'static str, &'static str)> + '_ {
    MENUS.iter().filter_map(move |&(name, i, label, options)| {
        if name != algorithm || PROFILES.version != 1 || PROFILES.firmware != crate::firmware::H90 {
            return None;
        }
        let layout = PROFILES.effects.get(name)?;
        if layout.code != code || layout.product.is_some() || layout.version.is_some() {
            return None;
        }
        let key = layout.controls.get(i as usize)?.object.as_str();
        (menu(name, i, key, label) == Some(options)).then_some((label, key, options))
    })
}

#[test]
fn registered_menus_bind_unique_integer_controls_and_ordered_labels() {
    let mut addresses = std::collections::BTreeSet::new();
    for &(name, i, label, labels) in MENUS {
        let object = match (name, i) {
            ("Spring", 4) => "styp-obj",
            ("Spring", 9) => "trpp-obj",
            _ => &PROFILES.effects[name].controls[i as usize].object,
        };
        assert!(addresses.insert((name, i)));
        assert_eq!(menu(name, i, object, label), Some(labels));
        assert_eq!(menu(name, i, "wrong", label), None);
        let values = labels.split(',').collect::<std::collections::BTreeSet<_>>();
        assert!((2..=31).contains(&values.len()));
        assert_eq!(values.len(), labels.split(',').count());
        assert!(!values.contains(""));
    }
}
