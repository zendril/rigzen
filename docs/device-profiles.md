# QC and H90 device profiles

A device profile describes one device family and one exact firmware release. Rigzen can load both at startup. The player keeps the same editable tone in the private library. A [rig profile](profiles.md) still pins the player's own captures, MIDI mapping and protected positions.

## Check what a session will use

```sh
rigzen profiles status
rigzen profiles schema qc
rigzen profiles export qc --out qc.json
rigzen profiles export h90 --out h90.json
rigzen profiles validate qc.json
rigzen --device-profile qc.json --device-profile h90.json profiles status
rigzen --device-profile qc.json tone models 8
rigzen --device-profile h90.json models --h90 Room
```

Use new filenames. Plain `export` always exports the bundled data. Add `--active` to export the effective selection instead. Without a selection, Rigzen uses the embedded data. An invalid, missing or duplicate requested file stops startup. A missing selection for the other device leaves its built-in profile available.

Each CLI invocation and MCP server fixes its selection before loading registries. Restart the process to switch. `--device-profile FILE` and `--profile-dir DIR` are mutually exclusive. Pass the same flags to a tone assistant, for example `rigzen --profile-dir support tone mcp`. The generated client configurations for `mcp-config` and `source mcp-config` preserve the absolute selection paths.

## Install an update or roll it back

The [offline checks](https://github.com/zendril/rigzen/actions/workflows/ci.yml) stage an independent `rigzen-device-profiles-<commit>` artifact on main. It contains the QC and H90 JSON files, their identities and envelope schemas, and `SHA256SUMS`. Check that all platform jobs passed for the intended revision. Obtain the approved content digest from the trusted build log or another reviewed source. The digest in an untrusted download cannot establish its origin.

```sh
rigzen profiles install qc.json --store support --expect-sha256 <approved-profile-sha256>
rigzen profiles install h90.json --store support --expect-sha256 <approved-profile-sha256>
rigzen profiles history --store support
rigzen --profile-dir support profiles status
rigzen profiles rollback qc --store support --current-sha256 <current-qc-profile-sha256>
```

Choose a new or empty dedicated directory on a local filesystem supporting locks, hard links and atomic replacement. Keep it and its parents under your control. The store checks the selected files and the recorded history, serializes updates and checks the prior selection again before replacement. The first installation can match the embedded profile. For changed data, increase the device revision. A rollback checks the current digest and restores the preceding entry for that device. The first rollback can return to the embedded profile. A changed engine baseline requires a new store and a fresh review. Omit the selection flags to run the embedded baseline independently.

Installation has no network, startup search path or device access. Neither the directory nor the files update a running session. Keep the existing store for recovery until the new selection passes the checks you need.

## What can change in a data file

A v1 JSON document has exactly `format` (`rigzen.device-profile`), `version` (1), `device` (`qc` or `h90`), `firmware`, a positive integer `revision`, and `sections`. The document is limited to 4 MiB. Duplicate keys, unknown sections, inconsistent firmware and invalid cross-references fail validation. `profiles schema` describes the envelope. Use `profiles validate` for the complete typed checks.

| Device | Sections | What they control |
| --- | --- | --- |
| QC | `models` | Registered models, constants, tempo, layouts, parameter units and ranges, scene controls and existing operation limits |
| QC | `catalog_rules` | Catalog exclusions, protected controls, implicit units, loaders, external I/O, EQ scales, Looper X and Multivoicer rules |
| H90 | `models` | Program fields, standalone algorithms, defaults, assignments and supported layouts |
| H90 | `display`, `display_working`, `display_objects` | Display names, units, choices and input domains |
| H90 | `native_profiles`, `native_controls`, `native_legacy`, `assignments` | Relationships between saved and working controls, object mappings and assignment bindings |
| H90 | `domains`, `menus`, `activation` | Numeric limits, step rules, menu choices and selector dependencies |

The private QC ModelRepo catalog still supplies installed declarations. The H90 directory, library examples, working selections, verification journals and all personal tones stay outside the public profiles. A declaration alone cannot establish a license, device state or a successful test.

`sha256` is the SHA-256 of the compact serialization with the envelope fields in the order above and nested JSON keys sorted. Use Rigzen to compute it. Whitespace and key order do not change it. The separate `file_sha256` on export identifies the literal file bytes.

The current engine supports live operations on CorOS 4.1.0 and H90 1.13.3.91. A reviewed binding can retain its existing operations after a QC model display rename or a validated change to an existing H90 starting value. A profile may never increase the recorded hardware observations. Other changes to operational data set `requires_offline`. Use those files for supported offline discovery, tone editing, regression, comparison and migration. Select the existing reviewed profile as the reference for verification plans. Transport, wire formats, safety checks, edit and save authorization, recovery, and behavior that needs a new operation remain in the engine. Each live run still requires its normal explicit authorization.

When changing the bundled data, edit the source JSON for the affected sections and increment the device entry in `crates/rigzen-core/src/device_profile/revisions.json`. Export a new file and compare it with the prior distribution. Validate it on the oldest engine you plan to support. The prior engine makes its own decision about offline restrictions. If either selected profile requires offline use, the process blocks both transports. To use the other device on its own, start a new command with only that device's reviewed file.

## Review firmware changes

```sh
rigzen profiles diff --from qc.json --to reviewed-qc.json
rigzen profiles candidate --from qc.json --firmware 4.2.0 --out pending-qc.json
rigzen profiles candidate --from h90.json --firmware 2.0.4-beta --out pending-h90.json
rigzen profiles diff --from qc.json --to pending-qc.json --before previous-catalog.json --after next-catalog.json
```

Use the exact release label, including a beta suffix. These are examples of **pending** reviews. A candidate carries forward structural data, increments the revision, lists its inherited sections and removes prior test claims. Add `--replacement FILE` to supply a complete target profile or a JSON object of complete replacement sections. The candidate wrapper records the source and target hashes and the comparison. It cannot be installed or selected. Candidate data for a different firmware is unavailable to the live transports.

For a QC observation pair, supply complete private [catalog files](qc-catalog.md). For H90, supply unfiltered JSON from `rigzen tone models --h90 --capture <archive>` for each side of the comparison. Use `--before` and `--after` together. Missing observations remain unknown. A changed program or context can make current controls incomparable. The device files and reports belong in private storage.

A release announcement can start a review. Keep unverified operations blocked until the required compatibility checks pass. A review does not authorize a firmware update.

## Plan tests and check evidence

```sh
rigzen profiles tests qc
rigzen profiles tests qc --manifest private/inputs.json --stage scene --state unverified
rigzen profiles tests h90 --manifest private/inputs.json --search Flanger
rigzen profiles tests qc --manifest private/inputs.json --to pending-qc.json --all --out private/recheck.json
rigzen profiles tests h90 --manifest private/inputs.json --mcp
```

Reuse the [inventory input manifest](inventory.md). Rigzen replays the original evidence. A serialized inventory, profile or previous test plan cannot count as evidence. Without inputs, declaration cases show prerequisites. `current_inventory` means the current observations apply to this case. Read the individual stages to find what passed. `recheck_required` suppresses stale evidence. `declaration_only` means a matching observation is missing. Changing firmware invalidates earlier operation evidence.

Each case has a repeatable ID, a scope digest and a next trial or blocker. The queue is a review aid. Use the existing [QC trial](qc-catalog.md) and [H90 save](h90-live-save.md) workflows separately. Check fresh device state and exclusivity before any execution. Reversal, save, recall and listening remain separate.

Use `--kind`, `--search`, `--stage`, `--state` and `--offset` to page through 40 cases at a time. Counts cover the device. The queue follows the page. Use `--all` without filters for a complete local export. With `--mcp`, `profile_report` returns the startup result and accepts page filters on test plans. `profile_status` reports the fixed selection. The server accepts no paths or operations that install, roll back, write tones or access hardware.

## Qualify a specific operation

Use this workflow when a change fits an existing operation on the same firmware. Start with the smallest private [inventory manifest](inventory.md) containing the original evidence. Every approval replays those inputs. A new proposal rebuilds direct QC requests and H90 display requests from the current evidence. For a QC, include the target catalog and the relevant isolated trials. This example generates requests for additional scalar controls on a verified preset copy.

```sh
rigzen profiles qualify qc --manifest private/inputs.json --propose --out private/pending.json
rigzen --device-profile private/pending.json profiles qualify qc --manifest private/inputs.json
rigzen --device-profile private/pending.json --qualify-with private/inputs.json --qualification-sha256 <review-sha256> profiles status
```

Review the model IDs, control indices and shared or active-scene scopes. Remove unwanted entries from `direct_trials` before running the second command. Use the same selection and qualification flags on the subsequent `qc-edit` command. Each edit still requires the verified copy, the matching QC identity, a fresh plan and approval. Direct requests cannot unlock insertion, saves, routing or assigned controls. A scene request needs a separate scene trial. A newly qualified block must retain the tested parameter count, both sidechain flags clear and all eight values for the selected parameter. Approval covers the ordered trial plans and journals. Changing this evidence requires a new review. The checks reject changed ranges, mismatched units, selector dependencies and scales that fail endpoint or inverse conversion checks.

For an H90 with a completed two-point legacy knob exercise, use the same qualification sequence with `h90`. The proposal sets `display_input` on eligible position rules. It includes no private displays or values. Each request needs two different measured displays, an exact primary reversal and an independent native round trip. An additional history can document a reversal but cannot enable display input. The approved session must reproduce the same selection, address and both measured points. It then offers `display_choices` for [ordinary revisions](h90-native.md#refine-a-recalled-sound).

You can also supply a revised H90 profile and run `profiles qualify h90 --manifest private/inputs.json`. A new direct numeric working domain requires an independently registered saved object. A new saved object mapping requires the existing working domain. Both need a previously reviewed numeric control with the same label, scale, step and units, an unchanged native layout, matching display bounds, a reversed working exercise and an independent native round trip. A mapping cannot establish its own counterpart. The result makes no physical save or recall claim.

The report is available read-only with `--mcp`. Only a higher revision with every requested operation qualified and every other binding reviewed receives a `review_sha256`. The digest binds both profiles and the evidence scope. A saved report cannot replace the original journals. Select one pending profile per process. The CLI rechecks the digest before allowing live commands. Any fresh hardware action still has its own approval and device checks.

On the tested archives, replay qualified 123 shared controls on verified QC copies for CorOS 4.1.0 and 16 H90 measured display pairs for firmware 1.13.3.91. These counts describe the specific proposals and their evidence. The checks ran offline. Rebuild proposals from your own observations for a different device or library.

## Review recovery dependencies

Before replacing a unit, run the review from a clean checkout of your private library. Start with the same Rigzen release and profiles you used to author the sound. Keep those profiles with the private configuration if you rely on a particular revision. Save the review privately. It can contain model and asset names, controller assignments, routes, program slots and fingerprints.

```sh
rigzen profiles recovery rig.yaml
rigzen profiles recovery program.yaml --h90-target pending-h90.json
rigzen profiles recovery collection.json --collection --qc-target pending-qc.json --h90-target pending-h90.json --out review.json
rigzen profiles recovery collection.json --collection --mcp
```

Use a standalone source, a QC or H90 tone, or an [independent H90 program](h90.md#keep-an-independent-h90-program). For a [source collection](source.md#share-programs-across-a-collection), pass its index with `--collection`. The resolver checks every adjacent member, including unused programs. A shared program has one definition and a list of users. Check both the preset-load and manual roles.

The active profiles validate the original. Each optional target accepts a complete profile or a pending candidate for comparison. Omit a target to use the active profile for that device. CLI and MCP run the same checks offline. The MCP tool `profile_report` returns the result fixed at startup. Restart after changing any input. Use `--out` to write a new JSON file instead of serving MCP.

Read the report in this order.

1. Check `manifest.members` for the sound revision, inherited settings, assignments, physical ports, MIDI links and unresolved requirements. A draft can still depend on insertion values or a private reference. A resolved collection mapping can satisfy the external program change reported for a standalone member.
2. In `manifest.devices`, check the source and destination firmware, profile revision and SHA-256. Inspect the required QC model layouts, plugin and SKU pairs, H90 algorithm identities and construction layouts. Object-based H90 effects carry their ordered fields and native code where a product or version string is unavailable.
3. Check `manifest.assets` and `blockers`. A successful command means the review ran. Also inspect each member's separate deployment blockers. No offline result establishes installed licenses, physical wiring, a successful save or a listening result.
4. Inspect `proposal.changes` for differences at each affected declaration. For example, if Room Size was omitted and its starting value changes from 74 to 75, `pin_inherited_value` proposes an explicit 74. An explicit setting stays intact. Resolve changed units, scales, layout positions and removed capabilities before rebuilding. Rigzen never guesses a conversion.

Repeat with the same inputs to reproduce `review_sha256`. The proposal leaves every definition in place. It grants no permission and cannot be applied to a device. For supported editable tone formats use [the separate migration command](#migrate-a-private-tone) to export reviewed changes to a new file.

### Check private asset content

```sh
rigzen profiles recovery draft.yaml --catalog source-catalog.json --assets assets/manifest.yaml
rigzen profiles recovery draft.yaml --catalog source-catalog.json --target-catalog next-catalog.json --target-library next-library.json --assets assets/manifest.yaml
```

Supply the matching private QC catalog for a catalog draft. A standalone QC tone can use `--mics` for a local microphone menu. H90 drafts that reference examples need the original local `--capture` archive and `--h90-library`. An independent program needs neither. Catalogs and libraries are local inputs. These commands never connect to the devices.

Keep one `rigzen.assets` manifest in private storage. Version only content you can retain. Leave trial logs, captures of device traffic, credentials and generated presets out of source control. This example uses the SHA-256 of the three synthetic bytes `abc`. Replace the example name, file and digest with your own.

```yaml
format: rigzen.assets
version: 1
assets:
  - kind: ir
    name: Example cabinet
    file: ir/example.wav
    sha256: ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad
  - kind: capture_v2
    name: Example amp
```

Use the exact logical name and one of `ir`, `capture_v1` or `capture_v2`. The sound determines the loader and one-based channel order. Use a regular file directly under `ir/` or `captures/` beside the manifest. Use a portable filename containing letters, digits, hyphens, underscores or periods. File entries need a lowercase SHA-256. Omit the file if the content is unavailable. Keep its known hash when possible. The review flags missing files, empty files, digest mismatches and content that was never archived.

To consider a replacement, add both names and their hashes under `assets` and add an optional top-level list like this.

```yaml
substitutions:
  - {kind: ir, from: Example cabinet, to: Alternative cabinet}
```

Both entries must have the same kind and generation. A substitution is a listening and editing decision. It never satisfies the original requirement. A destination library can confirm an unambiguous name in its inventory. Only the archived file bytes can pass the local checksum check. Rigzen cannot extract or reinstall IRs or Neural Captures. Verify their installation, plugin entitlements and sound separately.

## Migrate a private tone

```sh
rigzen profiles migrate --from h90.json --to pending-h90.json --tone sound.yaml
rigzen profiles migrate --from h90.json --to pending-h90.json --tone sound.yaml --approve <review-sha256> --write-yaml revised.yaml
```

The first command previews changes and prints `review_sha256`. Review the proposed definition and repeat the same inputs with that digest to create a new file. The original remains untouched. A successful offline migration makes no claim about the target firmware, the sound or any saved slot.

Supported inputs include standalone QC tones, QC catalog drafts with both `--from-catalog` and `--to-catalog`, H90 standalone programs, sparse working changes and supported drafts. Full programs can make previously implicit defaults explicit. Working changes stay sparse. Unresolvable library references, changed dependencies or domains, unsupported layouts and ambiguous renames stop the migration.

Supply `--mapping` for reviewed renames. For example, a synthetic change in a QC control label would use a document like this with the actual digests and exact keys.

```json
{
  "format": "rigzen.tone-migration",
  "version": 1,
  "from_sha256": "<source profile digest>",
  "to_sha256": "<target profile digest>",
  "models": [
    {"from": 16005, "to": 16005, "controls": {"LEVEL (dB)": "OUTPUT (dB)"}}
  ]
}
```

For a catalog migration include `from_catalog_sha256` and `to_catalog_sha256` as well. H90 rules use algorithm names and display keys. Review the source and target versions, settings and mapping together. No session, hardware permission or evidence transfers with the definition.
