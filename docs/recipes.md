# Draft and review a tone recipe

A schema 1 recipe records the observed setting in `base` and the desired setting in `value`. Keep the original export. A recipe describes selected controls and omits native data needed for recovery.

For [capture folders and profiles](profiles.md), keep the generated `capture_id` unchanged. Review `captures.warnings` in the plan. The recipe is bound to the selected evidence. Use the same inputs for planning and staging.

## Read-only QC patch

Use `qc-patch` alongside a schema 1 recipe when documenting a sound or comparing scenes. Available since dev.12, with broader coverage in dev.13. This command runs offline against a QC capture directory, raw preset, diagnostic JSON, profile or the demo. Output is JSON on stdout unless you choose a new file with `--out`. Keep these reports private because they include preset names, scene and stomp labels, mic selectors, routing and MIDI data.

```sh
rigzen qc-patch --qc baseline --out patch.json
rigzen qc-patch --qc baseline --scene B --out scene-b.json
rigzen compare A B --qc baseline
```

The document has `format: "rigzen.qc-patch"`, `version: 1` and `editable: false`. It omits capture IDs and device identifiers. The edit commands reject this format. A patch describes observations and lacks the native data needed to clone or restore a preset.

Use `qc.controls[ADDRESS]` to look up a control by position. For example, `R2C3.param[1]` is parameter index 1 and `R2C3.bypass` is the bypass table at the same position. `values` maps scene letters to states or display values. `--scene` restricts those tables to one letter. Static controls remain under `shared`. The independent `scene_mode` flag is null when assignment evidence is missing.

| Kind | Meaning |
| --- | --- |
| `continuous` | Display value with catalog unit. `recipe_covered` refers to a full unfiltered schema 1 draft. The scene filter on `recipe` excludes static controls. |
| `switch` | A known two-state control such as BRIGHT. True corresponds to native float 1. Every value must be float 0 or 1. |
| `selector` | A catalog label for an exact native step. Scene comparisons add `before_label` and `after_label` when known. |
| `mic_selector` | A nonempty microphone selector on a supported cab. |
| `bypass` | True means bypassed. A false value means the block is enabled. |
| `unresolved` | No proven conversion for this control or table. The report leaves the interpreted value null. |

`coverage.schema_1_omissions` lists controls absent from the editable QC recipe. `unresolved` and `unknown_bypass_assignment` identify narrower gaps. `compare` and MCP `compare_scenes` include the omission and unresolved lists for changed addresses only. They retain raw values and add `kind`, `recipe_covered` and boolean `before_state` and `after_state` where known. A switch or bypass change can explain a difference even when two continuous recipes agree.

`qc.models`, `routes`, `scene_labels`, `default_scene` and `midi` preserve the decoded QC context. `dependencies.qc_on_load_table` points to `qc.midi.midi_messages`. Messages do not prove a recall or a scene-specific target. `dependencies.h90_manual_pairing` stays null. Document a manually chosen program separately. `coverage.gaps` also identifies missing topology, assets, assignments and H90 routing. Use an [H90 patch](h90.md#saved-routing-and-assignments) for saved performance settings and a separate H90 recipe for supported controls.

### Coverage by position

Use `coverage.catalog` in a QC inspection patch to review the limits of the control catalog. The same evidence appears in a standalone source check under `qc.coverage.catalog` and on each QC candidate in a collection report.

- `unknown_models` lists model IDs without a known layout. `missing_parameters` lists expected positions that have no observation.
- `outside_catalog` identifies extra positions beyond the documented parameter count. A trailing zero still counts as a native setting. Rigzen preserves its type and value in a supported source and never treats it as a switch.
- `unverified_scales` contains the known endpoints, units, steps or symbolic constants for settings without a verified conversion. Integer display steps do not prove that a stored value lies exactly on a step. Unresolved logarithmic skews and symbolic limits remain read-only.

In dev.13, `qc-patch` reports `coverage.schema_1` for a full draft. The summary includes the same counts at `qc.schema_1`. A recipe plan includes `qc_coverage` for the actual selection. Check these fields even if `differences` is empty.

- `grid` counts occupied cells. `lanes` counts input, splitter, combined splitter, mixer and output controls separately. `without_schema_1` lists positions where a full draft would produce zero settings. `not_selected` includes positions left out by a partial recipe.
- `blocks[ADDRESS]` gives the model, parameter count, unresolved parameter count, number of recipe parameters, available rows and selected rows. An assigned parameter contributes eight rows to a full draft. A static parameter contributes one. Bypass and stomp assignments are independent of these counts.
- `complete_preset` stays false. A full draft can miss switches, selectors, dependencies, native settings and performance behavior. Review IDs still cover the original inputs, recipe and staging decision. Counts are derived for display. Older reports must match their entire original catalog projection before Rigzen uses the new one.

The offline catalog adds controls for models 8, 10, 1028, 5011, 6012, 7024, 8012, 12025, 12036, 18001, 24003 and 32078. It also includes amp graphic faders and splitter balance. Live edit permissions are unchanged. Model 32078 uses BALANCE from −1 to 1 on both microphones. Mono cabinets use PAN from 0 to 10. Check both selectors, microphone bypass and polarity in the patch. Microphone levels retain their native floats. No dB conversion is inferred. Model 24003 FREQ and RESO retain their values with reason `unresolved_LOG_SKEW`. Pitch settings with uncertain quantization also remain read-only.

For each control, `native_count` records the original table length. `native_values` maps selected scene letters to typed values. Static copies use `native_shared` when identical and `native_table` when they disagree. A nonempty opaque string becomes `{"string_redacted":true}`. Only recognized mic selectors can expose text. Review `dependencies.mic_selectors` against the target's available assets. The report does not include audio or prove that assets are installed.

`qc.scene_colors` uses native color codes when all eight are present. `qc.stomps` retains zero-based switch indices, roles, grid addresses, labels, momentary settings and unresolved mappings. A missing momentary setting is null. `qc.model_metadata`, control `metadata` and `qc.global` retain observed expression, sidechain, level and tempo information. These fields give evidence for a future rebuild. They do not authorize edits. A diagnostic JSON export can omit data present in a native file.

## One scene

```sh
rigzen recipe --demo --block R1C1 --scene B --out lead.yaml
```

Set `value` to `3.0` and leave the other fields as generated. The resulting synthetic example looks like this.

```yaml
schema: 1
qc:
  name: Soundcheck
  firmware: synthetic
  controls:
    - address: R1C1.param[0]
      model: 16005
      scene: B
      control: LEVEL
      unit: dB
      base: 1.8155250180786737
      value: 3.0
```

Run `rigzen plan lead.yaml --demo`. The target is an absolute 3 dB control setting. The increase from the base is about 1.18 dB. The example predicts no particular listening level.

For a real QC snapshot use `--qc before.pb` or `--qc before.json` in place of `--demo`. Use the same export format for subsequent plans. Diagnostic JSON includes firmware while a bare preset has no firmware evidence. The block filter matches one complete address, including any lane index. A scene filter excludes static controls. Omit the scene to include supported static and scene settings. Omit both filters for the full draft.

The draft includes continuous QC controls with a known conversion. Unsupported switches, ambiguous static values and unrecognized models stay outside the recipe. Use `inspect` to see their raw values. Diagnostic JSON and the demo support QC preview only. Use native bytes to create a local copy.

## Review against a fresh export

```sh
rigzen plan lead.yaml --qc current.pb
```

Use this command with a recipe originally drafted from the corresponding real preset. Keep `base` intact when editing by hand or asking an AI to propose changes. You can remove rows you want to leave outside the preview. Each retained address and scene must be unique. The 512 KiB limit applies to one YAML document. Rigzen checks names, firmware where supplied, effect layout, model, unit, scene assignment, supported selectors and ranges.

| Result | Interpretation | Local edit behavior |
| --- | --- | --- |
| `unchanged` | Base, observed and desired values match at native precision. | Counted and left alone. |
| `change` | Observed matches base and the target differs. | Eligible for a local edit. |
| `preserve_manual` | Observed changed and the recipe did not request a change. | Keep the observed setting. |
| `already_applied` | Observed already matches a changed target. | Leave it alone. |
| `conflict` | Observed and desired both differ from the base and from each other. | Stop. The CLI prints the plan and exits unsuccessfully. |

Resolve conflicts by inspecting the latest source and drafting a new recipe with the intended changes. A name alone cannot establish device or slot identity. The baseline is supplied by the author. The plan checks only listed controls. Use `diff` for broader comparisons and `links` to check for shared programs before considering any downstream import.

## Stage and recover local files

Use 0.2.0-dev.5 or later development builds. Start in a private folder with a [profile](profiles.md) or use the same loose file flags throughout, such as `--qc current.pb --h90 original.pgm90`. A full draft requires supported controls on each included device. To limit it to one device, choose a QC block or scene, or an H90 side.

```sh
rigzen recipe --profile stage.json --out tone.yaml
```

Edit the desired `value` fields, then run the preview.

```sh
rigzen plan tone.yaml --profile stage.json
```

Review every difference, the capture warnings and `staging.files`. Each entry identifies the source, number of requested changes and SHA-256 of the original and proposed bytes. Only devices with pending changes get files. A non-null `staging.blocked` explains why Rigzen cannot stage this plan. A conflict or an unsupported edit on either device blocks the entire set.

Save the complete `plan_id` separately and substitute it for `REVIEWED_ID` below. It pins the exact review record including input hashes, parsed recipe and candidate hashes. Anyone with the inputs can compute a new ID. Use the one you reviewed. Replan after upgrading Rigzen.

```sh
rigzen stage tone.yaml --profile stage.json --plan-id REVIEWED_ID --out trial
rigzen verify-stage trial --plan-id REVIEWED_ID
```

The CLI reopens the inputs and recomputes the plan before creating a new folder. The MCP server can preview the plan from its startup snapshot. Only the CLI can create files.

| Changed device | Backup | Candidate | Source |
| --- | --- | --- | --- |
| QC | `original.pb` | `candidate.pb` | First working grid or loose binary preset. A working grid can contain unsaved edits. |
| H90 | `original.pgm90` | `candidate.pgm90` | Selected saved program or loose native export. Working SysEx cannot supply a backup. |

QC edits change only the addressed float bytes. A scene edit targets one of eight values. A static edit requires a single value or eight matching copies. Rigzen decodes the result and compares the full supported projection. The [H90 renderer](h90.md) checks the native layout and verifies the edit can be reversed. For the active program, an observed edit marker, differing labels or a mismatched or incomplete working control comparison blocks staging H90 changes. A different selected program uses its own saved file. A matching comparison only covers known controls.

Rigzen reads back all backups before writing any candidates and writes `review.json` last. Keep it unmodified. Use `rigzen diff qc trial/original.pb trial/candidate.pb` or `rigzen diff h90 trial/original.pgm90 trial/candidate.pgm90` to inspect the result. The copies retain native identities. Local staging can include protected sources and does not authorize overwriting them. Importing a file could affect shared programs.

To retrieve the original bytes even if a candidate was deleted or damaged, run the following command.

```sh
rigzen recover trial --plan-id REVIEWED_ID --out recovered
```

Recovery verifies the review and every backup before creating the new folder. It copies only the originals, checks their contents and writes `recovery.json` with the hashes. Use a fresh output name outside captures and previous results for each attempt. An I/O failure may leave an incomplete folder. Keep the original captures and manufacturer backups. These commands never contact a device or establish what is saved on it.

## Create a derived H90 file

Start from a supported [native layout](h90.md). Choose a file in a private folder. The following example selects side A. Omit `--block A` to include both sides.

```sh
rigzen recipe --h90 original.pgm90 --block A --out effect.yaml
```

Edit one or more `value` fields. Addresses include the side, for example `A.mmix` for Room mix or `B.dcay` for Spring decay in a Rotary + Spring pair. The `raw` unit means the native scale. Preserve the layout and key even when two effects share a control name.

```sh
rigzen plan effect.yaml --h90 original.pgm90
rigzen render effect.yaml --h90 original.pgm90 --plan-id REVIEWED_ID --out candidate.pgm90
rigzen diff h90 original.pgm90 candidate.pgm90
rigzen plan effect.yaml --h90 candidate.pgm90
```

Review the printed differences before replacing `REVIEWED_ID` with the complete `plan_id`. The ID binds the parsed recipe, input digests and computed plan. Replan with only the H90 source if the original preview included other inputs. The ID guards against stale files and accidental changes. Anyone with the files can compute it.

The renderer requires a standalone H90 recipe, a matching plan, at least one pending edit and a new output path. It checks the native layout, decodes the result and verifies the file on disk. Reject a candidate with any unexpected differences. The final plan should show the edited controls as `already_applied`.

Derived files retain the original program identity and assignments. Importing one could affect other presets that reference the program. No editor import, device save or sound quality is implied by this workflow.
