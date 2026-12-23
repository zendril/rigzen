# Sound reconstruction baseline

The player keeps one private YAML or JSON definition. The offline API in
[`rigzen_core::sound`](../crates/rigzen-core/src/sound.rs) projects it into
typed musical settings and a reconstruction assessment. This projection is
for analysis. Keep the original file as the editable source. Reports may
contain private names, settings, dependency pins and fingerprints.

## Phase 0

The integration point is `0f3a973607ea352b0331cd4f46f774e157471938`.
It includes the first integrated QC and H90 feature changes. Later connected
trials, pending evidence and other branches do not change this baseline.
On Windows with Rust 1.100.1, formatting and Clippy passed and the
unmodified workspace passed 1,110 tests with no failures or ignored tests.

Use the workspace checks and synthetic fixtures for repeatable comparisons.

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo build --locked --workspace
cargo xtask smoke
cargo run --locked -p rigzen -- inventory
cargo run --locked -p rigzen -- source yaml --example --out target/architecture-example.yaml
cargo run --locked -p rigzen -- source capabilities target/architecture-example.yaml --compact
```

Use a fresh example path on subsequent runs. An inventory without private
inputs has unknown connected coverage. Do not check private inventories or
generated definitions into this public repository.

The synthetic capability report at this revision rebuilt all three roles.
The QC had 108 controls, with 42 editable and 66 protected. Its build
required 55 matching defaults and reported unsupported stomp creation.
Both H90 roles had ten controls. The series role had two assignments and
no creation blocker. The parallel role had three assignments and an
unsupported creation layout. The paired workflow test checks both blockers.

### Evidence at the integration point

| Scope | Existing connected evidence | Remaining limit |
| --- | --- | --- |
| QC working grid | [Placement and setting or bypass trials](qc-catalog.md) for 599 models on CorOS 4.1.0 | This does not establish every control, routing option, firmware or insertion default. |
| QC persistence | [Selected parallel layouts](qc-routing.md) and a [catalog tone with dependencies](qc-catalog.md) passed save and recall. [Reopening](qc-reopen.md) keeps the checked session. | Independent reconstruction of all catalog tones and adopting arbitrary presets still need verification. |
| H90 programs | [Private library examples](h90-native.md) covered 75 algorithms across 38 programs. | Algorithm placement on one side does not qualify every pairing or controller assignment. |
| H90 persistence | [Live save trials](h90-live-save.md) include two exact recall differences. | Preserve both historical failures. An encoder round trip cannot resolve them. |
| Paired operation | [Reviewed installations](install.md) check mappings and roles against inventories. | Recovery of a complete replacement unit and unattended replay remain unverified. |

No new cargo feature switch is needed. Keep [experimental device operations](../README.md#experimental-live-inspection),
device mode, trials, execute flags, save approvals and recall approvals separate.
The architecture checks use none of those operations. No listening comparison
is implied.

### Acceptance checks

Run `cargo test --locked -p rigzen-core sound::` for the focused contracts.
The full workspace suite also checks CLI and MCP parity and historical replay.

| Player action | Synthetic assertion | Current boundary |
| --- | --- | --- |
| Create and change gain, treble and mix | [Workflow](../crates/rigzen-core/src/sound/tests/workflow.rs) checks four initial insertions and one request per edit, with no re-placement. | Insertion values in the simulator are synthetic. |
| Preserve, conflict or adopt a manual turn | The same test requires an unchanged snapshot after a conflict, preservation across three edits and explicit adoption before saving. | An unchanged definition and adoption of the present value both send zero changes. |
| Save, recall and restart | Compare simulated recall, reconstruct the working checkpoint between edits and reject a second save after restart. | A closed checkpoint cannot attest or reopen a physical preset. |
| Rebuild either device without history | Build from the paired synthetic definition alone. Compare the QC and both H90 role digests against the original independent files. | Device binding, import, MIDI checks and physical readback remain separate. |
| Interrupt delivery | [Journal tests](../crates/rigzen/src/rig_install/status.rs) keep an intent with missing or invalid readback unresolved. The QC test `interrupted_blank_change_reports_the_stage_without_repeating_a_request` checks that the request is issued only once. [H90 replay](../crates/rigzen-core/src/h90/install/live_session/tests.rs) requires independent observations. | Automatic retry and resume remain blocked. |

### Compatibility rules

* Use the original validators, size limits, duplicate-key rejection, typed
  ranges, manifest checks and protected source checks. Reject unknown fields.
* Keep the original definition, preview, journal and approval hashes in their
  existing namespaces. Replay old records with their original checks.
* A future schema change needs a versioned, reviewable migration. Do not
  silently rewrite definitions, sessions, evidence or approval identifiers.
* Keep device observation and authorization in the existing execution layer.
  Neither can be provided by the desired definition. A semantic revision
  cannot satisfy a native readback or a write permit.

For example, the [QC phase permit](../crates/rigzen-core/src/qc/source/install/tone/catalog_session/permit.rs)
keeps its initial observation fingerprint and authorized build ID.
An [H90 working session](../crates/rigzen-core/src/h90/install/live_session.rs)
binds its selection and current observation to a separate revision review.
The [paired installer](../crates/rigzen-core/src/source/install/rig.rs)
checks its own rig ID and confirmations. None of these runtime identifiers
enters the musical revision, even when the destination stays the same.

## Phase 1

```rust
use rigzen_core::sound::{Inputs, Reconstruction, SoundDefinition};

let bytes = rigzen_core::h90::tone::EXAMPLE.as_bytes();
let sound = SoundDefinition::parse("clean-room", bytes)?;
let report = serde_json::to_value(sound.reconstruction())?;
let offline_files = sound.rebuild()?.files;
assert!(offline_files.contains_key("h90-offline.pgm90"));
let assessment = Reconstruction::assess(bytes, Inputs::default());
assert_eq!(report["status"], "portable");
assert_eq!(assessment.status, sound.reconstruction().status);
```

Supply a stable, private library key. Moving or renaming the file does not
require changing this key. A new key identifies a different sound even if
its settings match. The versioned revision covers the normalized typed
configuration. A paired MIDI destination has its own ID. Changing the slot
recomputes the derived program change and QC native fingerprint without
changing the musical revision. Independent MIDI stays in the revision,
including PC zero. The default scene, manual scene and MIDI table index
are retained. No destination is inferred for an independent sound.

| Input | Typed form and evidence |
| --- | --- |
| `rigzen.tone` | Validated QC blocks, lanes, routing, scenes, bypass, assignments and overrides. Supply a QC catalog or microphone map via `parse_with` when needed. Missing insertion settings remain unresolved. |
| `rigzen.h90` | A standalone program resolves to the same typed definition as its complete source. The inherited map records filled controls and properties. A working patch stays sparse. |
| `rigzen.h90.draft` | Preserve the authored effects and assignments. For library mode pass a native library. It checks and pins the chosen examples. Display drafts cannot bypass standalone review. |
| `rigzen.h90.live-tone` | Preserve the exact pinned draft and the per-side working changes. The live parser checks structure. Supplying a library also checks the pins. Live eligibility still needs the matching session. |
| `rigzen.rig` and `rigzen.source` | Build and check every role, including protected performance and routing fields, before separating the paired destination. Registry coverage and native file digests are distinct from device evidence. |

`Reconstruction::assess` returns a machine-readable result even if validation
cannot finish. `SoundDefinition::parse_with` rejects invalid documents and
missing required validation inputs without assigning a revision. Check
every entry in `requirements`. The summary reports the most restrictive
status in the following order.

| Status | Meaning |
| --- | --- |
| `unsupported` | The supplied definition or validation input was rejected. |
| `partial` | Some settings or a complete arrangement still need review or support. |
| `requires_session` | A sparse change or protected control needs matching working state. |
| `requires_assets` | Supply and verify the named external assets. |
| `requires_reference` | Supply the required defaults, library example, catalog or external mapping. |
| `portable` | The declared settings can be rebuilt offline without private history. Check deployment blockers separately. |

`rebuild()` is available only for a portable configuration. It restores
the derived MIDI message from the typed link and destination, then repeats
the source checks and compares every rebuilt role's digest.

Hardware readiness and write permission are always false here.

## Phase 2

The [acceptance and replacement guide](source.md#keep-an-accepted-qc-sound)
describes how to keep an independent QC source. Resolution starts
at the last fully verified grid in the editing session. It uses the
existing source compiler and checks its output against the accepted
configuration. No native template, device identity or session permission
enters the YAML.

The [CLI and MCP regression](../crates/rigzen/tests/tone_iteration.rs)
deletes its synthetic journal and draft and starts a new assistant.
The [receiver test](../crates/rigzen-core/src/sound/replacement.rs)
checks two simulated identities and refusal to overwrite other content.
These tests establish offline reconstruction only. A replacement QC
still needs its own observations, permissions, asset checks, independent
save and recall evidence and a listening test.

## Phase 3

The [independent H90 program](h90.md#keep-an-independent-h90-program) is
a private, complete input to `SoundDefinition`. A player can create it from
an independent program, a draft with registered algorithms, a checked
library draft or a [reviewed live tone](h90-native.md#accept-working-settings-offline).
The live path reuses the save projection and precision checks. A zero-edit
plan alone cannot accept a hand adjustment. A later full refresh must
match the revision, working state and saved inventory bound to the review.
This path leaves the working session and its protections in place.

The [resolver](../crates/rigzen-core/src/h90/source/portable.rs)
reconstructs both effects and compares the entire program, allowing
canonical JSON spelling. The [effect codec](../crates/rigzen-core/src/h90/source/portable_effect.rs)
preserves typed scalars, linked positions and subdivisions, ordered
assignments and their ranges. The common target tables are regenerated
and checked. Unsupported layouts require the original example. The
settings digest detects accidental edits and grants no device permission.

The [synthetic receiver](../crates/rigzen-core/src/h90/source/replacement.rs)
assigns directory references by effect name and allocates new program
and side identities. It checks the saved data, decodes the slot again
for recall and refuses to replace different content on repeat. This
tests file reconstruction. The physical working reply, firmware rounding,
controller response and sound still require separate device evidence.
The larger private library pairing totals describe the earlier draft
workflow. Independent coverage depends on the specific selected layouts.

## Phase 4

The [offline recovery review](device-profiles.md#review-recovery-dependencies)
derives a manifest from checked `SoundDefinition` values. The
[core review](../crates/rigzen-core/src/sound/recovery.rs) validates
collections with the existing resolver, retains the checked pairings
and reads each declared file once. It keeps the original spelling of
compact definitions long enough to distinguish implicit defaults from
explicit choices. The existing source and approval digests keep their
original meanings.

The CLI supplies local files. Core validates logical asset names, kinds,
channels and content pins. The proposal compares the used declarations
and preserves original settings. The review digest includes the proposed
profiles, content check results and blockers. It never enters a save or
deployment path. The [tests](../crates/rigzen-core/src/sound/recovery/tests.rs)
exercise synthetic replacements, dependency changes and untouched inputs.
Installation on a replacement, entitlement, recall and listening still
require independent evidence.

## Phase 5

The [sound session](../crates/rigzen-core/src/sound/session.rs) owns one
offline conversation. The [CLI and MCP entry points](../crates/rigzen/src/sound.rs)
share request types and dispatch. The operator chooses the directory
and grants at startup. Only validated keys cross into the file adapter.
Device transports, selection commands and physical save permissions are
absent from this interface.

Creating or opening validates the draft immediately. The adapter resolves
a complete independent QC grid or H90 program, verifies its native rebuild
and exposes settings for review. Each revision uses the existing QC
variation or H90 portable program checks. The [working simulation](../crates/rigzen-core/src/sound/session/working.rs)
compares the previous application, current draft and simulated receiver.
It checks the complete projection after preserving hand edits and blocks
acceptance until they are reconciled.

A fresh, expiring session issues single-use decisions bound to the sound,
revision, operation and review. Acceptance returns a definition. A
separate library review retains the exact bytes to publish. The
[file adapter](../crates/rigzen/src/sound/library.rs) rechecks the original
under an exclusive staging name and publishes in the same directory.
[Readback and recovery](../crates/rigzen-core/src/sound/session/persistence.rs)
compare bytes and rebuild settings. An uncertain publication requires
inspection before any further changes.

The [conversation tests](../crates/rigzen-core/src/sound/session/tests.rs)
and [process tests](../crates/rigzen/tests/profiles/sound.rs) use synthetic
inputs. See the [private library guide](source.md#keep-a-sound-in-a-private-library)
for the protocol, supported edits and recovery steps. A successful local
reopen establishes no physical device or listening result.

## Phase 6

The [deployment planner](../crates/rigzen-core/src/sound/deployment.rs)
extends the collection workflow with a separate versioned layout.
It reads each selected definition once, resolves shared programs and
projects MIDI into a copy of each complete grid. The independent sound
revision stays stable when a destination moves. The settings digest
includes the projected PC. Manual scene choices stay in the placement
graph. The planner decodes the resulting grid and checks its MIDI table.

The [scope resolver](../crates/rigzen-core/src/sound/deployment/configuration.rs)
validates the complete declaration before requesting any files.
The [operator interface](../crates/rigzen/src/profiles/deployment.rs)
confines members to the layout directory tree and supplies checked target
archives or a separate hypothetical inventory. Both CLI and read-only MCP
use the same plan.

The [QC adapter](../crates/rigzen-core/src/capture/deployment.rs) uses
directory bindings and model declarations. It leaves occupied saved
contents unknown. The [H90 adapter](../crates/rigzen-core/src/h90/install/deployment.rs)
checks saved settings and aliases. An optional prior inventory can
establish a previous exact match under the same identity. A change to
occupied material always blocks replacement.

The [ordered checks](../crates/rigzen-core/src/sound/deployment/plan.rs)
retain the recovery review and name prerequisites for every sound.
An in-memory projection checks that repeating the desired placements
requires no more creations and preserves other records. This phase
issues no execution token or device receipt. Fresh preflight, physical
creation, interruption recovery and recall remain separate work.
See the [offline guide](install.md#plan-a-managed-rig).

## Phase 7

The [recovery rehearsal](../crates/rigzen-core/src/sound/deployment/restore.rs)
shares the layout resolver, selected definitions, recovery checks and
ordered graph with Phase 6. Each [simulated receiver](../crates/rigzen-core/src/sound/deployment/restore/receiver.rs)
has an independent identity. Reopening its stored native data establishes
the simulated contents at a position. An empty receiver requires no
alternate sound or extra save. Hardware preconditions remain visible.

The [state machine](../crates/rigzen-core/src/sound/deployment/restore/run.rs)
checks the whole selection before publishing. A [private journal](../crates/rigzen-core/src/sound/deployment/restore/journal.rs)
binds the accepted revisions, initial inventory, profiles, graph and
receiver identities. Save intent includes the exact expected fingerprint.
Only the invocation that records the intent can attempt a single exclusive
publication. After interruption the only path forward from that intent
requires independent matching observations. Changed or absent results
hold the remaining work.

The [local adapter](../crates/rigzen/src/profiles/restore.rs) uses
process locks, synced staging files and exclusive publication. It can
replace only the checkpoint cache. A checkpoint records the completed
prefix, current phase, observation fingerprints, remaining actions and
journal head. Normal reads check its binding, state and last event, then
replay any later events. Full audit reconstructs the state from the first
event and compares the checkpoint. Digests detect accidental changes.
Journal files and receiver data must remain under the operator's control.

The [interruption tests](../crates/rigzen-core/src/sound/deployment/restore/tests.rs)
cover both sides of publication, verification failures and repeat runs.
See [the operator walkthrough](install.md#rehearse-a-restore-and-resume-it).
The live installers retain their original approval and recall requirements.

## Phase 8

The [configuration review](../crates/rigzen-core/src/sound/deployment/coverage.rs)
is a read-only projection of the selected layout, recovery manifest and
placement decisions. The [matrix](../crates/rigzen-core/src/sound/deployment/coverage/catalog.rs)
provides the same five classifications to the CLI and the fixed MCP
report. Only definitions and intended positions can be fully managed.
A manual requirement in the layout is an expectation. It never satisfies
a prerequisite or a verification check.

The [field classifier](../crates/rigzen-core/src/sound/deployment/coverage/fields.rs)
counts the projected settings after MIDI resolution. It handles both
H90 representations, separates shared QC values from scenes and reports
unrecognized groups as unknown. [Prerequisites](../crates/rigzen-core/src/sound/deployment/coverage/facts.rs)
come from the existing firmware, catalog and asset review. A named loader,
a pinned file, installed content and a listening check represent distinct
evidence.

Plans report the original inventory findings. Rehearsals derive outcomes
from the journal and fresh simulated receiver observations. Uncertain
delivery and blocked positions remain visible. The deployment digest is
computed before adding coverage so existing journals retain their binding.
A separate coverage digest includes the evidence and any rehearsal issues.
Changing the underlying layout still changes the review.

See the [coverage guide](install.md#check-configuration-coverage) and
[synthetic tests](../crates/rigzen-core/src/sound/deployment/coverage/tests.rs).

## Phase 9

The [three-way comparison](../crates/rigzen-core/src/sound/revision.rs)
compares intent and fresh state after each adapter handles its own units
and quantization. A matching request needs no operation. An unrelated
manual edit is preserved. Divergent edits to the same setting block the
revision. The H90 still checks its selected baseline, and the QC still
checks its scene scopes, model dependencies and protected bytes.

A [conversation](../crates/rigzen-core/src/sound/session.rs) binds each
single-use decision to the session, sequence, key, operation, revision
and preview. A publication grant carries the exact bytes reviewed.
The grant is consumed before publishing. A missing reply requires a
fresh read before another decision.

The [planner](../crates/rigzen-core/src/sound/deployment/plan.rs)
retains typed actions, task kinds, placement findings and profile
compatibility. The simulator consumes these directly. The same journal
progress drives the next action, the readback assessment and the
human-facing report. The serialized version 1 graph and its review
digest retain their original meaning.

The [layout preflight](../crates/rigzen-core/src/sound/deployment/restore/preflight.rs)
uses the same encoders, position checks and simulated readbacks.
[Inventory stages](inventory.md#check-the-sounds-in-a-deployment)
keep those results separate from hardware evidence. A firmware
declaration can introduce a model using an existing domain. Each new
operation or protocol encoding still needs its own validation and
evidence. Declaration-only tests cover both device families.

## Phase 10

[Recovery acceptance](install.md#test-a-recovery-checkout) takes the full
declared layout through the same preflight as inventory. The
[standalone test](../xtask/src/smoke.rs) copies the executable into a
second empty directory with just a layout and three synthetic definitions.

The [acceptance runner](../crates/rigzen-core/src/sound/deployment/restore/acceptance.rs)
reconstructs both simulated receivers, replaces each independently and
compares the surviving files. Each run replays its journal and repeats
the plan with fresh history. Completion requires zero repeat saves.
Interruptions exercise the same QC operation receiver and journal
boundaries used in offline restoration. A missing result after intent
stays uncertain. A matching result is reconciled once. Recall and final
verification can be repeated without another save.

An optional [audio comparison](audio.md) contributes measurements from
checked files. This cannot lift a recovery blocker or attest to physical
signal paths, controllers, recall or listening quality. The hardware
acceptance test needs separate evidence.
