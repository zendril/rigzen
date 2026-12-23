//! Private library examples are starting sounds. Their parameters are not
//! factory defaults and the example does not extend any transport registry.
use super::*;
use crate::h90::profile::{Catalog, Sections};
use crate::{
    digest,
    h90::{
        builder::{Effect, Ids, NativeProgram},
        factory::Library,
        install::DeviceProfile,
    },
    source::Adjustment,
};
use std::sync::Arc;

pub(super) fn validate_profile(
    input: Sections<'_>,
    catalog: &Catalog,
    display: &BTreeMap<String, display::Display>,
) -> Result<()> {
    native_edit::validate_profile(input, catalog, display)?;
    native_assignment::validate_profile(input, catalog)
}

#[path = "pair_matrix.rs"]
mod pair_matrix;
#[path = "portable.rs"]
mod portable;
pub(crate) use portable::PortableProgram;
pub use portable::{resolve_program, resolve_revision};

#[path = "side_transfer.rs"]
mod side_transfer;

#[path = "adopt.rs"]
mod adopt;

#[path = "native_assignment.rs"]
mod native_assignment;
#[path = "native_edit.rs"]
mod native_edit;
#[path = "native_series.rs"]
mod native_series;

#[cfg(test)]
#[path = "native_tests.rs"]
mod tests;

#[derive(Serialize, Deserialize, PartialEq, Clone)]
#[serde(untagged)]
pub(super) enum Reference {
    Program(u32),
    Pinned(Pin),
    Detached(Transfer),
}

#[derive(Serialize, Deserialize, PartialEq, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct Transfer {
    pub without_controllers: Origin,
}

#[derive(Serialize, Deserialize, PartialEq, Clone)]
#[serde(untagged)]
pub(super) enum Origin {
    Pinned(Pin),
    Program(u32),
}

#[derive(Serialize, Deserialize, PartialEq, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct Pin {
    program: u32,
    side: char,
    sha256: String,
}

struct Example {
    reference: Pin,
    effect: Effect,
}

/// Built only from a library checked against the target directory. Never
/// deserialize a caller's own effect codes, controller records or payloads.
pub struct NativeLibrary {
    playlist: Option<Arc<crate::h90::install::Playlist>>,
    profile: Arc<DeviceProfile>,
    // Used only for the in-memory identity reassignment regression.
    simulation_scope: Option<String>,
    examples: BTreeMap<String, Vec<Example>>,
    unavailable: BTreeMap<String, usize>,
}

/// Immutable native data is only visible to the checked H90 backend. A
/// caller outside the backend can inspect this offline result, never stage it.
pub struct NativeDraft {
    profile: Arc<DeviceProfile>,
    pub(in crate::h90) guarded_selector: bool,
    pub(in crate::h90) guarded_position: bool,
    pub(in crate::h90) program: NativeProgram,
    pub(in crate::h90) names: [String; 2],
    pub(in crate::h90) report: Value,
}

impl NativeDraft {
    pub fn report(&self) -> &Value {
        &self.report
    }

    fn binding(&self, profile: &DeviceProfile, ids: &Ids) -> Result<()> {
        ensure!(
            profile == self.profile.as_ref() && profile.owns_scope(&ids.scope),
            "H90 native draft target or scope changed"
        );
        for (name, reference) in self.names.iter().zip(&ids.references) {
            ensure!(
                profile.effect_reference(name) == Some(reference),
                "H90 native effect reference changed"
            );
        }
        let mut seen = BTreeSet::new();
        for id in [&ids.program, &ids.sides[0], &ids.sides[1]] {
            ensure!(
                id != "00000000-0000-0000-0000-000000000000"
                    && id != &ids.scope
                    && !ids.references.contains(id)
                    && seen.insert(id),
                "invalid H90 native identity"
            );
        }
        Ok(())
    }

    pub(in crate::h90) fn build_with(&self, profile: &DeviceProfile, ids: &Ids) -> Result<Vec<u8>> {
        self.binding(profile, ids)?;
        self.program.build_with(ids)
    }

    /// Rebuild both files independently, permitting reassignment of the
    /// three native IDs and parent links plus the observed alignment width.
    /// The caller still verifies freshness against the entire playlist.
    pub(in crate::h90) fn verify_saved(
        &self,
        profile: &DeviceProfile,
        staged: &[u8],
        saved: &[u8],
    ) -> Result<Ids> {
        let (before, _) = Ids::read(staged)?;
        let (after, _) = Ids::read(saved)?;
        self.binding(profile, &before)?;
        self.binding(profile, &after)?;
        ensure!(
            before.scope == after.scope && before.references == after.references,
            "H90 native saved binding changed"
        );
        self.program.verify(staged, &before)?;
        self.program.verify_readback(saved, &after)?;
        Ok(after)
    }

    fn simulate_reassignment(&self, scope: &str) -> Result<()> {
        let bound = |purpose: &str| -> Result<Ids> {
            let mut ids = builder::offline_ids(purpose);
            ids.scope = scope.to_owned();
            for (reference, name) in ids.references.iter_mut().zip(&self.names) {
                *reference = self
                    .profile
                    .effect_reference(name)
                    .context("H90 library example missing a directory reference")?
                    .to_owned();
            }
            Ok(ids)
        };
        let before = bound("native-draft-stage")?;
        let after = bound("native-draft-reassignment")?;
        let staged = self.build_with(&self.profile, &before)?;
        let saved = self.build_with(&self.profile, &after)?;
        ensure!(
            self.verify_saved(&self.profile, &staged, &saved)? == after,
            "H90 simulated assignment did not preserve the native draft"
        );
        Ok(())
    }
}

impl Example {
    fn supports_bypass(&self) -> bool {
        matches!(
            self.effect.properties.get(&2).map(|p| p.scalar),
            Some(PropertyValue::Integer(0 | 1))
        ) && !self
            .effect
            .assignments
            .iter()
            .any(|r| r.target == "alg-bypass-obj")
    }

    fn usable(&self, side: char) -> bool {
        // A controller can encode a source specific to one side. A legacy
        // payload may also embed endpoints without a separate record.
        self.reference.side == side
            || (self.effect.assignments.is_empty() && self.effect.payload.is_none())
    }

    fn shared_settings(&self, bank: &Bank) -> Result<Effect> {
        let mut effect = self.effect.clone();
        let mut settings = bank.settings.clone();
        if let Some(value) = settings.remove("bypass") {
            let bypass = value
                .as_bool()
                .context("expected a boolean for H90 effect bypass")?;
            ensure!(
                self.supports_bypass(),
                "missing, invalid or assigned H90 effect bypass"
            );
            effect
                .properties
                .get_mut(&2)
                .context("missing H90 effect bypass")?
                .scalar = PropertyValue::Integer(u32::from(bypass));
        }
        let requested = properties(false, &settings)?;
        for spec in &BOOK.settings {
            if bank.settings.contains_key(spec.key) {
                let id = spec.index(false).context("expected an effect property")?;
                if spec.key == "output_gain_db" {
                    ensure!(
                        !effect
                            .assignments
                            .iter()
                            .any(|r| r.target == "alg-out-gain-obj"),
                        "H90 effect output gain is assigned"
                    );
                }
                effect.properties.insert(id, requested[&id].clone());
            }
        }
        Ok(effect)
    }

    fn effect(&self, side: char, bank: &Bank, profile: &DeviceProfile) -> Result<Effect> {
        let mut effect = self.shared_settings(bank)?;
        native_assignment::revise(&mut effect, side, bank, profile)?;
        Ok(effect)
    }
}

impl NativeLibrary {
    pub fn new(library: &Library) -> Result<Self> {
        let mut result = Self {
            profile: Arc::new(library.profile().clone()),
            playlist: library.playlist.clone(),
            simulation_scope: None,
            examples: BTreeMap::new(),
            unavailable: BTreeMap::new(),
        };
        let mut identities = BTreeMap::new();
        for ordinal in library.reference_order() {
            let raw = &library.programs[&ordinal];
            let names = library.program_effects(ordinal)?;
            let (ids, _) = Ids::read(raw)?;
            ensure!(
                result.profile.owns_scope(&ids.scope),
                "unknown H90 library scope"
            );
            result.simulation_scope.get_or_insert(ids.scope);
            let p = crate::h90::factory::program(raw)?;
            let sha256 = digest(raw);
            for (i, (side, name)) in ['A', 'B'].into_iter().zip(names).enumerate() {
                if name == BOOK.thru.name {
                    continue;
                }
                let Ok(effect) = Effect::read(&p, i) else {
                    *result.unavailable.entry(name.into()).or_default() += 1;
                    continue;
                };
                if let Some(fields) = p.algorithm_data.get(&side) {
                    let field = |key: &str| -> Result<String> {
                        text(fields.get(key).context("missing H90 library metadata")?)
                    };
                    let identity = (
                        field("product_id")?,
                        field("version")?,
                        field("algorithm_name")?,
                    );
                    ensure!(
                        identity.2 == name
                            && *identities.entry(name).or_insert_with(|| identity.clone())
                                == identity,
                        "conflicting H90 library effect identities"
                    );
                    if let Some(model) = BOOK.named(name) {
                        ensure!(
                            (model.code == effect.code || BOOK.code(effect.code).is_none())
                                && model.product == identity.0
                                && model.version == identity.1,
                            "H90 library example conflicts with a registered effect"
                        );
                    } else {
                        ensure!(
                            BOOK.code(effect.code).is_none()
                                && BOOK.algorithms.iter().all(|m| m.product != identity.0),
                            "H90 library example uses a registered effect identity"
                        );
                    }
                } else {
                    ensure!(
                        BOOK.named(name).is_none()
                            && BOOK.code(effect.code).is_none()
                            && (effect.objects.is_empty() == (name == "Mute")),
                        "unexpected H90 library object effect"
                    );
                }
                result
                    .examples
                    .entry(name.into())
                    .or_default()
                    .push(Example {
                        reference: Pin {
                            program: ordinal,
                            side,
                            sha256: sha256.clone(),
                        },
                        effect,
                    });
            }
        }
        Ok(result)
    }

    fn select(&self, side: char, bank: &mut Bank) -> Result<(Effect, native_assignment::Changes)> {
        if let Some(Reference::Detached(ref transfer)) = bank.reference {
            return self.transfer(side, bank, transfer.clone());
        }
        if bank
            .controls
            .values()
            .any(|v| matches!(v, ControlValue::Measured { .. }))
        {
            ensure!(
                matches!(bank.reference, Some(Reference::Pinned(_))) && bank.assignments.is_none(),
                "a measured H90 point requires a pinned reference and unchanged assignments"
            );
        }
        if native_edit::guarded::requested(bank).is_some() {
            ensure!(
                matches!(bank.reference, Some(Reference::Pinned(_))),
                "a guarded H90 selector requires a pinned reference"
            );
        }
        let options = self
            .examples
            .get(&bank.algorithm)
            .context("missing H90 library effect")?;
        let example = match &bank.reference {
            Some(Reference::Pinned(pin)) => options
                .iter()
                .find(|e| e.reference == *pin && e.usable(side))
                .with_context(|| {
                    format!("changed or incompatible H90 library reference on {side}")
                })?,
            request => options
                .iter()
                .filter(|e| {
                    e.usable(side)
                        && match request {
                            Some(Reference::Program(n)) => e.reference.program == *n,
                            _ => true,
                        }
                        // Choose a compatible starting example only before
                        // pinning. Later edits cannot switch the reference.
                        && ((bank.controls.is_empty() && bank.assignments.is_none() && bank.settings.is_empty())
                            || e.effect(side, bank, &self.profile).is_ok())
                })
                .min_by_key(|e| {
                    (
                        e.reference.side != side,
                        e.effect.assignments.len(),
                        e.reference.program,
                    )
                })
                .with_context(|| format!("no compatible H90 library example on {side}"))?,
        };
        bank.reference = Some(Reference::Pinned(example.reference.clone()));
        let effect = example.effect(side, bank, &self.profile)?;
        let changed = native_assignment::changes(&example.effect, &effect);
        Ok((effect, changed))
    }

    fn compose(&self, doc: &mut Tone) -> Result<(NativeProgram, [native_assignment::Changes; 2])> {
        doc.validate_arrangement(&self.examples.keys().map(String::as_str).collect())?;
        let (program, thru) = self.program_properties(doc)?;
        let (a, changes_a) = self.select('A', &mut doc.a)?;
        let (b, changes_b) = match doc.b.as_mut() {
            Some(bank) => self.select('B', bank)?,
            None => (
                Effect {
                    code: BOOK.thru.code,
                    label: BOOK.thru.label.into(),
                    properties: properties(false, &thru)?,
                    payload: None,
                    objects: Vec::new(),
                    assignments: Vec::new(),
                },
                native_assignment::Changes::default(),
            ),
        };
        Ok((
            NativeProgram {
                name: doc.name.clone().context("missing H90 draft name")?,
                routing: doc.routing.clone().context("missing H90 draft routing")?,
                program,
                targets: targets(),
                effects: [a, b],
            },
            [changes_a, changes_b],
        ))
    }

    pub fn compile(&self, bytes: &[u8], changes: Option<&[Adjustment]>) -> Result<NativeDraft> {
        let mut doc: Tone = crate::source::change_document(bytes)?;
        let (original, _) = self.compose(&mut doc)?;
        let mut revised = match changes {
            Some(edits) => doc.apply_edits(edits)?,
            None => doc.clone(),
        };
        let guarded_selector = std::iter::once(&revised.a)
            .chain(revised.b.as_ref())
            .any(|b| native_edit::guarded::requested(b).is_some());
        ensure!(
            !guarded_selector || changes.is_none(),
            "reopen the H90 selection and exercise its protected selector before editing"
        );
        let measured = |tone: &Tone| {
            std::iter::once(&tone.a)
                .chain(tone.b.as_ref())
                .flat_map(|b| b.controls.values())
                .filter(|v| matches!(v, ControlValue::Measured { .. }))
                .count()
        };
        let guarded_position = measured(&doc) != 0;
        ensure!(
            measured(&doc) <= 1
                && (changes.is_none() || !guarded_position && measured(&revised) == 0),
            "a measured H90 point requires a separate exercised working selection"
        );
        let (program, changed) = self.compose(&mut revised)?;
        let data = program.offline()?;
        let yaml = serde_saphyr::to_string(&revised)?;
        let mut reread: Tone = crate::source::change_document(yaml.as_bytes())?;
        ensure!(
            reread == revised && self.compose(&mut reread)?.0.offline()? == data,
            "native H90 program changed after YAML round trip"
        );
        let names = [
            revised.a.algorithm.clone(),
            revised
                .b
                .as_ref()
                .map_or_else(|| BOOK.thru.name.into(), |b| b.algorithm.clone()),
        ];
        let preserved = changed.map(|c| c.preserved);
        let mut report = json!({"format":"rigzen.h90.draft.check","version":1,
            "definition":revised,"yaml":yaml,"valid":true,"changed":doc != revised,
            "native_changed":original != program,
            "native_sha256":digest(&data),"native_roundtrip_verified":true,
            "source":"private_library","defaults_verified":false,
            "preserved_assignments":preserved,"changed_assignments":changed.map(|c| c.total()),
            "eligible_for_review":false,"device_access":false,"device_write_allowed":false,
            "device_writes":0,"hardware_verified":false,"saved":false,"recall_verified":false});
        let mut copies = Vec::new();
        for (i, bank) in std::iter::once(&revised.a)
            .chain(revised.b.as_ref())
            .enumerate()
        {
            if let Some(Reference::Detached(Transfer {
                without_controllers: Origin::Pinned(origin),
            })) = &bank.reference
            {
                let side = ['A', 'B'][i];
                ensure!(
                    origin.side != side
                        && program.effects[i].assignments.is_empty()
                        && changed[i].total() > 0,
                    "invalid H90 controller-free copy"
                );
                copies.push(
                    json!({"algorithm":bank.algorithm,"from":origin.side,"to":side,
                    "reference":origin.program,"removed_assignments":changed[i].total(),
                    "mapping_preserved_on_copy":false,"changes_original":false}),
                );
            }
        }
        if !copies.is_empty() {
            report["controller_free_copies"] = json!(copies);
        }
        if changed.iter().any(|c| c.structural()) {
            report["assignment_actions"] = json!(changed);
        }
        if guarded_selector {
            report["requires_live_selector_exercise"] = true.into();
        }
        if guarded_position {
            report["requires_live_position_exercise"] = true.into();
        }
        Ok(NativeDraft {
            profile: self.profile.clone(),
            guarded_selector,
            guarded_position,
            program,
            names,
            report,
        })
    }

    pub fn draft(&self, bytes: &[u8], changes: Option<&[Adjustment]>) -> Result<Value> {
        Ok(self.compile(bytes, changes)?.report)
    }

    /// Cover each available position at least once, including the opposite
    /// side where a compatible example exists. Exercise every chosen pair
    /// through both native routes, an effect revision and an unchanged replay.
    pub fn regression(&self, expected: Option<usize>) -> Result<Value> {
        let effects = |side| {
            self.examples
                .iter()
                .filter(|(_, options)| options.iter().any(|e| e.usable(side)))
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>()
        };
        let a = effects('A');
        let b = effects('B');
        let scope = self
            .simulation_scope
            .as_deref()
            .context("no H90 library examples")?;
        ensure!(
            !a.is_empty(),
            "H90 library needs at least one compatible A effect"
        );
        let mut covered = BTreeSet::new();
        let mut pairs = 0usize;
        let mut records = 0usize;
        for i in 0..a.len().max(b.len()) {
            let left = a[i % a.len()];
            let right = if b.is_empty() {
                BOOK.thru.name
            } else {
                b[i % b.len()]
            };
            let mut doc = json!({"format":draft::FORMAT,"version":1,"name":"Native pair",
                "routing":"series","a":{"algorithm":left}});
            if right != BOOK.thru.name {
                doc["b"] = json!({"algorithm":right});
            }
            let first = self.compile(&serde_json::to_vec(&doc)?, None)?;
            let edits = Adjustment::parse_list(
                br#"[
                {"at":"layout","control":"routing","value":"parallel"},
                {"at":"a.settings","control":"input_gain_db","value":-2.0},
                {"at":"program","control":"mix_percent","value":75}
            ]"#,
            )?;
            let revised = self.compile(
                first.report["yaml"]
                    .as_str()
                    .context("missing H90 draft")?
                    .as_bytes(),
                Some(&edits),
            )?;
            let repeat = self.compile(
                revised.report["yaml"]
                    .as_str()
                    .context("missing H90 revision")?
                    .as_bytes(),
                Some(&edits),
            )?;
            first.simulate_reassignment(scope)?;
            revised.simulate_reassignment(scope)?;
            ensure!(
                first.names == [left, right]
                    && first.names == revised.names
                    && first.program.routing == "series"
                    && revised.program.routing == "parallel"
                    && revised.program.effects[0].properties[&0].scalar
                        == PropertyValue::Float(-2.0)
                    && revised.program.program[&0].scalar == PropertyValue::Float(75.)
                    && revised.program.effects[1] == first.program.effects[1]
                    && revised.program.effects[0].payload == first.program.effects[0].payload
                    && revised.program.effects[0].objects == first.program.effects[0].objects
                    && revised.program.effects[0].assignments
                        == first.program.effects[0].assignments
                    && revised.program == repeat.program
                    && repeat.report["native_changed"] == false
                    && revised.report["native_sha256"] == repeat.report["native_sha256"],
                "H90 native library revision or repeated check changed unrelated settings"
            );
            pairs += 1;
            records += first
                .program
                .effects
                .iter()
                .map(|e| e.assignments.len())
                .sum::<usize>();
            covered.insert(left);
            if right != BOOK.thru.name {
                covered.insert(right);
            }
        }
        if let Some(expected) = expected {
            ensure!(
                covered.len() == expected,
                "expected {expected} native H90 algorithms, verified {}",
                covered.len()
            );
        }
        Ok(
            json!({"algorithms":covered.len(),"position_a":a.len(),"position_b":b.len(),
            "pairs":pairs,"series_roundtrips":pairs,"parallel_roundtrips":pairs,
            "simulated_identity_reassignments":2*pairs,
            "assignment_records_preserved":records,"unchanged_repeats":pairs,
            "controls":native_edit::regression(self)?,
            "assignments":native_assignment::regression(self)?,
            "device_writes":0,"hardware_verified":false,"saved":false}),
        )
    }

    pub fn summary(&self, query: Option<&str>) -> Value {
        let mut models = BTreeMap::new();
        let wanted = |name: &str| query.is_none_or(|q| q.eq_ignore_ascii_case(name));
        for (name, examples) in &self.examples {
            if !wanted(name) {
                continue;
            }
            let sides = ['A', 'B'].map(|s| examples.iter().filter(|e| e.usable(s)).count());
            let choices = examples.iter().map(|e| json!({
                "reference":e.reference.program,"side":e.reference.side,
                "assignment_records":e.effect.assignments.len(),
                "without_controllers_on":e.without_controllers(name).ok().map(|_|if e.reference.side=='A'{"B"}else{"A"}),
                "effect_settings":e.effect.properties.len(),
                "bypass_editable":e.supports_bypass(),
                "object_controls":e.effect.objects.len(),
                "editable_controls":native_edit::available(name, e, &self.profile),
                "editable_assignments":native_assignment::available(name, e, &self.profile),
                "addable_assignments":native_assignment::addable(name, e),
                "json_payload":e.effect.payload.is_some(),
                "tempo_sync_off":e.effect.properties[&4].scalar == PropertyValue::Integer(0),
                "usable_on":(['A','B'].into_iter().filter(|s|e.usable(*s)).collect::<Vec<_>>())
            })).collect::<Vec<_>>();
            models.insert(name, json!({
                "examples":examples.len(),"A":sides[0],"B":sides[1],
                "without_controllers":{"A":choices.iter().filter(|v|v["without_controllers_on"]=="A").count(),
                    "B":choices.iter().filter(|v|v["without_controllers_on"]=="B").count()},
                "choices":choices,
                "registered_controls":BOOK.named(name).is_some(),
                "assignments":"preserved_unless_explicitly_edited","unavailable_examples":self.unavailable.get(name).copied().unwrap_or(0)
            }));
        }
        let unavailable = self
            .unavailable
            .keys()
            .filter(|n| wanted(n) && !self.examples.contains_key(*n))
            .collect::<Vec<_>>();
        json!({"algorithms":models.len(),"effects":models,"unavailable":unavailable,
            "bypass":{"at":["a.settings","b.settings"],"kind":"boolean","requires":"bypass_editable","working_write":false},
            "unmapped_reference":"Only if without_controllers_on matches the requested side. Set reference to {without_controllers: PROGRAM}. This removes all controller records and their embedded endpoints from the new copy. Only effect settings can change on that copy.",
            "routes":["series","parallel"],"defaults_verified":false,
            "device_write_allowed":false,"hardware_verified":false})
    }
}
