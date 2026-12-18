//! Minimal field projection of QC BinaryPreset. Never serialize this back to hardware.
//! The grid and each parameter list are positional, even when IDs repeat.
//! Personal identifiers, cloud metadata and opaque fields are deliberately skipped.
use anyhow::{Context, Result, ensure};
use prost::{Message, Oneof};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Deserialize, Message)]
pub(super) struct Preset {
    #[prost(string, tag = "2")]
    pub name: String,
    #[serde(default)]
    #[prost(float, optional, tag = "5")]
    pub volume: Option<f32>,
    #[serde(default)]
    #[prost(float, optional, tag = "6")]
    pub pan: Option<f32>,
    #[serde(default)]
    #[prost(uint32, optional, tag = "10")]
    pub tempo: Option<u32>,
    #[serde(default)]
    #[prost(message, repeated, tag = "13")]
    pub legacy_stomp_mode_stomp_data: Vec<LegacyStomp>,
    #[serde(default)]
    #[prost(uint32, repeated, tag = "14")]
    pub scene_tempo: Vec<u32>,
    #[serde(default, rename = "tempoProgramData", alias = "tempo_program_data")]
    #[prost(message, repeated, tag = "19")]
    pub tempo_program_data: Vec<Block>,
    #[serde(default)]
    #[prost(message, repeated, tag = "27")]
    pub stomp_mode_assignments: Vec<Stomp>,
    #[serde(default)]
    #[prost(uint32, repeated, tag = "31")]
    pub scene_colors: Vec<u32>,
    #[serde(default)]
    #[prost(btree_map = "uint32,string", tag = "32")]
    pub stomp_labels: BTreeMap<u32, String>,
    #[serde(default)]
    #[prost(btree_map = "uint32,string", tag = "34")]
    pub single_stomp_labels: BTreeMap<u32, String>,
    #[serde(default)]
    #[prost(btree_map = "uint32,bool", tag = "35")]
    pub stomp_is_momentary: BTreeMap<u32, bool>,
    #[serde(default)]
    #[prost(bool, optional, tag = "36")]
    pub side_chain_follow_exists: Option<bool>,
    #[serde(default)]
    #[prost(uint32, repeated, tag = "20")]
    pub layout_code_1: Vec<u32>,
    #[serde(default)]
    #[prost(uint32, repeated, tag = "21")]
    pub layout_code_2: Vec<u32>,
    #[serde(default)]
    #[prost(string, repeated, tag = "22")]
    pub created_version: Vec<String>,
    #[serde(default)]
    #[prost(string, repeated, tag = "23")]
    pub modified_version: Vec<String>,
    #[serde(default)]
    #[prost(string, repeated, tag = "24")]
    pub oldest_compatible_version: Vec<String>,
    #[serde(default)]
    #[prost(uint32, repeated, tag = "29")]
    pub recompile_code_1: Vec<u32>,
    #[serde(default)]
    #[prost(uint32, repeated, tag = "30")]
    pub recompile_code_2: Vec<u32>,
    #[serde(default)]
    #[prost(bool, optional, tag = "37")]
    pub migration_flag: Option<bool>,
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
    #[prost(uint32, required, tag = "1")]
    pub in_portid: u32,
    #[prost(uint32, required, tag = "2")]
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

#[derive(Clone, PartialEq, Deserialize, Serialize, Message)]
pub(super) struct Split {
    #[prost(int32, tag = "1")]
    pub split: i32,
    #[prost(int32, tag = "2")]
    pub mix: i32,
}

#[derive(Deserialize, Message)]
#[serde(default)]
pub(super) struct Block {
    #[prost(uint32, required, tag = "1")]
    pub hash: u32,
    #[prost(message, repeated, tag = "2")]
    pub params: Vec<Param>,
    #[prost(message, repeated, tag = "3")]
    pub bypass_expression: Vec<Expression>,
    #[prost(bool, optional, tag = "6")]
    pub notify_flag: Option<bool>,
    #[prost(message, repeated, tag = "4")]
    pub expression_bypass_info: Vec<BypassInfo>,
    #[prost(bool, optional, tag = "7")]
    pub sidechain_sink_flag: Option<bool>,
    #[prost(bool, optional, tag = "8")]
    pub sidechain_source_flag: Option<bool>,
}

#[derive(Deserialize, Message)]
#[serde(default)]
pub(super) struct Param {
    #[prost(int32, optional, tag = "1")]
    pub expression: Option<i32>,
    #[prost(float, optional, tag = "2")]
    pub expression_min: Option<f32>,
    #[prost(float, optional, tag = "3")]
    pub expression_max: Option<f32>,
    #[prost(bool, optional, tag = "7")]
    pub is_led: Option<bool>,
    #[prost(string, repeated, tag = "8")]
    pub dynamic_steps: Vec<String>,
    #[prost(string, repeated, tag = "9")]
    pub dynamic_icons: Vec<String>,
    #[prost(string, repeated, tag = "10")]
    pub dynamic_metadata: Vec<String>,
    #[prost(bool, required, tag = "4")]
    pub scene_mode: bool,
    #[prost(message, repeated, tag = "5")]
    pub param_values: Vec<ParamValue>,
}

#[derive(Clone, Serialize, Deserialize, Message)]
#[serde(transparent)]
pub(super) struct ParamValue {
    #[prost(oneof = "Scalar", tags = "1,2,3")]
    value: Option<Scalar>,
}

#[derive(Clone, Serialize, Deserialize, Oneof)]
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
    pub(super) fn from_text(text: String) -> Self {
        Self {
            value: Some(Scalar::Text(text)),
        }
    }
    pub(super) fn normalized(&self) -> Result<f32> {
        if let Some(Scalar::Float(n)) = self.value
            && (0.0..=1.0).contains(&n)
        {
            return Ok(n);
        }
        anyhow::bail!("expected normalized QC float")
    }
    pub(super) fn from_float(n: f32) -> Self {
        Self {
            value: Some(Scalar::Float(n)),
        }
    }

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
#[derive(Clone, Deserialize, Message, PartialEq)]
pub(super) struct Flag {
    // An existing empty record encodes false in proto3.
    #[serde(default)]
    #[prost(bool, tag = "1")]
    pub bypass: bool,
}

#[derive(Deserialize, Serialize, Message)]
#[serde(default)]
pub(super) struct LegacyStomp {
    #[prost(uint32, tag = "1")]
    pub row: u32,
    #[prost(uint32, tag = "2")]
    pub column: u32,
}
#[derive(Clone, PartialEq, Deserialize, Serialize, Message)]
#[serde(default)]
pub(super) struct Stomp {
    #[prost(uint32, tag = "1")]
    pub row: u32,
    #[prost(uint32, tag = "2")]
    pub column: u32,
    #[prost(uint32, tag = "3")]
    pub stomp_index: u32,
    #[prost(int32, optional, tag = "4")]
    #[serde(rename = "type", deserialize_with = "stomp_kind")]
    pub kind: Option<i32>,
}

fn stomp_kind<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<i32>, D::Error> {
    use serde::de::Error;
    let val = Value::deserialize(d)?;
    match val.as_str() {
        Some("PRIMARY") => Ok(Some(0)),
        Some("SECONDARY") => Ok(Some(1)),
        _ => serde_json::from_value(val).map_err(D::Error::custom),
    }
}

#[derive(Clone, PartialEq, Deserialize, Serialize, Message)]
#[serde(default)]
pub(super) struct Expression {
    #[prost(int32, optional, tag = "1")]
    pub expression: Option<i32>,
    #[prost(float, optional, tag = "2")]
    pub expression_min: Option<f32>,
    #[prost(float, optional, tag = "3")]
    pub expression_max: Option<f32>,
}

#[derive(Clone, PartialEq, Deserialize, Serialize, Message)]
#[serde(default)]
pub(super) struct BypassInfo {
    #[prost(uint32, optional, tag = "1")]
    #[serde(rename = "type")]
    pub kind: Option<u32>,
    #[prost(bool, optional, tag = "2")]
    pub invert: Option<bool>,
    #[prost(uint32, optional, tag = "3")]
    pub delay_ms: Option<u32>,
    #[prost(bool, optional, tag = "4")]
    pub latch_emulation: Option<bool>,
}
