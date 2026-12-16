//! Minimal field projection of QC BinaryPreset. Never serialize this back to hardware.
//! The grid and each parameter list are positional, even when IDs repeat.
//! Personal identifiers, cloud metadata and opaque fields are deliberately skipped.
use anyhow::{Context, Result, ensure};
use prost::{Message, Oneof};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Deserialize, Message)]
pub(super) struct Preset {
    #[prost(string, tag = "2")]
    pub name: String,
    #[prost(uint32, optional, tag = "7")]
    pub default_scene: Option<u32>,
    #[prost(message, repeated, tag = "11")]
    pub chains: Vec<Chain>,
    #[prost(string, repeated, tag = "15")]
    pub scene_labels: Vec<String>,
    #[serde(default)]
    #[prost(message, repeated, tag = "16")]
    pub midi_messages: Vec<MidiMessage>,
    #[serde(default)]
    #[prost(message, repeated, tag = "17")]
    pub midi_messages_general: Vec<MidiMessage>,
    #[prost(message, repeated, tag = "18")]
    pub bypass: Vec<BypassRow>,
    #[serde(default)]
    #[prost(message, repeated, tag = "33")]
    pub midi_messages_general_v2: Vec<MidiMessage>,
}

/// Raw native fields indexed by table and slot. Unused parameters may hold u32::MAX.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Message)]
#[serde(default)]
pub struct MidiMessage {
    #[serde(rename = "type")]
    #[prost(uint32, tag = "1")]
    pub kind: u32,
    #[prost(uint32, tag = "2")]
    pub channel: u32,
    #[prost(uint32, tag = "3")]
    pub param1: u32,
    #[prost(uint32, tag = "4")]
    pub param2: u32,
    #[prost(uint32, tag = "5")]
    pub param3: u32,
}

#[derive(Deserialize, Message)]
pub(super) struct Chain {
    #[prost(uint32, tag = "1")]
    pub in_portid: u32,
    #[prost(uint32, tag = "2")]
    pub out_portid: u32,
    #[prost(message, repeated, tag = "5")]
    pub models: Vec<Block>,
    #[serde(default)]
    #[prost(message, repeated, tag = "6")]
    pub split_control_points: Vec<Split>,
    #[serde(default)]
    #[prost(message, repeated, tag = "7")]
    pub splitter: Vec<Block>,
    #[serde(default)]
    #[prost(message, repeated, tag = "8")]
    pub mixer: Vec<Block>,
    #[serde(default)]
    #[prost(message, repeated, tag = "9")]
    pub output_control: Vec<Block>,
    #[serde(default, rename = "splitBypass")]
    #[prost(message, repeated, tag = "10")]
    pub split_bypass: Vec<Flag>,
    #[serde(default, rename = "mixBypass")]
    #[prost(message, repeated, tag = "11")]
    pub mix_bypass: Vec<Flag>,
    #[serde(default)]
    #[prost(message, repeated, tag = "12")]
    pub combined_splitter: Vec<Block>,
    #[serde(default)]
    #[prost(message, repeated, tag = "13")]
    pub input_control: Vec<Block>,
}

#[derive(Deserialize, Serialize, Message)]
pub(super) struct Split {
    #[prost(int32, tag = "1")]
    pub split: i32,
    #[prost(int32, tag = "2")]
    pub mix: i32,
}

#[derive(Deserialize, Message)]
#[serde(default)]
pub(super) struct Block {
    #[prost(uint32, tag = "1")]
    pub hash: u32,
    #[prost(message, repeated, tag = "2")]
    pub params: Vec<Param>,
}

#[derive(Deserialize, Message)]
#[serde(default)]
pub(super) struct Param {
    #[prost(bool, tag = "4")]
    pub scene_mode: bool,
    #[prost(message, repeated, tag = "5")]
    pub param_values: Vec<ParamValue>,
}

#[derive(Deserialize, Message)]
#[serde(transparent)]
pub(super) struct ParamValue {
    #[prost(oneof = "Scalar", tags = "1,2,3")]
    value: Option<Scalar>,
}

#[derive(Deserialize, Oneof)]
enum Scalar {
    #[prost(int32, tag = "1")]
    #[serde(rename = "int_value")]
    Int(i32),
    #[prost(float, tag = "2")]
    #[serde(rename = "float_value")]
    Float(f32),
    #[prost(string, tag = "3")]
    #[serde(rename = "string_value")]
    Text(String),
}

impl ParamValue {
    pub fn into_raw(self) -> Result<Value> {
        Ok(match self.value.context("missing typed parameter value")? {
            Scalar::Int(n) => json!({"int_value":n}),
            Scalar::Text(s) => json!({"string_value":s}),
            Scalar::Float(n) => {
                ensure!(n.is_finite(), "non-finite QC float");
                // Emit the shortest decimal that round-trips as a native float32.
                // Direct f32 -> Value widens to f64 and invents visible digits.
                let raw: Value = serde_json::from_str(&serde_json::to_string(&n)?)?;
                json!({"float_value":raw})
            }
        })
    }
}

#[derive(Deserialize, Message)]
pub(super) struct BypassRow {
    #[serde(rename = "colBypass")]
    #[prost(message, repeated, tag = "1")]
    pub columns: Vec<Bypass>,
}
#[derive(Deserialize, Message)]
pub(super) struct Bypass {
    #[serde(default, rename = "sceneMode", alias = "scene_mode")]
    #[prost(bool, optional, tag = "3")]
    pub scene_mode: Option<bool>,
    #[serde(default, rename = "sceneBypass")]
    #[prost(message, repeated, tag = "1")]
    pub scenes: Vec<Flag>,
}
#[derive(Deserialize, Message)]
pub(super) struct Flag {
    // An existing empty record encodes false in proto3.
    #[serde(default)]
    #[prost(bool, tag = "1")]
    pub bypass: bool,
}
