//! Saved H90 mappings are independent of the working controls. Follow table
//! references, validate signatures and match by side and knob, never by order.
use super::{Buffer, Program, edit, effects};
use anyhow::{Context, Result, ensure};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

impl Buffer<'_> {
    pub(super) fn has_shape(&self, table: usize, shape: &[u16]) -> Result<bool> {
        let vt = usize::try_from(table as i64 - i64::from(i32::from_le_bytes(self.read(table)?)))?;
        let header = self.slice(vt, shape.len() * 2)?;
        let width = usize::from(shape[1]);
        self.slice(table, width)?;
        Ok((vt + header.len() <= table || table + width <= vt)
            && header
                .as_chunks::<2>()
                .0
                .iter()
                .zip(shape)
                .all(|(bytes, word)| *bytes == word.to_le_bytes()))
    }

    fn route(&self) -> Result<&'static str> {
        let meta = self.required(self.follow(0)?, 0)?;
        self.routing_metadata(meta)
    }

    pub(super) fn routing_metadata(&self, meta: usize) -> Result<&'static str> {
        // Series omits a zero-valued routing field. Omission in a different
        // table layout does not prove series.
        if self.has_shape(meta, &[26, 24, 4, 8, 0, 12, 16, 0, 0, 0, 0, 0, 20])? {
            Ok("series")
        } else if self.has_shape(meta, &[26, 28, 8, 12, 0, 16, 20, 7, 0, 0, 0, 0, 24])?
            && self.read::<4>(meta + 4)? == [0, 0, 0, 1]
        {
            Ok("parallel")
        } else {
            anyhow::bail!("unrecognized H90 routing layout")
        }
    }

    pub(super) fn saved_mappings(&self, side: char) -> Result<BTreeMap<u8, Record>> {
        let block = self.required(self.follow(0)?, if side == 'A' { 2 } else { 3 })?;
        ensure!(
            self.has_shape(block, &[14, 16, 4, 8, 0, 0, 12])?,
            "unrecognized assignment table"
        );
        let mut map = BTreeMap::new();
        for pos in self.tables(block, 4, 64)? {
            ensure!(
                self.has_shape(pos, &[10, 44, 4, 8, 12])? && self.number(pos + 8)? == 1,
                "unrecognized assignment record"
            );
            let key = self.text(pos, 0)?;
            let n = key
                .strip_prefix("tjknobs-knob")
                .context("unknown mapping target")?
                .parse::<u8>()?;
            ensure!(
                n > 0 && key == format!("tjknobs-knob{n}"),
                "invalid mapping target"
            );
            let f = |i| -> Result<f32> { Ok(f32::from_le_bytes(self.read(pos + i)?)) };
            let record = Record {
                bytes: self.read(pos + 8)?,
                header: self.read(pos + 12)?,
                input: [f(28)?, f(32)?],
                endpoints: [f(36)?, f(40)?],
                cc: self.midi_record(pos + 8)?.map(|cc| cc.number),
            };
            ensure!(
                record.input.iter().all(|x| x.is_finite())
                    && record.endpoints.iter().all(|x| (0.0..=1.0).contains(x)),
                "invalid assignment range"
            );
            ensure!(
                map.insert(n, record).is_none(),
                "duplicate assignment target"
            );
        }
        Ok(map)
    }
}

pub(super) struct Record {
    pub(super) bytes: [u8; 36],
    header: [u8; 16],
    input: [f32; 2],
    endpoints: [f32; 2],
    cc: Option<u8>,
}

#[derive(Clone, Copy)]
enum Kind {
    HotSwitch,
    Expression,
    Midi,
}

use Kind::*;
struct Target(u8, &'static str, Kind);
const ROOM: &[Target] = &[
    Target(9, "dcay", HotSwitch),
    Target(2, "diff", Expression),
    Target(10, "mmix", Midi),
];
const SPRING: &[Target] = &[
    Target(1, "tint", HotSwitch),
    Target(2, "tspd", Expression),
    Target(10, "mmix", Midi),
];
const ROTARY: &[Target] = &[
    Target(8, "rspd", Expression),
    Target(7, "hspd", Expression),
    Target(10, "mmis", Midi),
];

impl Target {
    fn kind(&self) -> &'static str {
        match self.2 {
            HotSwitch => "hot_switch",
            Expression => "expression",
            Midi => "midi_cc",
        }
    }
    fn fields(&self) -> Vec<String> {
        let key = self.1;
        match self.2 {
            HotSwitch => vec![format!("{key}_hot_switch")],
            Expression => vec![format!("{key}_start_exp"), format!("{key}_end_exp")],
            Midi => vec![],
        }
    }

    fn check(&self, side: char, alg: &Map<String, Value>, rec: &Record) -> Result<Value> {
        let fields = self.fields();
        let value = |i: usize| -> Result<f32> {
            let v = alg
                .get(&fields[i])
                .and_then(Value::as_f64)
                .context("missing assignment payload")?;
            ensure!((0.0..=1.0).contains(&v), "invalid algorithm endpoint");
            Ok(v as f32)
        };
        let extra = match self.2 {
            HotSwitch => {
                ensure!(
                    rec.header == [0, 0, 3, 0, 3, 0, 0, 0, 255, 255, 255, 255, 0, 5, 0, 0]
                        && rec.input == [0., 1.]
                        && rec.endpoints == [0., value(0)?],
                    "HotSwitch record mismatch"
                );
                json!({"hot_switch":2})
            }
            Expression => {
                let code = if side == 'B' { 1 } else { 0 };
                ensure!(
                    rec.header == [0, 0, 3, 0, code, 0, 0, 0, 255, 255, 255, 255, 0, 2, 0, 0]
                        && rec.input == [0., 1.]
                        && rec.endpoints == [value(0)?, value(1)?],
                    "expression record mismatch"
                );
                json!({"source_code":code})
            }
            Midi => json!({"cc":rec.cc.context("unrecognized MIDI CC mapping")?}),
        };
        Ok(extra)
    }
}

pub(super) fn performance(program: &Program) -> Value {
    let buf = Buffer(&program.native);
    let mut assignments = BTreeMap::new();
    let mut tables = BTreeMap::new();
    let mut unresolved = BTreeSet::new();
    let route = match buf.route() {
        Ok(value) => json!({"status":"observed","value":value,"editable":false}),
        Err(_) => {
            unresolved.insert("routing".to_owned());
            json!({"status":"unresolved","value":null,"editable":false,"reason":"unknown_routing_layout"})
        }
    };
    let room = edit::is_room(program);
    let effects = effects::fields(program).is_ok();
    for (&side, alg) in &program.algorithm_data {
        let specs = if room {
            ROOM
        } else if effects && side == 'A' && program.algorithm_data.contains_key(&'B') {
            ROTARY
        } else if effects && side == 'B' {
            // Only the A-side Mix binding has been established.
            &SPRING[..2]
        } else if effects {
            SPRING
        } else {
            &[]
        };
        let records = buf.saved_mappings(side);
        let mut problems = Vec::new();
        let mut claimed = BTreeSet::new();
        let mut missing = vec![];
        let mut known = BTreeSet::new();
        if specs.is_empty() {
            problems.push("unsupported_algorithm_layout");
        }
        if records.is_err() {
            problems.push("missing_or_invalid_assignment_table");
        }
        for t in specs {
            let addr = format!("{side}.{}", t.1);
            let key = format!("{}.{}", addr, t.kind());
            let fields = t.fields();
            let payload_present = fields.iter().any(|field| alg.contains_key(field));
            claimed.extend(fields.iter().cloned());
            known.insert(t.0);
            let mut item = json!({"status":"unresolved","editable":false,"target":addr,
                "kind":t.kind(),"knob":t.0,"algorithm_fields":fields});
            match records.as_ref().map(|v| v.get(&t.0)) {
                Ok(Some(record)) => {
                    item["input_range"] = json!(record.input);
                    item["raw_endpoints"] = json!(record.endpoints);
                    match t.check(side, alg, record) {
                        Ok(extra) => {
                            item["status"] = json!("observed");
                            for (k, v) in extra.as_object().unwrap() {
                                item[k] = v.clone();
                            }
                        }
                        Err(_) => {
                            item["reason"] = json!("unrecognized_header_or_inconsistent_endpoints");
                            unresolved.insert(key.clone());
                        }
                    }
                }
                Ok(None) if !payload_present => missing.push(key.clone()),
                other => {
                    item["reason"] = json!(if other.is_err() {
                        "missing_or_invalid_assignment_table"
                    } else {
                        "missing_mapping_record"
                    });
                    unresolved.insert(key.clone());
                }
            }
            assignments.insert(key, item);
        }
        if let Ok(records) = &records {
            for (&knob, rec) in records {
                if !known.contains(&knob) {
                    let key = format!("{side}.knob{knob}");
                    unresolved.insert(key.clone());
                    assignments.insert(key,json!({"status":"unresolved","editable":false,
                        "reason":"unknown_target","knob":knob,"input_range":rec.input,"raw_endpoints":rec.endpoints}));
                }
            }
        }
        // A side can contain algorithm endpoints with no recognized record.
        // Neither an unreadable table nor unexplained evidence proves absence.
        let unclaimed = alg
            .keys()
            .filter(|k| {
                (k.ends_with("_hot_switch") || k.ends_with("_start_exp") || k.ends_with("_end_exp"))
                    && !claimed.contains(*k)
            })
            .collect::<Vec<_>>();
        if !unclaimed.is_empty() {
            problems.push("unrecognized_algorithm_assignments");
        }
        if unresolved.iter().any(|k| k.starts_with(side)) {
            problems.push("unresolved_assignments");
        }
        for key in missing {
            let item = assignments.get_mut(&key).unwrap();
            if problems.is_empty() {
                item["status"] = json!("absent");
            } else {
                item["reason"] = json!("incomplete_assignment_evidence");
                unresolved.insert(key);
            }
        }
        if !problems.is_empty() {
            unresolved.insert(format!("{side}.assignment_table"));
        }
        tables.insert(
            side,
            json!({"status":if problems.is_empty(){"observed"}else{"unresolved"},
            "records":records.ok().map(|m|m.len()),"issues":problems,"unclaimed_fields":unclaimed}),
        );
    }
    if !program.algorithm_data.contains_key(&'B')
        && !matches!(
            buf.follow(0)
                .and_then(|r| buf.required(r, 3))
                .and_then(|b| buf.field(b, 4)),
            Ok(None)
        )
    {
        unresolved.insert("B.assignment_table".to_owned());
    }
    let general = buf.general_settings();
    for (key, table) in general.as_object().unwrap() {
        if table["status"] != "observed" {
            unresolved.insert(format!("general.{key}"));
        }
    }
    json!({"general":general,"routing":route,"assignments":assignments,"assignment_tables":tables,"unresolved":unresolved})
}
