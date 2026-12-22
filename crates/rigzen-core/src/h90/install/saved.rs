//! Offline coverage for one verified playlist. The per-program result is
//! deliberately aggregated. Never return native keys, labels, settings or
//! an error containing content from a saved program.
use super::{Buffer, Definition, Entry, Playlist, creation_supported};
use crate::h90::models::BOOK;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

// Use only public registry names from a fully decoded and rebuilt example.
// Never expose saved endpoints, CC numbers, knob IDs or private labels.
type Binding = (char, &'static str, &'static str);
type Pair = ([&'static str; 2], &'static str);

#[derive(Default)]
struct Coverage {
    positions: usize,
    programs: usize,
    rebuilt: usize,
    encoders: usize,
    controls: usize,
    assignments: usize,
    bindings: BTreeMap<Binding, usize>,
    failures: BTreeMap<&'static str, usize>,
    active_matched: Option<bool>,
}

impl Coverage {
    fn record(&mut self, result: Rebuild) {
        self.rebuilt += 1;
        self.encoders += usize::from(result.encoder);
        self.controls += result.controls;
        self.assignments += result.bindings.len();
        for binding in result.bindings {
            *self.bindings.entry(binding).or_default() += 1;
        }
    }
    fn examples(&self) -> Vec<Value> {
        self.bindings.iter().map(|((side,control,kind),programs)|{
            json!({"side":side,"control":control,"kind":kind,"distinct_programs":programs})
        }).collect()
    }
}

fn routing(row: &Entry) -> Option<&'static str> {
    let b = Buffer(&row.raw);
    b.routing_metadata(b.required(b.follow(0).ok()?, 0).ok()?)
        .ok()
}

#[derive(PartialEq, Eq, Debug)]
struct Rebuild {
    encoder: bool,
    controls: usize,
    bindings: BTreeSet<Binding>,
}

// A definition error can contain private keys and values. Look up the
// failing category through the native readers instead of returning text.
fn definition_issue(row: &Entry) -> &'static str {
    use crate::h90::{assignments::performance, parse_native};
    let Ok(p) = parse_native(&row.raw) else {
        return "invalid_payload";
    };
    let Some(shape) = BOOK.program(&p) else {
        return "unknown_effect_layout";
    };
    if shape.fields(&p).is_err() {
        return "unresolved_controls";
    }
    let perf = performance(&p);
    if let Some(fields) = perf["unresolved"].as_array() {
        for field in fields.iter().filter_map(Value::as_str) {
            if field.starts_with("general.") {
                return "unresolved_general_settings";
            }
            if field.starts_with("A.") || field.starts_with("B.") {
                return "unresolved_assignments";
            }
        }
    }
    "unresolved_saved_definition"
}

// Separate the first missing piece of evidence from a valid offline source
// whose routing still lacks an import encoder.
fn assess(
    row: &Entry,
    effects: [Option<&str>; 2],
    route: Option<&str>,
) -> Result<Rebuild, &'static str> {
    if effects.contains(&None) {
        return Err("missing_catalog_reference");
    }
    // An object effect can share Thru's zero code. The target decoder
    // has already checked its catalog reference and native payload.
    if row.catalog_only {
        return Err("catalog_only_algorithm");
    }
    if row.codes == [BOOK.thru.code; 2] {
        return Err("no_effect_payload");
    }
    for (name, code) in effects.into_iter().zip(row.codes) {
        let registered = if code == BOOK.thru.code {
            BOOK.thru.name
        } else {
            BOOK.code(code).ok_or("catalog_only_algorithm")?.name
        };
        if name != Some(registered) {
            return Err("effect_reference_conflict");
        }
    }
    if BOOK.series_trial(row.codes).is_some() && route == Some("series") {
        let source = Definition::reference(&row.raw, row.codes)
            .map_err(|_| "unsupported_side_combination")?;
        if source.routing != "series" {
            return Err("saved_layout_conflict");
        }
        return summarize(&source);
    }
    BOOK.layout(row.codes)
        .ok_or("unsupported_side_combination")?;
    let route = route.ok_or("unresolved_routing")?;
    let source = Definition::read(&row.raw).map_err(|_| definition_issue(row))?;
    if source.routing != route || super::codes(&source) != row.codes {
        return Err("saved_layout_conflict");
    }
    // Encoding already decodes the generated program and requires equality
    // of the entire definition, including mappings and auxiliary tables.
    source.encode().map_err(|_| "saved_rebuild_failed")?;
    summarize(&source)
}

fn summarize(source: &Definition) -> Result<Rebuild, &'static str> {
    let mut bindings = BTreeSet::new();
    let mut controls = 0;
    for (side, bank) in [('A', &source.a), ('B', &source.b)] {
        let Some(alg) = bank.algorithm.as_ref() else {
            continue;
        };
        let model = BOOK.code(alg.code).ok_or("unknown_algorithm")?;
        controls += model.controls.len();
        for mapping in &alg.assignments {
            let spec = model
                .mappings
                .iter()
                .find(|m| m.knob == mapping.knob && m.sides.contains(&side))
                .ok_or("unresolved_assignments")?;
            let f = model
                .controls
                .iter()
                .find(|f| f.key == spec.key)
                .ok_or("unresolved_controls")?;
            bindings.insert((side, f.name, spec.kind()));
        }
    }
    Ok(Rebuild {
        encoder: creation_supported(source),
        controls,
        bindings,
    })
}

/// Only aggregate evidence is retained. A reference is never attached to a
/// device, a playlist, or a candidate program for import.
#[derive(Default)]
pub struct References {
    seen: BTreeSet<String>,
    groups: BTreeMap<Pair, Coverage>,
}

impl References {
    pub fn add(&mut self, bytes: Vec<u8>) -> anyhow::Result<()> {
        let fingerprint = crate::digest(&bytes);
        anyhow::ensure!(
            !self.seen.contains(&fingerprint),
            "duplicate H90 reference file"
        );
        let row = Entry::decode(bytes.into())
            .map_err(|_| anyhow::anyhow!("invalid H90 reference file"))?;
        let route =
            routing(&row).ok_or_else(|| anyhow::anyhow!("unsupported H90 reference routing"))?;
        let source = Definition::reference(&row.raw, row.codes).map_err(|_| {
            anyhow::anyhow!("unrecognized H90 reference identity, controls or assignments")
        })?;
        let summary = summarize(&source).map_err(anyhow::Error::msg)?;
        let effects = row
            .codes
            .map(|code| BOOK.code(code).map_or(BOOK.thru.name, |m| m.name));
        self.groups
            .entry((effects, route))
            .or_default()
            .record(summary);
        self.seen.insert(fingerprint);
        Ok(())
    }

    pub fn include(&self, mut report: Value, query: Option<&str>) -> Value {
        if self.seen.is_empty() {
            return report;
        }
        let layouts = self
            .groups
            .iter()
            .filter(|((pair, _), _)| {
                query.is_none_or(|q| pair.iter().any(|m| m.eq_ignore_ascii_case(q)))
            })
            .map(|(([a, b], route), g)| {
                json!({"a":a,"b":b,"routing":route,"checked_files":g.rebuilt,
                    "rebuilt_controls":g.controls,"rebuilt_assignments":g.assignments,
                    "assignment_examples":g.examples(),"with_creation_encoder":g.encoders})
            })
            .collect::<Vec<_>>();
        report["references"] = json!({"checked_files":self.seen.len(),"layouts":layouts,
            "device_write_allowed":false,"hardware_verified":false,"saved_slot_verified":false});
        report
    }
}

impl Playlist {
    // Only independently verifiable native saves can be adopted. A working
    // snapshot and a title alone never supply an effect or a saved value.
    pub(in crate::h90) fn adoption_source(
        &self,
        slot: u8,
    ) -> anyhow::Result<Option<(&[u8], [String; 2])>> {
        use crate::h90::builder::NativeProgram;
        use anyhow::{Context, ensure};
        let profile = self.device_profile()?;
        ensure!(
            self.manifest.is_some() && self.entries.len() == 99,
            "complete checked H90 playlist required"
        );
        let row = self.entries.get(&slot).context("invalid H90 source slot")?;
        if row.blank || self.aliases(slot) != [slot] {
            return Ok(None);
        }
        let Ok(program) = NativeProgram::decode(&row.raw) else {
            return Ok(None);
        };
        if program.verify_readback(&row.raw, &row.ids).is_err() {
            return Ok(None);
        }
        let [a, b] = row
            .ids
            .references
            .each_ref()
            .map(|id| profile.effect_name(id));
        let (Some(a), Some(b)) = (a, b) else {
            return Ok(None);
        };
        if a == crate::h90::models::BOOK.thru.name {
            return Ok(None);
        }
        Ok(Some((&row.raw, [a.to_owned(), b.to_owned()])))
    }

    pub(in crate::h90) fn available_name(&self, name: &str) -> bool {
        let normalized = name.trim().to_lowercase();
        !normalized.is_empty()
            && normalized != "init program"
            && self
                .entries
                .values()
                .all(|e| e.name.trim().to_lowercase() != normalized)
    }

    pub(super) fn saved_layouts(&self, names: &BTreeMap<&str, &str>, query: Option<&str>) -> Value {
        let mut groups = BTreeMap::<_, Coverage>::new();
        let mut seen = BTreeSet::new();
        for (slot, row) in self.entries.iter().filter(|(_, entry)| !entry.blank) {
            let effects = row
                .ids
                .references
                .each_ref()
                .map(|id| names.get(id.as_str()).copied());
            if query.is_some_and(|q| !effects.iter().flatten().any(|s| s.eq_ignore_ascii_case(q))) {
                continue;
            }
            let route = routing(row);
            let group = groups.entry((effects, route)).or_default();
            group.positions += 1;
            if self.working == Some(*slot) {
                group.active_matched = Some(self.checked_working().is_some());
            }
            if !seen.insert(row.ids.program.as_str()) {
                continue;
            }
            group.programs += 1;
            match assess(row, effects, route) {
                Ok(result) => group.record(result),
                Err(reason) => *group.failures.entry(reason).or_default() += 1,
            }
        }
        let positions = groups.values().map(|g| g.positions).sum::<usize>();
        let rebuilt = groups.values().map(|g| g.rebuilt).sum::<usize>();
        let encoders = groups.values().map(|g| g.encoders).sum::<usize>();
        let layouts = groups
            .into_iter()
            .map(|(([a, b], route), g)| {
                json!({
                    "a":a,"b":b,"routing":route,
                    "positions":g.positions,"distinct_programs":g.programs,
                    "rebuilt":g.rebuilt,"with_creation_encoder":g.encoders,
                    "rebuilt_controls":g.controls,"rebuilt_assignments":g.assignments,
                    "assignment_examples":g.examples(),
                    "rebuild_blockers":g.failures,
                    "captured_working_match":g.active_matched
                })
            })
            .collect::<Vec<_>>();
        json!({"non_init_positions":positions,"distinct_programs":seen.len(),
        "alias_positions":positions-seen.len(),"rebuilt":rebuilt,
        "with_creation_encoder":encoders,"layouts":layouts})
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        catalog::{ROOM, SPRING},
        guarded_target,
    };
    use super::*;
    use crate::h90::source::example_room;

    #[test]
    fn aliases_count_as_positions_and_the_active_row_can_be_an_alias() -> anyhow::Result<()> {
        let mut playlist = guarded_target()?;
        let reference = playlist.entries[&99].clone();
        playlist.entries.insert(2, reference);
        let report = playlist.discover(Some("rOoM"))?;
        let program = &report["saved_programs"];
        assert_eq!(program["non_init_positions"], 2);
        assert_eq!(program["distinct_programs"], 1);
        assert_eq!(program["alias_positions"], 1);
        assert_eq!(program["rebuilt"], 1);
        let row = &program["layouts"][0];
        assert_eq!(row["rebuilt_controls"], 10);
        assert_eq!(row["rebuilt_assignments"], 3);
        assert_eq!(
            row["assignment_examples"][0],
            json!({
                "side":"A","control":"Decay","kind":"hot_switch","distinct_programs":1
            })
        );
        assert_eq!(row["a"], "Room");
        assert_eq!(row["b"], "Thru");
        assert_eq!(row["captured_working_match"], true);
        assert_eq!(row["rebuild_blockers"], json!({}));
        assert_eq!(playlist.discover(Some("thru"))?["saved_programs"], *program);
        assert_eq!(
            playlist.discover(Some("spring"))?["saved_programs"]["layouts"],
            json!([])
        );
        playlist.working_performance = None;
        assert_eq!(
            playlist.discover(None)?["saved_programs"]["layouts"][0]["captured_working_match"],
            false
        );
        Ok(())
    }

    #[test]
    fn a_successful_rebuild_does_not_imply_a_creation_encoder() -> anyhow::Result<()> {
        for (parallel, route) in [(true, "parallel"), (false, "series")] {
            let raw = example_room(parallel, Some(20)).encode()?;
            let entry = Entry::decode(raw.into())?;
            let sides = [Some("Room"), Some("Thru")];
            assert_eq!(routing(&entry), Some(route));
            assert_eq!(
                assess(&entry, sides, Some(route)),
                Ok(Rebuild {
                    encoder: !parallel,
                    controls: 10,
                    bindings: BTreeSet::from([
                        ('A', "Decay", "hot_switch"),
                        ('A', "Diffusion", "expression"),
                        ('A', "Mix", "midi_cc")
                    ])
                })
            );
            assert_eq!(assess(&entry, sides, None), Err("unresolved_routing"));
            assert_eq!(
                assess(&entry, [None, Some("Thru")], Some(route)),
                Err("missing_catalog_reference")
            );
            assert_eq!(
                assess(&entry, [Some("Spring"), Some("Thru")], Some(route)),
                Err("effect_reference_conflict")
            );
            let mut wrong = entry.clone();
            wrong.codes = [ROOM, SPRING];
            assert_eq!(
                assess(&wrong, [Some("Room"), Some("Spring")], Some(route)),
                Err("unsupported_side_combination")
            );
        }
        Ok(())
    }

    #[test]
    fn zero_code_object_effect_is_neither_thru_nor_a_reference_conflict() -> anyhow::Result<()> {
        let mut row = guarded_target()?.entries[&99].clone();
        row.catalog_only = true;
        for (code, other) in [(0, "Thru"), (SPRING, "Spring")] {
            row.codes = [0, code];
            assert_eq!(
                assess(&row, [Some("Example Echo"), Some(other)], routing(&row)),
                Err("catalog_only_algorithm")
            );
        }
        Ok(())
    }

    #[test]
    fn unknown_and_malformed_saved_programs_are_counted_without_disclosing_payloads()
    -> anyhow::Result<()> {
        let mut playlist = guarded_target()?;
        let mut other = playlist.entries[&99].clone();
        other.ids.program = "private-program-identity".into();
        other.ids.references[0] = "opaque-reference".into();
        other.codes[0] = u32::MAX;
        let thru = &playlist.entries[&99].ids.references[1];
        let room = &playlist.entries[&99].ids.references[0];
        let names = BTreeMap::from([
            (thru.as_str(), "Thru"),
            (room.as_str(), "Room"),
            ("opaque-reference", "Example Echo"),
        ]);
        let mut subset = playlist.clone();
        subset.entries.insert(5, other);
        let report = subset.saved_layouts(&names, None);
        assert_eq!(report["distinct_programs"], 2);
        assert_eq!(report["rebuilt"], 1);
        let echo = &subset.saved_layouts(&names, Some("Example Echo"))["layouts"][0];
        assert_eq!(
            echo["rebuild_blockers"],
            json!({"catalog_only_algorithm":1})
        );
        assert!(echo["captured_working_match"].is_null());
        for secret in [
            "Existing",
            "private-program-identity",
            "opaque-reference",
            room,
            thru,
        ] {
            assert!(!report.to_string().contains(secret));
        }
        // Keep a parseable, correctly bound program but make one mapping
        // disagree with the value in the corresponding algorithm field.
        let mut raw = playlist.entries[&99].raw.to_vec();
        let buf = Buffer(&raw);
        let bank = buf.required(buf.follow(0)?, 2)?;
        let pos = buf.tables(bank, 4, 8)?[0];
        raw[pos + 40..pos + 44].copy_from_slice(&0.5_f32.to_le_bytes());
        playlist.entries.insert(99, Entry::decode(raw.into())?);
        let report = playlist.discover(None)?;
        let row = &report["saved_programs"]["layouts"][0];
        assert_eq!(row["rebuild_blockers"], json!({"unresolved_assignments":1}));
        assert_eq!(row["rebuilt"], 0);
        assert_eq!(row["with_creation_encoder"], 0);
        Ok(())
    }
}
