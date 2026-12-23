//! A target-specific catalog for the pinned H90 release. Neither an INIT
//! template nor any existing sound supplies effect references. The source
//! contains no device IDs. Raw replies and their hashes are private evidence.
use super::{Buffer, EMPTY, Playlist, canonical_id, catalog};
use crate::h90::factory::ControlGroup;
use crate::{digest, firmware, h90::sysex::wire};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const IDENTITY: u8 = 0x04;
const EFFECTS: u8 = 0x21;

#[derive(Clone, PartialEq, Eq)]
struct Effect {
    name: String,
    class: u8,
    has_default: bool,
    reference: String,
    groups: Vec<ControlGroup>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct DeviceProfile {
    pub(super) fingerprint: String,
    scopes: BTreeSet<String>,
    references: BTreeMap<u32, String>,
    reserved: BTreeSet<String>,
    algorithms: Vec<Effect>,
}

fn envelope(frame: &[u8], kind: u8, mode: u8) -> Result<Vec<u8>> {
    let mut budget = 512 * 1024;
    ensure!(frame.len() <= budget, "oversized H90 target reply");
    let (header, data) = wire::decode(frame, &mut budget)?;
    let b = Buffer(&data);
    let root = b.follow(0)?;
    ensure!(
        header == kind && frame[4] == mode && b.byte(root, 0)? == kind,
        "unexpected H90 target reply"
    );
    Ok(data)
}

fn identity(frame: &[u8]) -> Result<BTreeSet<String>> {
    let data = envelope(frame, IDENTITY, 1)?;
    let b = Buffer(&data);
    let root = b.follow(0)?;
    let payload = b.required(root, 1)?;
    let info = b.required(payload, 0)?;
    ensure!(
        b.has_shape(root, &[8, 14, 7, 8])?
            && b.has_shape(payload, &[6, 10, 4])?
            && b.has_shape(info, &[18, 32, 4, 8, 12, 16, 20, 24, 28])?,
        "unsupported H90 identity layout"
    );
    let serial = b.text(info, 0)?;
    ensure!(
        serial.len() == 8
            && serial.as_bytes()[..2].iter().all(u8::is_ascii_uppercase)
            && serial.as_bytes()[2] == b'-'
            && serial.as_bytes()[3..].iter().all(u8::is_ascii_digit),
        "missing or unexpected H90 device identity"
    );
    ensure!(b.name(info)? == firmware::H90, "unreviewed H90 firmware");
    let mut scopes = BTreeSet::new();
    for entry in b.tables(info, 4, 32)? {
        ensure!(
            b.has_shape(entry, &[12, 20, 8, 7, 12, 16])?,
            "unrecognized H90 scope metadata"
        );
        let id = b.text(entry, 0)?;
        ensure!(
            canonical_id(&id) && id != EMPTY && scopes.insert(id),
            "invalid or repeated H90 scope"
        );
    }
    Ok(scopes)
}

impl DeviceProfile {
    pub(in crate::h90) fn owns_scope(&self, scope: &str) -> bool {
        self.scopes.contains(scope)
    }

    pub(in crate::h90) fn algorithm_names(&self) -> BTreeSet<&str> {
        self.algorithms
            .iter()
            .map(|entry| entry.name.as_str())
            .collect()
    }

    pub(in crate::h90) fn algorithm_count(&self) -> usize {
        // The checked catalog includes exactly one Thru entry.
        self.algorithms.len() - 1
    }

    pub fn decode(device: &[u8], effects: &[u8]) -> Result<Self> {
        let scopes = identity(device)?;
        let data = envelope(effects, EFFECTS, 3)?;
        let b = Buffer(&data);
        let root = b.follow(0)?;
        let payload = b.required(root, 1)?;
        let table = b.required(payload, 0)?;
        ensure!(
            b.has_shape(root, &[8, 12, 7, 8])?
                && b.has_shape(payload, &[6, 8, 4])?
                && b.has_shape(table, &[6, 8, 4])?,
            "unrecognized H90 catalog"
        );
        let mut references = BTreeMap::new();
        let mut reserved = scopes.clone();
        let mut labels = BTreeSet::new();
        let mut defaults = BTreeSet::new();
        let rows = b.tables(table, 0, 256)?;
        let mut algorithms = Vec::with_capacity(rows.len());
        for row in rows {
            let basic = b.has_shape(row, &[12, 20, 8, 12, 7, 16])?;
            ensure!(
                basic
                    || b.has_shape(row, &[14, 24, 8, 12, 7, 16, 20])?
                    || b.has_shape(row, &[12, 16, 4, 8, 0, 12])?
                    || b.has_shape(row, &[14, 20, 4, 8, 0, 12, 16])?,
                "unknown H90 catalog entry"
            );
            let id = b.text(row, 0)?;
            let label = b.name(row)?;
            let class = b.byte(row, 2)?;
            let default = b.text(row, 3)?;
            ensure!(
                canonical_id(&id)
                    && id != EMPTY
                    && reserved.insert(id.clone())
                    && !label.trim().is_empty()
                    && !label.chars().any(char::is_control)
                    && labels.insert(label.trim().to_lowercase()),
                "ambiguous H90 effect entry"
            );
            if !default.is_empty() {
                ensure!(
                    canonical_id(&default) && default != EMPTY,
                    "invalid H90 effect default"
                );
                defaults.insert(default.clone());
            }
            algorithms.push(Effect {
                name: label.clone(),
                class,
                has_default: !default.is_empty(),
                reference: id.clone(),
                groups: ControlGroup::decode(&b, row)?,
            });
            // The wire catalog identifies effects by class and name.
            // Numeric codes are from the verified saved layouts, not row order.
            let book = &crate::h90::models::BOOK;
            let pair = if label == book.thru.name {
                (book.thru.code, book.thru.class)
            } else if let Some(m) = book.named(&label) {
                (m.code, m.class)
            } else {
                continue;
            };
            ensure!(
                basic && class == pair.1 && default.is_empty() == (pair.0 == 0),
                "unrecognized supported H90 effect reference"
            );
            references.insert(pair.0, id);
        }
        ensure!(
            references.len() == crate::h90::models::BOOK.codes().count()
                && reserved.is_disjoint(&defaults),
            "incomplete or inconsistent H90 effect catalog"
        );
        reserved.extend(defaults);
        let fingerprint = digest(&serde_json::to_vec(&(
            "rigzen.h90-target-v1",
            digest(device),
            digest(effects),
        ))?);
        Ok(Self {
            fingerprint,
            scopes,
            references,
            reserved,
            algorithms,
        })
    }

    /// Rebuild using only the separate device catalog and the scope of an
    /// empty destination. No playlist map or previously saved sound here.
    pub(super) fn reconstruction_ids(
        &self,
        scope: &str,
        codes: [u32; 2],
        slot: u8,
    ) -> Result<super::Ids> {
        ensure!(
            self.scopes.contains(scope),
            "H90 scope is absent from the independent device identity"
        );
        let reference = |code: u32| {
            self.references.get(&code).cloned().ok_or_else(|| {
                anyhow::anyhow!("missing H90 effect in the independent device catalog")
            })
        };
        let id = |part: &str| catalog::synthetic(&format!("independent/{slot}/{part}"));
        let result = super::Ids {
            program: id("program"),
            sides: [id("a"), id("b")],
            scope: scope.to_owned(),
            references: [reference(codes[0])?, reference(codes[1])?],
        };
        result.ensure_fresh(&self.reserved)?;
        Ok(result)
    }

    /// Only non-identifying structure can leave a standalone inspection.
    pub(in crate::h90) fn effect_name(&self, reference: &str) -> Option<&str> {
        self.algorithms
            .iter()
            .find(|a| a.reference == reference)
            .map(|a| a.name.as_str())
    }

    pub(in crate::h90) fn effect_reference(&self, name: &str) -> Option<&str> {
        self.algorithms
            .iter()
            .find(|a| a.name == name)
            .map(|a| a.reference.as_str())
    }

    /// Display groups and object names supplied by this effect directory.
    /// A group does not establish a numeric domain or a working address.
    pub fn control_groups(&self, name: &str) -> Option<&[ControlGroup]> {
        self.algorithms
            .iter()
            .find(|a| a.name == name && !a.groups.is_empty())
            .map(|a| a.groups.as_slice())
    }

    pub fn overview(&self) -> Value {
        json!({"format":"rigzen.h90-target","version":1,"firmware":firmware::H90,
            "device_identity_present":true,"effect_entries":self.algorithms.len(),
            "supported":self.references.keys().filter_map(|i| catalog::symbol(*i).ok()).collect::<Vec<_>>(),
            "device_write_allowed":false,"freshness_proven":false})
    }

    pub(super) fn reserve(&self, ids: &mut BTreeSet<String>) {
        ids.extend(self.reserved.iter().cloned());
    }
}

impl Playlist {
    /// These rows are observations, never registrations. Join through the
    /// target's opaque reference internally and expose only non-identifying
    /// counts. A saved file can reference an effect on either or both sides.
    pub(crate) fn discover(&self, query: Option<&str>) -> Result<Value> {
        let profile = self
            .profile
            .as_ref()
            .context("supply a complete H90 target capture")?;
        let names = profile
            .algorithms
            .iter()
            .map(|a| (a.reference.as_str(), a.name.as_str()))
            .collect();
        let mut counts = BTreeMap::<&str, [usize; 2]>::new();
        for entry in self.entries.values().filter(|e| !e.blank) {
            for (side, reference) in entry.ids.references.iter().enumerate() {
                counts.entry(reference.as_str()).or_default()[side] += 1;
            }
        }
        let book = &crate::h90::models::BOOK;
        let mut rows = BTreeMap::new();
        let mut registered = 0;
        for raw in &profile.algorithms {
            let code = profile
                .references
                .iter()
                .find_map(|(k, id)| (id == &raw.reference).then_some(*k));
            let use_count = counts.remove(raw.reference.as_str()).unwrap_or_default();
            let status = match code {
                Some(v) if v == book.thru.code => "thru",
                Some(_) => {
                    registered += 1;
                    "registered_algorithm"
                }
                None => "catalog_only",
            };
            if query.is_some_and(|q| !q.eq_ignore_ascii_case(&raw.name)) {
                continue;
            }
            let mut data = json!({"observed_class":raw.class,"has_default":raw.has_default,
                "status":status,"registered_code":code,
                "non_init_saved_sides":{"A":use_count[0],"B":use_count[1]}});
            if !raw.groups.is_empty() {
                data["control_groups"] = json!(raw.groups);
            }
            rows.insert(&raw.name, data);
        }
        Ok(json!({"kind":"h90_effect_catalog","firmware":firmware::H90,
            "effect_entries":profile.algorithms.len(),"registered_algorithms":registered,
            "catalog_only":profile.algorithms.len()-profile.references.len(),
            "saved_programs":self.saved_layouts(&names,query),
            "saved_positions_checked":self.entries.len(),"unmatched_saved_sides":counts.values().flatten().sum::<usize>(),
            "query":query,"found":!rows.is_empty(),"effects":rows,"freshness_proven":false,
            "control_values_inferred":false,"device_write_allowed":false}))
    }

    pub fn with_profile(mut self, profile: DeviceProfile) -> Result<Self> {
        ensure!(self.profile.is_none(), "H90 target already bound");
        ensure!(
            !profile.reserved.contains(&self.list),
            "H90 playlist and reference collision"
        );
        for row in self.entries.values() {
            ensure!(
                profile.owns_scope(&row.ids.scope),
                "H90 program scope missing from device identity"
            );
            ensure!(
                !row.ids
                    .identities()
                    .iter()
                    .any(|id| profile.reserved.contains(*id)),
                "H90 program or side identity collides with a target dependency"
            );
        }
        self.catalog.merge_references(&profile.references)?;
        self.profile = Some(profile);
        self.recognize_imported_inits()?;
        Ok(self)
    }
}

// Both queries have an empty body. Only these fixed, read-only types are
// available. No input file or arbitrary message type can reach the callback.
fn query(kind: u8) -> Vec<u8> {
    wire::frame_body(
        1,
        kind,
        vec![
            12, 0, 0, 0, 8, 0, 12, 0, 7, 0, 8, 0, 8, 0, 0, 0, 0, 0, 0, kind, 8, 0, 0, 0, 4, 0, 4,
            0, 4, 0, 0, 0,
        ],
    )
}

pub struct TargetRead {
    pub identity: Vec<u8>,
    pub effects: Vec<u8>,
}

impl TargetRead {
    pub fn profile(&self) -> Result<DeviceProfile> {
        DeviceProfile::decode(&self.identity, &self.effects)
    }
}

pub fn read_target(mut exchange: impl FnMut(&[u8]) -> Result<Vec<u8>>) -> Result<TargetRead> {
    let info = exchange(&query(0x03))?;
    identity(&info)?;
    let target = TargetRead {
        identity: info,
        effects: exchange(&query(0x20))?,
    };
    target.profile()?;
    Ok(target)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::{Catalog, Policy, builder, synthetic, tests::programs};
    use super::*;

    fn sample(version: &str, key: &str, scope: &str, duplicate: bool) -> TargetRead {
        let mut values = vec![
            (4, "Room", synthetic(&format!("effect/{}", catalog::ROOM))),
            (10, "Thru", synthetic("effect/0")),
            (
                1,
                "Rotary",
                synthetic(&format!("effect/{}", catalog::ROTARY)),
            ),
            (
                4,
                "Spring",
                synthetic(&format!("effect/{}", catalog::SPRING)),
            ),
        ];
        if duplicate {
            values[3].2 = values[2].2.clone();
        }
        let (identity, effects) = builder::target_example(version, key, scope, &values).unwrap();
        TargetRead { identity, effects }
    }

    #[test]
    fn pinned_target_uses_only_two_read_queries_stops_on_version_or_layout_drift() -> Result<()> {
        let scope = synthetic("scope");
        let ok = sample(firmware::H90, "ZZ-00001", &scope, false);
        let mut sent = vec![];
        let result = read_target(|bytes| {
            let (kind, data) = wire::decode(bytes, &mut 512)?;
            sent.push(kind);
            assert_eq!(data.len(), 32);
            assert_eq!(data[19], kind);
            Ok(match kind {
                3 => ok.identity.clone(),
                0x20 => ok.effects.clone(),
                _ => panic!("unexpected request"),
            })
        })?;
        assert_eq!(sent, [3, 0x20]);
        let report = result.profile()?.overview();
        assert_eq!(report["effect_entries"], 4);
        assert!(!report.to_string().contains("ZZ-00001") && !report.to_string().contains(&scope));
        for wrong in [
            sample("2.0.4", "ZZ-00001", &scope, false),
            sample(firmware::H90, "?", &scope, false),
        ] {
            let mut reads = 0;
            assert!(
                read_target(|_| {
                    reads += 1;
                    Ok(wrong.identity.clone())
                })
                .is_err()
            );
            assert_eq!(reads, 1);
        }
        assert!(
            sample(firmware::H90, "ZZ-00001", &scope, true)
                .profile()
                .is_err()
        );
        assert!(DeviceProfile::decode(&ok.effects, &ok.identity).is_err());
        Ok(())
    }

    pub(crate) fn scene_targets() -> Result<Playlist> {
        let mut prior = guarded_target()?;
        let mut definition = programs().remove(&1).unwrap();
        definition.name = "Echo".into();
        let created = prior.bind(1, &definition, true, &mut prior.reserved())?;
        let old = prior.entries[&1].clone();
        prior.manifest = None;
        super::super::receive(&mut prior, 1, &created.frame, &old)?;
        prior.manifest = Some(digest(b"paired"));
        Ok(prior)
    }
    pub(crate) fn guarded_target() -> Result<Playlist> {
        guarded_mix(None)
    }
    pub(crate) fn guarded_mix(mix: Option<f64>) -> Result<Playlist> {
        let mut defs = programs();
        defs.get_mut(&99).unwrap().name = "Existing".into();
        if let Some(percent) = mix {
            defs.get_mut(&99)
                .unwrap()
                .set_controls(&BTreeMap::from([("A.mmix", percent)]))?;
        }
        guarded_program(&defs[&99])
    }

    pub(crate) fn guarded_program(d: &crate::h90::source::Definition) -> Result<Playlist> {
        use super::super::receive;
        let mut original = Playlist::simulated()?;
        let old = original.entries[&99].clone();
        let c = original.bind(99, d, true, &mut original.reserved())?;
        receive(&mut original, 99, &c.frame, &old)?;
        original.working = Some(99);
        original.working_controls = Some(
            [&d.a, &d.b]
                .iter()
                .filter_map(|side| side.algorithm.as_ref())
                .map(|a| {
                    crate::h90::models::BOOK
                        .code(a.code)
                        .unwrap()
                        .controls
                        .len()
                })
                .sum(),
        );
        original.working_performance = Some(crate::h90::builder::performance_example(
            &original.entries[&99].raw,
            99,
        )?);
        original.working_sha256 = digest(b"working");
        original.manifest = Some(digest(b"complete"));
        let profile = |id| sample(firmware::H90, id, &synthetic("scope"), false).profile();
        let base = original.clone().with_profile(profile("ZZ-00001")?)?;
        Ok(base)
    }

    #[test]
    fn compact_definitions_bind_save_evidence_and_recall_to_the_same_settings() -> Result<()> {
        use super::super::{packet, receive};
        use crate::{
            h90::tone,
            source::{Installer, Source},
        };
        let before = guarded_target()?;
        let policy = Policy {
            allowed: [1].into(),
            init_sha256: Some(before.init_digest(1)?),
        };
        let spring = r#"{"format":"rigzen.h90","version":1,"name":"Single",
            "a":{"algorithm":"Spring","controls":{"Spring Type":"Small"},
                "assignments":{"Tremolo Speed":{"expression":[1,0]}}}}"#;
        let pair = r#"format: rigzen.h90
version: 1
name: Pair
program: {output_gain_db: -0.7, tempo_bpm: 112.25}
a:
  algorithm: Rotary
  controls: {Mod Source: Triangle, Mod Rate: 0.125}
  assignments: {Horn Speed: {expression: [0, 1]}}
b:
  algorithm: Spring
  settings: {input_gain_db: -2.5, tails: true}
  assignments: {Tremolo Intensity: {hot_switch: 2, end: 0.5}}
"#;
        for (doc, controls) in [(tone::EXAMPLE, 10), (spring, 12), (pair, 22)] {
            let source = Source::parse(doc.as_bytes())?;
            let installer = Installer::source(&source, &Default::default(), Some(1))?;
            let plan = installer.h90_plan(&before, &policy)?;
            let stage = plan.stage(&before, plan.report()["plan_id"].as_str().unwrap())?;
            let frame = packet::encode(&before.list, 1, &stage.programs[&1])?;
            let reviewed = plan.creation(super::super::Staged {
                report: stage.report.clone(),
                programs: stage.programs.clone(),
            })?;

            let yaml = tone::Tone::parse(doc.as_bytes())?.yaml()?;
            let saved = Source::parse(yaml.as_bytes())?;
            let reader = Installer::source(&saved, &Default::default(), Some(1))?;
            let check = reader.h90_plan(&before, &policy)?.creation(stage)?;
            assert_eq!(check.preview(), reviewed.preview());
            let mut after = before.clone();
            after.manifest = None;
            receive(&mut after, 1, &frame, &before.entries[&1])?;
            after.manifest = Some(digest(b"independent"));
            let intent = serde_json::to_vec_pretty(&reviewed.journal()?)?;
            let reply = packet::simulated_response(
                &before.list,
                1,
                &before.entries[&1],
                &after.entries[&1],
            )?;
            let (proof, verified) = check.check_saved(&before, &intent, &after, Some(&reply))?;
            assert!(verified);
            assert_eq!(proof["recall_verified"], false);
            assert_eq!(proof["other_slots_unchanged"], 98);
            let selection = reader.h90_selection(&after, 1)?;
            assert_eq!(selection.preview()["working_controls_expected"], controls);
            assert_eq!(selection.preview()["saved_sha256"], proof["saved_sha256"]);
            assert!(reader.h90_selection(&before, 1).is_err());
        }
        Ok(())
    }

    #[test]
    fn reconciliation_distinguishes_missing_replies_changed_slots_and_stale_journals() -> Result<()>
    {
        use super::super::{packet, receive};
        let base = guarded_target()?;
        let p = Policy {
            allowed: [1].into(),
            init_sha256: Some(digest(&base.entries[&1].raw)),
        };
        let plan = base.plan("single", &BTreeMap::from([(1, programs()[&1].clone())]), &p)?;
        let stage = plan.stage(&base, plan.report()["plan_id"].as_str().unwrap())?;
        let frame = packet::encode(&base.list, 1, &stage.programs[&1])?;
        let review = plan.creation(stage)?;
        let intent = serde_json::to_vec_pretty(&review.journal()?)?;
        let unchanged = review.reconcile(&base, &intent, &base, None)?;
        assert_eq!(unchanged["observed_status"], "prior_program_observed");
        assert_eq!(unchanged["retry_allowed"], false);
        assert!(review.reconcile(&base, b"{}", &base, None).is_err());
        let mut saved = base.clone();
        saved.manifest = None;
        receive(&mut saved, 1, &frame, &base.entries[&1])?;
        saved.manifest = Some(digest(b"independent"));
        let (lost, verified) = review.check_saved(&base, &intent, &saved, None)?;
        assert_eq!(lost["observed_status"], "candidate_and_preservation_match");
        assert_eq!(lost["response"], "missing");
        assert!(!verified);
        assert_eq!(lost["device_write_proven"], false);
        assert!(review.reconcile(&saved, &intent, &base, None).is_err());
        let reply =
            packet::simulated_response(&base.list, 1, &base.entries[&1], &saved.entries[&1])?;
        assert_eq!(
            review.reconcile(&base, &intent, &saved, Some(&reply))?["response"],
            "matches_saved_change"
        );
        assert_eq!(
            review.reconcile(&base, &intent, &saved, Some(&frame))?["response"],
            "inconsistent"
        );
        saved.entries.insert(5, saved.entries[&1].clone());
        let (changed, verified) = review.check_saved(&base, &intent, &saved, Some(&reply))?;
        assert_eq!(changed["matching_candidate_and_preservation"], false);
        assert!(!verified);
        assert_eq!(changed["changed_other_slots"], serde_json::json!([5]));
        saved.profile = None;
        assert!(review.reconcile(&base, &intent, &saved, None).is_err());
        Ok(())
    }

    #[test]
    fn permit_requires_the_reviewed_target_and_reads_after_ambiguous_delivery() -> Result<()> {
        use super::super::{CaptureStep, Creation, Delivery, Entry, Submission, packet};
        let base = guarded_target()?;
        let defs = programs();
        let profile = |id| sample(firmware::H90, id, &synthetic("scope"), false).profile();
        let mut original = base.clone();
        original.profile = None;
        let preview = |p: &Playlist| -> Result<Creation> {
            let policy = Policy {
                allowed: [1].into(),
                init_sha256: Some(digest(&p.entries[&1].raw)),
            };
            let plan = p.plan("single", &BTreeMap::from([(1, defs[&1].clone())]), &policy)?;
            let stage = plan.stage(p, plan.report()["plan_id"].as_str().unwrap())?;
            plan.creation(stage)
        };
        assert!(preview(&original).is_err());
        let one = preview(&base)?;
        let previous = one.preview()["create_id"].as_str().unwrap().to_owned();
        assert!(one.authorize(&previous, false).is_err());
        assert!(preview(&base)?.authorize(&previous, true).is_err());

        struct Fake {
            baseline: Playlist,
            after: Playlist,
            writes: usize,
            events: Vec<&'static str>,
            mode: &'static str,
        }

        impl Delivery for Fake {
            fn observe(&mut self, step: CaptureStep) -> Result<Playlist> {
                self.events.push(match step {
                    CaptureStep::Before => "before",
                    CaptureStep::Check => "check",
                    CaptureStep::After => "after",
                });
                if step == CaptureStep::After {
                    return Ok(self.after.clone());
                }
                let mut clean = self.baseline.clone();
                if step == CaptureStep::Check && self.mode == "race" {
                    clean.working_sha256 = digest(b"user changed something");
                }
                Ok(clean)
            }
            fn journal(&mut self, record: &Value) -> Result<()> {
                self.events.push("intent");
                ensure!(
                    record["automatic_retry"] == false && self.mode != "disk",
                    "journal failed"
                );
                Ok(())
            }
            fn submit(&mut self, request: Submission<'_>) -> Result<Vec<u8>> {
                self.events.push("submit");
                self.writes += 1;
                let old = &self.baseline.entries[&1];
                let frame = request.into_bytes();
                let data = packet::decode(frame, &self.after.list, 1)?;
                self.after.entries.insert(1, Entry::decode(data.into())?);
                self.after.manifest = Some(digest(b"observed"));
                ensure!(self.mode != "lost", "simulated loss after save");
                packet::simulated_response(&self.after.list, 1, old, &self.after.entries[&1])
            }
        }
        for mode in ["disk", "race", "lost", "foreign", "success"] {
            let prep = preview(&base)?;
            let id = prep.preview()["create_id"].as_str().unwrap().to_owned();
            let permit = prep.authorize(&id, true)?;
            let mut device = Fake {
                baseline: base.clone(),
                after: base.clone(),
                writes: 0,
                events: vec![],
                mode,
            };
            if mode == "foreign" {
                device.baseline = original.clone().with_profile(profile("ZZ-00002")?)?;
            }
            let result = permit.deliver(&mut device);
            if mode == "success" {
                let result = result?;
                assert_eq!(result["create_id"], id);
                assert_eq!(result["saved_readback_verified"], true);
                assert_eq!(result["physical_recall_required"], true);
            } else {
                assert!(result.is_err(), "{mode}");
            }
            if matches!(mode, "lost" | "success") {
                assert_eq!(
                    device.events,
                    ["before", "intent", "check", "submit", "after"]
                );
                assert_eq!(device.writes, 1);
            } else {
                assert_eq!(device.writes, 0);
            }
        }
        Ok(())
    }

    #[test]
    fn discovery_keeps_unregistered_names_separate_from_trusted_controls_and_device_ids()
    -> Result<()> {
        let mut playlist = guarded_target()?;
        let extra = synthetic("other-effect");
        let scope = synthetic("scope");
        let mut values = vec![(10, "Thru", synthetic("effect/0"))];
        for model in &crate::h90::models::BOOK.algorithms {
            values.push((
                model.class,
                model.name,
                synthetic(&format!("effect/{}", model.code)),
            ));
        }
        values.push((4, "Example Echo", extra.clone()));
        let (device, effects) =
            builder::target_example(firmware::H90, "ZZ-04010", &scope, &values)?;
        playlist.profile = None;
        assert!(crate::models::h90_target(&playlist, None).is_err());
        let target = playlist.with_profile(DeviceProfile::decode(&device, &effects)?)?;
        let all = crate::models::h90_target(&target, None)?;
        let t = &all["target"];
        assert_eq!(t["catalog_only"], 1);
        assert_eq!(t["registered_algorithms"], 3);
        assert_eq!(t["saved_positions_checked"], 99);
        assert_eq!(t["unmatched_saved_sides"], 0);
        assert_eq!(
            t["effects"]["Room"]["non_init_saved_sides"],
            json!({"A":1,"B":0})
        );
        assert_eq!(
            t["effects"]["Thru"]["non_init_saved_sides"],
            json!({"A":0,"B":1})
        );
        assert!(all.get("qc").is_none());
        let text = all.to_string();
        for private in [
            &extra,
            &scope,
            "ZZ-04010",
            "Existing",
            &synthetic("effect/0"),
        ] {
            assert!(!text.contains(private));
        }
        let one = crate::models::h90_target(&target, Some("example echo"))?;
        assert_eq!(
            one["target"]["effects"]["Example Echo"]["status"],
            "catalog_only"
        );
        assert!(one["target"]["effects"]["Example Echo"]["registered_code"].is_null());
        assert_eq!(one["target"]["effects"].as_object().unwrap().len(), 1);
        assert_eq!(one["h90"]["registered"], false);
        assert_eq!(one["h90"]["algorithms"], json!([]));
        let missing = crate::models::h90_target(&target, Some("absent"))?;
        assert_eq!(missing["target"]["found"], false);
        let known = crate::models::h90_target(&target, Some("room"))?;
        assert_eq!(known["h90"]["registered"], true);
        assert_eq!(
            known["target"]["effects"]["Room"]["registered_code"],
            catalog::ROOM
        );
        Ok(())
    }

    #[test]
    fn an_init_only_playlist_can_resolve_without_a_donor_program() -> Result<()> {
        let mut playlist = Playlist::simulated()?;
        playlist.manifest = Some(digest(b"example"));
        playlist.catalog = Catalog::default();
        let blank = &playlist.entries[&1];
        playlist.catalog.register(&blank.ids, blank.codes)?;
        let policy = Policy {
            allowed: [1, 99].into(),
            init_sha256: Some(digest(&blank.raw)),
        };
        let make = |key: &str, scope: &str| sample(firmware::H90, key, scope, false).profile();
        let scope = synthetic("scope");
        assert!(
            playlist
                .clone()
                .with_profile(make("ZZ-00001", &synthetic("wrong"))?)
                .is_err()
        );
        let mut conflict = make("ZZ-00001", &scope)?;
        conflict.references.insert(0, synthetic("wrong"));
        assert!(playlist.clone().with_profile(conflict).is_err());
        let defs = programs();
        assert_eq!(
            playlist.plan("standalone", &defs, &policy)?.report()["can_stage"],
            false
        );
        let one = playlist.clone().with_profile(make("ZZ-00001", &scope)?)?;
        let two = playlist.with_profile(make("ZZ-00002", &scope)?)?;
        let plan = one.plan("standalone", &defs, &policy)?;
        let id = plan.report()["plan_id"].as_str().unwrap();
        assert_eq!(plan.report()["firmware_detected"], true);
        let fresh = plan.stage(&one, id)?;
        assert_eq!(fresh.programs.len(), 2);
        plan.verify_stage(&fresh)?;
        assert!(plan.stage(&two, id).is_err());
        Ok(())
    }
}
