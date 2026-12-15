//! Selected CorOS 4.1 model controls with known display conversions.
//! Raw values remain authoritative. A knob scale is not a measured gain.
use serde::Serialize;

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Range {
    pub name: &'static str,
    pub unit: &'static str,
    pub min: f64,
    pub max: f64,
    pub skew: f64,
}

impl Range {
    pub fn normalize(&self, value: f64) -> Option<f64> {
        (self.min..=self.max)
            .contains(&value)
            .then(|| ((value - self.min) / (self.max - self.min)).powf(self.skew))
    }
    pub fn display(&self, raw: f64) -> Option<f64> {
        (0.0..=1.0)
            .contains(&raw)
            .then(|| self.min + (self.max - self.min) * raw.powf(self.skew.recip()))
    }
}

pub fn model_name(id: u32) -> Option<&'static str> {
    Some(match id {
        45 => "John Mayer Justa Boost",
        46 => "John Mayer Tealbreaker",
        1139 => "CA John's 2C Ch1",
        1181 => "John Mayer Smooth Operator",
        1183 => "John Mayer Headroom Hero",
        4003 => "Low-High Cut",
        4005 => "Graphic-9",
        5005 => "VCA Comp (M)",
        10002 => "Splitter Balance",
        10004 => "Splitter",
        11000 => "Mixer",
        12033 => "412 CA Trad S H30 15 (M)",
        12079 => "John Mayer Smooth Operator Cab (M)",
        12081 => "John Mayer Headroom Hero Cab (M)",
        13008 => "FX Loop 1/2",
        16005 => "Gain",
        23000 => "LaneOutputControl",
        28000 => "Input Gate Control",
        _ => return None,
    })
}

/// Only continuous controls with established bounds. Switch ordinals and unresolved
/// symbolic ranges (e.g. mic levels, loop trims) must never be normalized here.
pub fn range(id: u32, index: usize) -> Option<Range> {
    let knob = |name| (name, "knob", 0., 10., 1.);
    let level = |name| (name, "dB", -40., 12., 1.);
    let (name, unit, min, max, skew) = match (id, index) {
        (45, 0) => knob("VOLUME"),
        (46, 0..=2) => knob(["GAIN", "TONE", "LEVEL"][index]),
        (1139, 0..=5) => knob(["GAIN", "MASTER", "BASS", "MID", "TREBLE", "PRESENCE"][index]),
        (1181, 0 | 2 | 3) => (
            match index {
                0 => "VOLUME",
                2 => "BASS",
                _ => "TREBLE",
            },
            "knob",
            1.,
            10.,
            1.,
        ),
        (1183, 3..=7) => knob(["GAIN", "BASS", "MIDDLE", "TREBLE", "MASTER"][index - 3]),
        (1139, 6) | (1181, 4) | (1183, 8) => ("OUTPUT", "dB", -60., 12., 3.8018),
        (16005, 0) => ("LEVEL", "dB", -60., 12., 3.8018),
        (16005, 1) => ("PAN", "pan", -1., 1., 1.),
        (4003, 1 | 3) => (
            if index == 1 { "HPF FREQ" } else { "LPF FREQ" },
            "Hz",
            20.,
            20000.,
            0.3,
        ),
        (4003, 4) | (4005, 12) => ("OUTPUT", "dB", -20., 20., 1.),
        (4005, 0) => ("HPF", "Hz", 19., 500., 0.6),
        (4005, 1..=9) => (
            [
                "65Hz", "125Hz", "250Hz", "500Hz", "1kHz", "2kHz", "4kHz", "8kHz", "16kHz",
            ][index - 1],
            "dB",
            -12.,
            12.,
            1.,
        ),
        (4005, 10) => ("LPF", "Hz", 1000., 20001., 0.6),
        (5005, 0) => ("THRESHOLD", "dB", -60., 12., 1.),
        (5005, 1) => ("RATIO", "ratio", 2., 10., 0.6),
        (5005, 2) => ("ATTACK", "ms", 5., 250., 0.6),
        (5005, 3) => ("RELEASE", "ms", 50., 1200., 0.6),
        (5005, 4) => ("MAKEUP", "dB", -48., 48., 1.),
        (5005, 5) | (13008, 2) => ("MIX", "%", 0., 100., 1.),
        (11000, 0) => level("LEVEL A"),
        (11000, 2) => level("LEVEL B"),
        (11000, 1) => knob("PAN A"),
        (11000, 3) => knob("PAN B"),
        (11000, 5) => level("MIXER LEVEL"),
        (12033 | 12079 | 12081, 3 | 11) => knob("PAN"),
        (12033 | 12079 | 12081, 4 | 5 | 12 | 13) => (
            if index == 4 || index == 12 {
                "DISTANCE"
            } else {
                "POSITION"
            },
            "position",
            0.,
            if id == 12033 { 10. } else { 1. },
            1.,
        ),
        (12033 | 12079 | 12081, 16) => ("HPF", "Hz", 20., 500., 0.3),
        (12033 | 12079 | 12081, 17) => ("LPF", "Hz", 500., 20000., 0.3),
        (12033 | 12079 | 12081, 18) => ("OUTPUT VOLUME", "dB", -96., 12., 4.93),
        (12079 | 12081, 25 | 27) => (
            if index == 25 {
                "ROOM L LEVEL"
            } else {
                "ROOM R LEVEL"
            },
            "dB",
            -40.,
            6.,
            1.21,
        ),
        (23000, 0) => level("VOLUME"),
        (23000, 1) => ("PAN", "pan", 0., 1., 1.),
        (28000, 0) => ("NOISE REDUCTION", "%", 0., 100., 1.),
        (28000, 3) => ("INPUT GAIN", "dB", -24., 24., 1.),
        _ => return None,
    };
    Some(Range {
        name,
        unit,
        min,
        max,
        skew,
    })
}
