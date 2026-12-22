//! Reject ambiguous keys before typed deserialization. serde_json::Value and
//! BTreeMap otherwise accept the last occurrence of a duplicate key.
use anyhow::{Result, ensure};
use serde::{
    Deserialize, Deserializer,
    de::{Error, MapAccess, SeqAccess, Visitor},
};
use serde_json::{Map, Value};
use std::fmt;

pub(crate) struct Unique(pub Value);

struct Read;

impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(Read)
    }
}

impl<'de> Visitor<'de> for Read {
    type Value = Unique;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("source JSON without duplicate keys")
    }

    fn visit_map<M: MapAccess<'de>>(self, mut input: M) -> Result<Unique, M::Error> {
        let mut map = Map::new();
        while let Some((key, Unique(value))) = input.next_entry::<String, Unique>()? {
            if map.insert(key, value).is_some() {
                return Err(M::Error::custom("duplicate source key"));
            }
        }
        Ok(Unique(Value::Object(map)))
    }

    fn visit_seq<M: SeqAccess<'de>>(self, mut input: M) -> Result<Unique, M::Error> {
        let mut items = vec![];
        while let Some(Unique(item)) = input.next_element()? {
            items.push(item);
        }
        Ok(Unique(Value::Array(items)))
    }

    fn visit_unit<E>(self) -> Result<Unique, E> {
        Ok(Unique(Value::Null))
    }
    fn visit_bool<E>(self, n: bool) -> Result<Unique, E> {
        Ok(Unique(n.into()))
    }
    fn visit_str<E>(self, s: &str) -> Result<Unique, E> {
        Ok(Unique(s.into()))
    }
    fn visit_u64<E>(self, n: u64) -> Result<Unique, E> {
        Ok(Unique(n.into()))
    }
    fn visit_i64<E>(self, n: i64) -> Result<Unique, E> {
        Ok(Unique(n.into()))
    }
    fn visit_f64<E>(self, n: f64) -> Result<Unique, E> {
        Ok(Unique(n.into()))
    }
}

// Some shared native types accept aliases and ignore unknown fields so they
// can also read historical exports. Check the names against the canonical
// source representation, allowing omitted defaults (including MIDI PC zero).
pub(super) fn check_keys(input: &Value, canonical: &Value) -> Result<()> {
    match input {
        Value::Object(map) => {
            for (k, v) in map {
                let Some(output) = canonical.get(k) else {
                    anyhow::bail!("unknown or noncanonical source field: {k}");
                };
                check_keys(v, output)?;
            }
        }
        Value::Array(values) => {
            ensure!(
                canonical.as_array().map(Vec::len) == Some(values.len()),
                "invalid source array"
            );
            for (i, v) in values.iter().enumerate() {
                check_keys(v, &canonical[i])?;
            }
        }
        _ => {}
    }
    Ok(())
}
