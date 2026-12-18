# Discover Quad Cortex controls

Use `rigzen tone models` to choose the models and settings supported by the tone builder. Use `rigzen qc-catalog` to investigate every model declared by a full-size QC, including unreviewed models, hidden helpers and plugin blocks. A declaration alone says nothing about the licenses or assets available to a particular player.

## Start with a private observation

These commands run offline. Choose one import source. Each output must be a new file under an existing private directory.

```sh
rigzen qc-catalog import --capture qc-target --out private/catalog.json
rigzen qc-catalog import --repo model-repo.bin --firmware 4.1.0 --out private/loose.json
rigzen qc-catalog import --hid session.hid --firmware 4.1.0 --out private/recorded.json
```

- A target archive from `read qc --target` includes the model repository. Rigzen checks the manifest and the target profile. A normal working snapshot or a preset export lacks this repository.
- A loose file contains the ModelRepo payload, a bounded gzip archive with one regular `ModelRepo.xml` member. The recording path expects 129-byte HID reports with report IDs. It reads exactly one device update on command 51, ignoring host requests and read acknowledgements. Convert any packet capture to that framing privately first.
- Both loose inputs require a declared three-part CorOS version. The firmware cannot be determined from the XML. A label for another release permits offline investigation of compatible layouts only. It never activates another live firmware profile.

**Hardware access** requires an explicit request. After closing other clients, `rigzen qc-catalog capture --out private/fresh.json` opens a single full-size QC on the supported CorOS 4.1.0 profile, uses the identity and compatibility handshake, requests ModelRepo and rechecks identity before disconnecting. It never requests a preset or directory, edits a control or saves a sound. The standalone path has synthetic transport coverage. A new live run still needs verification.

## Look up a sound

```sh
rigzen qc-catalog show private/catalog.json
rigzen qc-catalog show private/catalog.json --search Plate
rigzen qc-catalog show private/catalog.json --id 8012
rigzen qc-catalog diff private/catalog.json private/fresh.json
rigzen tone mcp --catalog private/catalog.json
```

Search matches a case-insensitive model or category substring, up to 40 results at a time. Repeat the search with `--after` and the returned `next_after` when present. An ID returns the effective ordered controls, exact declaration fields, inherited plugin ID and SKU pairs and registry comparison. The `tone` section gives reviewed authoring settings and scope where the registry matches. Always check model status before using individual control information.

The offline tone MCP server exposes `tone_catalog` with the same queries when started with `--catalog` or an existing `--capture`. Use `{}`, `{"search":"Plate"}` or `{"id":8012}`. It accepts no paths. The `--capture` option retains the reviewed receiver and target checks. The `--catalog` option enables the expanded offline draft workflow below.

## Create a catalog draft

Start `rigzen tone mcp --catalog private/catalog.json`. Ask for an amp, cab and short plate. The assistant can search by category or name with `tone_catalog`, check `offline_authoring.scope` and call `tone_models` with each ID for the exact keys. Use `tone_check`, `tone_preview` and `tone_apply` for the complete sound, then `tone_adjust` and `tone_apply` for each revision. Keep the YAML returned by `tone_status` in the private library.

The CLI uses the same validator and planner. Start with the bundled example and replace a block ID, model name and settings with a selection from the catalog. Use a fresh session directory for the first apply.

```sh
rigzen tone models 8012 --catalog private/catalog.json
rigzen tone example --out private/draft.yaml
rigzen tone check private/draft.yaml --catalog private/catalog.json --yaml
rigzen tone preview private/draft.yaml --catalog private/catalog.json
rigzen tone apply private/draft.yaml --catalog private/catalog.json --simulate --session private/draft-grid
rigzen tone status --catalog private/catalog.json --session private/draft-grid
```

Keep the normalized `rigzen.tone` YAML from `check --yaml`. It includes the model names, required switches and `catalog_sha256`. To change just the plate mix in the bundled example, run the following command.

```sh
rigzen tone adjust private/draft.yaml --catalog private/catalog.json --at R1C5 --control "MIX (%)" --value 15 --yaml
```

The command prints the revised YAML and leaves the input file untouched. Keep the accepted changes in the same definition and repeat the preview and simulated apply with the same catalog and session. A changed fingerprint, different route, replaced model or stale approval stops the revision. Omitted settings remain inherited with unknown values. Setting a control back to inherited appears as a change to `null`. A matching definition adds no checkpoint, including when `15` becomes `15.0`. A separate `tone save` with the same simulation options checks a YAML round trip and closes the draft.

| Scope | What the assistant can put in a definition |
| --- | --- |
| `reviewed` | Registered settings with their existing scopes. Drafts omit latch bindings and microphone selection. |
| `catalog` | Shared display numbers, booleans, exact choice labels and shared block bypass. Use the entire key including a unit or duplicate index. |
| `requires_asset` | The same settings plus an `assets` list on the block. Supply the number of private names in `required_assets.count`, such as `assets: [Left, Right]` for a dual IR. Paths and direct edits of hidden selectors are rejected. |
| `placement_only` | The block at its inherited settings with optional shared bypass. |
| `lane` | A reviewed input, output or mixer under `lanes`. |
| `excluded` | Search and inspect the reason. Keep the item out of the grid. |

Automatic rules apply to the full-size 4.1.0 profile. Rigzen resolves clones, checks explicit units and finite bounds, validates integer displays and checks exact choice counts. It supports linear and positive skew curves and strictly increasing point tables. Float step counts describe display positions. The planner preserves the requested value without rounding it to a guessed interval. A simple shared binary dependency is included automatically. Contradictory modes fail together. Hidden, dynamic, linked, ambiguous, symbolic and unsupported controls stay protected. A registered model with conflicting declarations cannot fall back to automatic rules.

**A catalog draft is offline.** `change_count` counts changed settings and `insertions` counts added blocks. `request_count` is always zero. The draft simulator cannot encode or send a QC preset. It cannot verify DSP headroom, external routing, asset availability, licenses, insertion defaults or sound. Use the [reviewed tone workflow](source.md#create-and-iterate-on-a-qc-tone) for native simulation and separately authorized hardware work.

### Move a fully reviewed draft into a normal tone session

When all blocks use registered controls, ask for an independent check of the whole draft.

```sh
rigzen tone check sound.yaml --catalog catalog.json --reviewed
```

The result contains standalone `yaml` and the source and reviewed definition IDs. Add `--yaml` for just the definition. In the offline catalog assistant, pass the draft as `definition` and set `reviewed` to `true` in `tone_check`. The source file, pending revision and catalog session stay unchanged.

Rigzen first validates the draft against the supplied catalog. It then checks every model, setting, routing choice and scene through the regular tone compiler. A generated block, named asset requirement, unsupported control or simulation-only mic level blocks the whole request. Only the catalog fingerprint may be removed. No partial result is returned.

Keep the returned YAML when ready to use the [regular tone workflow](source.md#create-and-iterate-on-a-qc-tone). Preview it without `--catalog`. Approvals and session state never transfer. The check grants no device permissions and cannot verify the target, licenses or sound.

## What the catalog records

The private JSON format is `rigzen.qc-catalog`, version 1. The Rust [document and checks](https://github.com/zendril/rigzen/blob/main/crates/rigzen-core/src/qc/source/repository/catalog.rs) define the schema. Its version is independent of the CorOS release, the [reviewed registry](https://github.com/zendril/rigzen/blob/main/crates/rigzen-core/src/qc/models.json) revision and Cortex Control's version.

| Field | Meaning |
| --- | --- |
| `device`, `firmware`, `firmware_source` | Full-size family, exact release and origin (`target_archive`, `declared` or `handshake`). |
| `definitions.categories` | Categories keyed by numeric ID with the vendor label and visibility declaration. |
| `definitions.models` | Model IDs mapped to name, category, parent, plugin, SKU, selected metadata and ordered local `params`. Model replacement metadata is distinct from clone inheritance. |
| Parameter | Name, kind, optional replacement index, default and declared fields. Preserve empty strings, symbolic bounds, steps, step labels, units, curves, conditional switches, display positions, visibility and link hints. Missing values stay unknown. |
| `sha256` | Consistency check over the canonical format, version, device, firmware, origin and definitions. It cannot authenticate an observation. |

The file excludes opaque session blobs, archive headers, unrelated XML, presets, personal asset lists and device identities. Keep the file private. The projection is intentionally narrower than the raw repository checks used during installation. A diff compares declarations across releases and traces changes into inherited layouts. It does not assess omitted fields, DSP behavior, migration safety or the sound. Always inspect unresolved layouts even when the projections match.

A control default in the XML is a declaration. Only an insertion readback establishes the value actually loaded. A linked scene index alone cannot establish assignment support. Omitted units, symbolic limits, dynamic behavior and point tables need interpretation before authoring. Rigzen keeps these separate from the [reviewed model rules](install.md#extending-model-support).

## Cross-checks and remaining gaps

Two independent archived 4.1.0 target reads produced identical version 1 declarations in offline review. They contained 33 categories, 633 model entries, 202 clone references and 4,683 local parameter declarations. Resolving inheritance yielded 8,791 control positions on 631 models. Of these, 8,788 specified a default (including empty strings) and 447 used symbolic bounds. MX Vibe and internal IOSettings have unresolved overrides. Counts include hidden and internal items.

All 30 registered models passed the existing declaration checks. Of their 329 control positions, 275 were reviewed and 54 remained protected. The reviewed builder exposes 25 grid blocks and three lane roles.

On the same observation, the draft planner accepted **599 grid blocks**. These comprised 25 reviewed blocks, 560 automatically editable blocks, ten editable loaders requiring named assets and four placement-only blocks. The remaining entries were three lanes, two routing helpers, 27 hidden or internal entries and two unresolved layouts. Of the grid blocks, 176 declared a direct or inherited plugin dependency. The offline check exercised 4,936 generated control keys. Across 38 simulated grids, each block took a revision, then the complete definitions reapplied without changes and round-tripped through YAML. Recompute the counts with `qc-catalog show` under `coverage.offline_authoring`.

Cortex Control 4.1.0 on Windows contained 13 plugin import mapping documents for 12 families. All 211 distinct model references counted per family matched unique names in that catalog. Common utility blocks also appear in mappings.

From the workspace root, compare an existing editor file with a private catalog. Supply the editor's exact release separately from CorOS.

```sh
cargo xtask editor-mapping --editor PATH --version X.Y.Z --catalog FILE
```

The helper validates the catalog checksum and reads the mapping documents without running the editor or checking accounts. It reports tentative plugin associations from exact unique model names and explicit plugin metadata. It preserves separate SKUs and leaves conflicting associations unresolved. Keep the output private.

Use Neural DSP's [device list](https://neuraldsp.com/device-list) for public model names, release introductions and plugin requirements. [Plugin activation](https://neuraldsp.com/getting-started/activating-plugins-on-quad-cortex) is a separate device and account check. Installed IRs, user captures, ownership, current settings and DSP availability need separate evidence. The repository [QC catalog skill](https://github.com/zendril/rigzen/blob/main/.agents/skills/qc-catalog/SKILL.md) covers follow-up investigation.
