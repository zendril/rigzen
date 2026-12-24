# Rebuild a rig from a source file

Development builds from `0.2.0-dev.14` can reconstruct a QC grid, a saved H90 program or a paired rig offline. A collection needs its index, its declared definitions and a compatible Rigzen executable for this step. **The outputs are local test files.** They have no verified device identity, installation procedure or save and recall result. Keep your native backups.

A [schema 1 recipe](recipes.md) describes selected changes against a baseline. A [QC patch](recipes.md#read-only-qc-patch) or [H90 patch](h90.md#saved-routing-and-assignments) describes observations and gaps. A source carries the settings needed to generate the supported native structures from scratch. These are separate formats.

To check an existing source or a collection without any original exports, start with the [firmware review and installation rehearsal](install.md). This includes a separate path for checking destination inventories from verified archives. The files from `source build` remain inspection outputs.

## Create and iterate on a QC tone

For a new sound, start with `rigzen.tone` version 1. One small YAML or JSON file holds the intent. The AI interprets the musical request. Rigzen discovers capabilities, validates the definition, computes the changes and checks their results. No original preset, H90, hardware address or recorded session belongs in the file.

### Write the first definition

For example, ask for “a warm clean amp, a little short plate reverb and a final level control.” Use the development executable.

```sh
rigzen tone models
rigzen tone models 1139
rigzen tone example --out sound.yaml
rigzen tone check sound.yaml
rigzen tone preview sound.yaml
rigzen tone apply sound.yaml --simulate --session rehearsal
```

`tone example` writes a complete synthetic starting sound to a new file. A smaller definition is also valid.

```yaml
format: rigzen.tone
version: 1
name: Warm Clean
blocks:
  R1C2: {id: 1139, controls: {GAIN: 3.2, TREBLE: 5.2, "OUTPUT (dB)": -9}}
  R1C3: {id: 12033}
  R1C5: {id: 8012, controls: {"MIX (%)": 12, "DECAY (%)": 28}}
  R1C7: {id: 16005, controls: {"LEVEL (dB)": -2}}
```

- Use `tone models ID` for exact control keys, units, valid domains and shared or scene permissions. The optional `model` string must agree with the ID. The model list reflects Rigzen support. Available licenses and DSP headroom still depend on the target.
- Use [catalog drafts](qc-catalog.md#create-a-catalog-draft) to compose with additional QC models offline. Supply the same `--catalog FILE` to discovery, validation and simulation. To try a supported serial definition on the QC, use a [connected catalog session](qc-catalog.md#edit-a-connected-catalog-tone) with measured model evidence and any required file inventory.
- Supply `--capture FOLDER` to `tone models`, `tone check` or `tone mcp` for declarations from a previously verified target archive. With a catalog, validation checks every required block, lane and routing model for compatible declarations. The result includes plugin dependencies. Declared defaults are advisory. Omitted values inherit the observed insertions on a real QC, except for explicit control dependencies. A simulation uses synthetic defaults and cannot certify real settings or audio.
- Place blocks left to right on row 1, columns 1–8. Adding row 3 continues the serial path there. Use `lanes` with `R1.input` and `R1.output` or `R3.output` for supported lane controls. For two branches, add a [parallel section](#mix-two-parallel-paths). External MIDI stays outside this format.
- A number or boolean applies to a shared setting. A map such as `{"LEVEL (dB)": {A: -2, B: 1}}` assigns scenes. Unspecified scenes inherit the original insertion value. Use `bypass` at block level and check the model's scene permission. Optional `latch` binds an available primary footswitch during construction. Top-level `scenes: {A: Clean, B: Lift}` sets labels. The default and final active scene is A.
- `tone check sound.yaml --yaml` also renders JSON as standalone YAML. Validation rejects unknown fields, duplicate keys, values outside the declared ranges, unsupported scopes and hidden native payloads.

### Set delay time or chorus rate

Use `tone models 6012` or `tone models 7024` for exact units. A control with `requires` needs a specific shared switch value. Setting a free-running time or rate includes that value in the normalized YAML. You can also write the switch explicitly.

```yaml
format: rigzen.tone
version: 1
name: Timing
blocks:
  R1C2: {id: 7024, controls: {"RATE (%)": 20}}
  R1C4: {id: 6012, controls: {"DELAY TIME L (ms)": 310, "DELAY TIME R (ms)": 470}}
```

The chorus uses `SYNC: false`. Delay uses `SYNC L: false` and `SYNC R: false` independently. A contradicting switch or scene assignment is rejected. To return to synchronization, remove the corresponding time or rate override and set its switch to `true`. Rigzen preserves the stored note subdivision. If the user has manually enabled sync, a new time request stops for review. The tone workflow and ordering have been checked offline.

### Mix two parallel paths

Add `parallel` at the top level. The split and merge are inclusive column numbers with `2 <= split < merge <= 8`. Within that span, row 3 is branch A and row 4 is branch B. Row 1 and any row 3 blocks before the split feed both branches. Row 3 blocks after the merge process their combined output. Row 4 must stay within the span. Each branch needs an active block in every scene.

```yaml
format: rigzen.tone
version: 1
name: Paths
parallel: {split: 2, merge: 6}
blocks:
  R3C2: {id: 1183}
  R4C2: {id: 1139}
lanes:
  R3.mixer: {"LEVEL A (dB)": -2, "LEVEL B (dB)": -3}
```

Use `tone models 11000` for the mixer's level, pan and scene permissions. `tone check` lists the common input, both branches and the common output. To lower B alone, change `LEVEL B (dB)` or use `tone_adjust` with `{"at":"R3.mixer","control":"LEVEL B (dB)","value":-6}`. The split and merge stay fixed throughout the session. Placement requires the centered normal splitter and matching target declarations. This authoring path has been checked offline. Real headroom and audible balance still depend on the device.

### Set cabinet microphone levels

Use `rigzen tone models ID` to find a cabinet's `working_level` keys. On the full-size QC with CorOS 4.1.0, both shared levels can use −6 through 0 dB on the same working grid for the models below. The target declarations must match before a change. The original native fields remain protected outside this tone path.

| Cabinet ID | Evidence | Approval for later dB revisions |
| --- | --- | --- |
| 12025 | Both native readbacks and one observed panel value per channel | Existing session |
| 12036, 12081, 32078 | Both native readbacks and the same declared scale. Display conversion checked offline | Fresh `preview_id` when a level changes, including reversal |
| 12033, 12079 | Conversion checked offline only | Simulation only |

Check `working_level.requires_exact_preview` for CLI revisions. If true, pass the latest `tone preview --device` result's `preview_id` to `tone apply` with `--approve`. The assistant already uses one preview per revision. An unchanged level needs no separate approval.

```yaml
format: rigzen.tone
version: 1
name: Paper Lantern
blocks:
  R1C2: {id: 1139, controls: {GAIN: 3.2}}
  R1C4:
    id: 12025
    controls: {"LEVEL [2] (dB)": -4, "LEVEL [10] (dB)": -2}
```

For a darker blend when mic 2 is brighter, lower just `LEVEL [10] (dB)` in the definition. Use [the same session](#work-on-one-authorized-qc-grid) for preview and apply, or propose it with `tone_adjust`. Repeating the applied definition produces zero requests. Removing a level override restores the original insertion float. Re-entering its display value rounded to hundredths preserves that float. Manual changes use the same conflict checks as other controls.

For 12025 on Windows, the player confirmed −3 dB on mic 1 and −6 dB on mic 2. Independent readback verified the two working changes, then the exact original grid and setlist after reversal. `working_level.observed_display_db` holds that channel's observed point or null. No full display range, save, scene assignment, expression assignment or selector change has been verified on hardware through this workflow.

For simulations, the `offline` entry describes the wider conversion range of −40 to +6 dB on matching declarations. A field with only `offline` has no working permission. The minimum display behavior and rounding away from the observed settings remain unverified. Use `tone check sound.yaml --capture FOLDER` to compare archived declarations. A definition outside the working scope fails before device access.

#### Select a factory microphone

Use a private, trusted `--mic-map FILE` with `tone models ID`, `tone check`, `tone preview`, `tone apply`, `tone save` or `tone mcp`. Keep the same menu available for revisions, including reversals. The assistant cannot choose this file. The following keys are synthetic examples of the format.

```yaml
format: rigzen.mics
version: 1
firmware: "4.1.0"
cabinets:
  - id: 12079
    model: John Mayer Smooth Operator Cab (M)
    selectors:
      "IR SELECTOR [1]":
        - {label: Blue, key: Example_One_Blue}
        - {label: Green, key: Example_One_Green}
```

Supply verified factory keys for that exact cabinet and channel. For stereo model 32078, use its own model name and menus. A mono entry with a similar name supplies no choices for the stereo model. Stereo uses BALANCE where mono uses PAN. Each menu must describe one speaker group and include the channel's catalog default, the working key and the desired key. Rigzen checks the firmware, model, declarations and observed insertion defaults. A matching group and default cannot prove that every entry is a real factory choice. The operator is responsible for the menu. Inspect `selector.scope` and `selector.choices` under the model's controls. Only `shared` permits a change.

In the block's `controls`, use `"IR SELECTOR [1]": {label: Green}` or `{key: Example_One_Green}`. The second channel is `"IR SELECTOR [9]"` and needs its own menu. Normalized YAML keeps the resolved key. Duplicate labels require an exact key. For MCP, `tone_adjust` accepts `{"at":"R1C3","control":"IR SELECTOR [1]","value":{"label":"Green"}}`.

The initial session approval covers the starting definition. For a later **change of microphone**, use the fresh `preview_id` from `tone preview --device` as `--approve` when applying. A matching key needs no write. Removing a previously applied override restores the original insertion key. With MCP, supply the menu at launch and use the single-use preview as usual.

For connected **catalog** tones, [verify the cabinet menu](qc-catalog.md#verify-a-cabinet-menu) on the target QC. Both channels on cabinets 12079 and 12081 passed isolated tests on CorOS 4.1.0. The separate standalone workflow above has offline evidence only. Mixed speaker groups, borrowing another model’s menu, scene or expression assignments, asset loading, paths and ordinals remain unsupported. `{custom_ir: ExampleAsset}` records a dependency and blocks application. See `microphone_dependencies` for unresolved choices. Leave the selector out of a new definition to keep its insertion default.

### Make conversational changes

To revise one or more controls offline, use `tone adjust`. It prints the checked definition and YAML. Use `--yaml` to print just the next definition. The source file and any session stay unchanged. For scene controls, specify `--scene` and the letter. An [H90 definition](h90.md#use-the-h90-assistant) uses an effect side in place of a grid location.

```sh
rigzen tone adjust sound.yaml --at R1C2 --control GAIN --value 4.1 --yaml
```

For one request spanning several controls, send `--changes` with an inline YAML or JSON list. Each entry uses `at`, `control`, `value` and optionally `scene`. Give the same list as `changes` to `tone_adjust` to get **one preview** against the accepted sound. Each new call starts from the accepted definition and replaces the pending preview.

```sh
rigzen tone adjust sound.yaml --changes '[{"at":"R1C2","control":"GAIN","value":4.1},{"at":"R1C2","control":"TREBLE","value":4.5}]' --yaml
```

Changes to distinct scenes of a control can coexist. Repeating a target or mixing shared and scene values for the same control is an error. Rigzen validates the final definition together, so a mode switch and its dependent value can change in either input order. Only settings that differ from the working grid require writes.

To remove an explicit override, use `--inherit` in place of `--value`. In a list or an assistant request, use `"value":{"inherit":true}`. The resulting QC definition omits that value. The planner uses the block's original insertion readback. A scene reset leaves all other scenes intact and must retain the assignment. A switch required by another override cannot be removed alone.

Keep editing the **same file**. Try these requests one at a time with the generated example.

| Request | Edit | Expected working change |
| --- | --- | --- |
| “Give the amp a little more drive.” | `R1C2` GAIN from 3.2 to 4.1 | One control |
| “Soften the top end.” | `R1C2` TREBLE from 5.2 to 4.5 | One control |
| “Bring up the plate.” | `R1C5` MIX (%) from 12 to 18 | One control |

Run the following pair after each edit. The preview is optional. Applying always recomputes the difference.

```sh
rigzen tone preview sound.yaml --session rehearsal
rigzen tone apply sound.yaml --simulate --session rehearsal
```

These control-only revisions leave the block list and preset selection unchanged. Reapply the unchanged file for zero writes. `rigzen tone save sound.yaml --simulate --session rehearsal` explicitly simulates one save and recall and closes the rehearsal. `rigzen tone status --session rehearsal` inspects the last checkpoint offline.

#### Rehearse a manual adjustment

In a regular QC simulation, model the player turning one existing knob between revisions. For the example above, run the following after the first simulated apply.

```sh
rigzen tone simulate-turn --session rehearsal --at R1C2 --control GAIN --value 4.1
```

The equivalent in the default offline assistant is `tone_simulate_turn` with `{"at":"R1C2","control":"GAIN","value":4.1}`. This invalidates a pending preview. Each actual turn updates the simulated working settings while the accepted definition stays fixed. A scene value requires an existing scene assignment. The simulation accepts only adjustments it can represent exactly in a revision.

Try changing treble in the accepted definition. The new gain should survive. Requesting a different gain should report a conflict. To accept the player's values, preview and apply the [proposed YAML](#keep-the-players-manual-adjustments) with zero setting requests. The turn tool is unavailable in catalog drafts and attached sessions.

### Add an effect in place

Add an entry to `blocks` in the **same definition**. For example, if the final cell on row 1 is empty, use `R1C8: {id: 16005, controls: {"LEVEL (dB)": -3}}`. Keep the current route, existing model positions and latch bindings. You can also adjust existing controls in this revision. Preview and apply with the same simulation commands or send the full revision to `tone_preview`.

Only the newly occupied cells get insert requests. Existing controls are checked for conflicts first. Rigzen reads the actual defaults of each new block, checks every other cell and then calculates the settings to change. Removing an override still restores the value originally observed for that block. A repeat needs zero writes. Moving, replacing or deleting blocks, changing the route or binding new footswitches is unsupported during revisions.

On a live QC, review the insertion separately. The preview lists added cells in `grid`, the complete request in `requested`, and known changes to existing controls in `existing_changes`. Its request count covers insertions only. The final settings count depends on readback. A manual change after review invalidates approval. This path has been exercised offline with synthetic readbacks.

```text
rigzen tone preview sound.yaml --session SESSION --device
rigzen tone apply sound.yaml --session SESSION --device --muted --approve PREVIEW_ID
```

Use the normal session ID again for subsequent settings except [factory microphone changes](#select-a-factory-microphone) and [levels requiring an exact preview](#set-cabinet-microphone-levels). If insertion or verification is interrupted, preserve the device and journal and inspect `tone status`. Never repeat a possible delivery.

### Use a tone assistant

Launch `rigzen tone mcp` over stdio with no arguments for a fresh in-memory rehearsal. Keep the accepted YAML in your private version-controlled collection. No tool chooses a path or writes that file for you.

| Tool | Arguments and result |
| --- | --- |
| `tone_models` | `{}` lists models and an example. `{"id":1139}` discovers one model. |
| `tone_check` | `definition` is inline YAML or JSON text. Returns normalized YAML. |
| `tone_preview` | Supply `definition` to review the requested sound or a complete revision. |
| `tone_adjust` | Try `{"at":"R1C2","control":"GAIN","value":4.1}`. Optional `scene` is a letter A–H. For a group, supply `changes` instead. Returns the revised YAML and one preview. |
| `tone_apply` | Supply the latest `preview_id`. A preview is consumed on the first attempt. |
| `tone_status` | `{}` returns the current definition and YAML. |
| `tone_resolve` | Supply the applied `definition_id` to [keep a complete QC sound](#keep-an-accepted-qc-sound). Returns independent YAML when possible, or the fields and dependencies that still need the protected session or target inventory. |
| `tone_rehearse` | Supply the complete YAML as `definition` to rebuild it on a fresh simulated QC and check for zero changes on repeat. Optional inputs are a synthetic `receiver` label, a `coros` profile and inline `defaults` from a separate placement. |
| `tone_save` | Simulation only. Supply the current `definition_id` to simulate save and recall. |

The default assistant also offers [H90 discovery and authoring](h90.md#use-the-h90-assistant) through `h90_models`, `h90_check` and `h90_adjust`. Hardware authorization applies to one device and session.

### Work on one authorized QC grid

This section covers registered tones. For `--catalog` definitions, follow the [two vacant positions workflow](qc-catalog.md#edit-a-connected-catalog-tone), including its separate save and return approvals.

**Experimental Windows path for a full-size QC on CorOS 4.1.0. This complete workflow has only been tested offline.** Obtain permission before any device read or change. Close vendor editors and other clients. Start on a clean, named preset on its default scene with empty MIDI tables so it can serve as the verified alternate for recall. Mute monitoring for changes. Keep the selection fixed and avoid touching other controls during each operation.

The operator supplies a new private journal directory outside Git and an authorized zero-based blank position in the current setlist. The following commands use placeholders. No tone document can choose a destination. The first command performs two read-only checks. Review the selection, plugin requirements, exact definition and `qc_only_recall_available` before permitting the initial apply.

```text
rigzen tone preview sound.yaml --session SESSION --device --position POSITION
rigzen tone apply sound.yaml --session SESSION --device --muted --approve START_ID
```

Initial apply selects the verified blank once, routes it, inserts the specified models, reads their actual defaults and applies the overrides. The sound remains unnamed and unsaved on Scene A. Use `tone status --session SESSION` offline for insertion defaults and the last verified settings. While playing between revisions, return to A and mute again before the next change.

For subsequent knob adjustments, repeat the same apply command with the revised file and the same session authorization. No position or manual export is needed. `tone preview sound.yaml --session SESSION` uses the last verified state. Add `--device` for a fresh working preview. Apply always takes a fresh reading.

Alternatively, an operator can launch a **temporary** assistant for one hour on this active grid. Keep this invocation out of persistent client configuration. Only grant this access to a trusted client. The startup check is offline. The preview and adjustment tools read the QC and `tone_apply` can change its unsaved settings. The default scope is settings only. They cannot switch presets, choose files, save, discard or access the H90. Close the server to end its access sooner.

```text
rigzen tone mcp --session SESSION --device --muted --approve START_ID
```

To authorize [additions to empty cells](#add-an-effect-in-place) for this session, the operator can explicitly append `--allow-inserts` at launch. Keep monitoring muted for placement because new blocks can briefly pass factory levels. Confirm `permits_insertions` via `tone_status`. The assistant cannot enable this permission through a tool argument. The same preview and single-use apply tools cover the complete revision.

Rigzen compares previous intent, current readback and the new definition. If someone moves a different supported knob, that value is preserved and listed in `pending_manual_changes`. Adopt it by putting the observed value in the YAML and applying the revision. A competing change to the same knob blocks the entire request. A changed grid between MCP preview and apply requires a fresh preview. Unsupported assignment changes, unexplained drift and changes to existing model positions stop the edit. Rigzen never falls back to a full rebuild.

#### Keep the player's manual adjustments

After the next verified session update, `tone status --session SESSION` and the attached assistant's `tone_status` show `pending_manual_changes`. If all the observed values can be preserved together, `manual_revision.yaml` offers a complete revision of the accepted definition. Rigzen rechecks it against the last verified grid and requires zero setting requests. This includes exact scene precision, supported lane controls and microphone choices in the bound menu. An incompatible mode or control blocks the whole proposal. The accepted definition and the private files stay unchanged.

Review the proposal with the player. Preview the proposed YAML against the **current** grid and confirm that it still has zero requests and no conflicts before applying it to record acceptance. If a proposal that covered all pending manual changes would now require a write, Rigzen stops even with session approval. Review the latest state using the last accepted definition before trying again. Retain the newly accepted definition in the private library. Save is a separate decision.

### Save only the accepted result

Keep the reviewed YAML in your private repository. The first command below is an offline review. The second requires **separate approval** of its `save_id`. The editing ID cannot authorize a save.

```text
rigzen tone save sound.yaml --session SESSION
rigzen tone save sound.yaml --session SESSION --device --muted --approve SAVE_ID
rigzen tone status --session SESSION
```

The exact applied definition must match with no pending manual changes. Rigzen rechecks the grid and vacancy, creates the preset once, checks the directory, switches to the original clean alternate and recalls the new sound. It verifies the recalled name and settings and the other directory records. A complete round trip closes the session. This checks persistence across recall. Independent extraction of the saved file and a listening judgment remain separate.

If delivery is uncertain, stop. Preserve the QC state, definition and private journal. Use `tone status` offline to check completed evidence. An incomplete last revision or recall returns a failure and, where available, a historical `last_verified` definition. The current grid and save outcome remain unknown. Never resend a possible save or infer success from a partially written journal. There is no automatic rollback.

## Keep a sound in a private library

Use `rigzen sound` to draft, revise and keep a QC sound or H90 program
with an assistant. One process holds one conversation. The library holds
one independent definition per sound. **The default session stays
offline.** To work on an already selected sound, [attach its existing
session](#edit-a-library-sound-on-one-device). Library recall always
checks the local file. A physical H90 audition can require persistent creation first.
Arrange that separately with explicit approval.

Choose an existing, dedicated folder under your control in a private
repository. For example, from that repository run one of these commands.

```sh
rigzen sound --library sounds --mcp --allow-library-write
rigzen sound --library sounds --allow-library-write
```

The first starts an MCP server on standard input and output. The second
accepts one JSON request per line. The MCP tool name is the CLI `op` and
the tool arguments are `args`. Omit `--allow-library-write` for read-only
library access. The assistant can still simulate edits and return YAML.
The MCP server omits `sound_save` in that mode. Grants expire after one
hour by default. Set `--ttl-seconds` between 1 and 86400 at startup.

### Try a conversation

Ask the assistant to find a clean amp and plate, add a little drive and
show what changed. These requests use the same [starting sound](#write-the-first-definition).
Send them in order, replacing each placeholder with the indicated ID from
the preceding reply. Keep the same process running.

```jsonl
{"op":"sound_discover","args":{"device":"qc","model":1139}}
{"op":"sound_create","args":{"key":"warm-clean","definition":"format: rigzen.tone\nversion: 1\nname: Warm Clean\nblocks:\n  R1C2: {id: 1139, controls: {GAIN: 3.2, TREBLE: 5.2, \"OUTPUT (dB)\": -9}}\n  R1C3: {id: 12033}\n  R1C5: {id: 8012, controls: {\"MIX (%)\": 12, \"DECAY (%)\": 28}}\n  R1C7: {id: 16005, controls: {\"LEVEL (dB)\": -2}}"}}
{"op":"sound_preview","args":{}}
{"op":"sound_audition","args":{"preview_id":"FIRST_PREVIEW_ID"}}
{"op":"sound_adjust","args":{"changes":[{"at":"R1C2","control":"GAIN","value":4.1}]}}
{"op":"sound_preview","args":{}}
{"op":"sound_audition","args":{"preview_id":"SECOND_PREVIEW_ID"}}
{"op":"sound_accept","args":{"audition_id":"AUDITION_ID"}}
```

Check the complete settings when starting from a compact draft. The QC
simulator supplies synthetic insertion defaults. Later edits use that
complete grid. The second preview above changes only gain. Repeat the
preview and audition without another edit for zero simulated changes.
Use the latest `audition_id` when accepting. Acceptance returns YAML and
leaves the folder unchanged.

Ask the player before keeping the revision. Review the destination,
semantic changes and hashes, then use the exact `save_preview_id` once.

```jsonl
{"op":"sound_save_preview","args":{}}
{"op":"sound_save","args":{"save_preview_id":"SAVE_PREVIEW_ID"}}
{"op":"sound_recall","args":{}}
{"op":"sound_close","args":{}}
```

The local readback checks the bytes and rebuilt settings.
`library_recall_verified` describes the file alone. Keep
`sounds/warm-clean.yaml` under private version control. Rigzen leaves
Git history to you. Exit, restart with the same folder, then continue.

```jsonl
{"op":"sound_open","args":{"key":"warm-clean"}}
{"op":"sound_dependencies","args":{}}
{"op":"sound_adjust","args":{"changes":[{"at":"R1C5","control":"MIX (%)","value":18}]}}
{"op":"sound_preview","args":{}}
```

For H90, ask `sound_discover` with `{"device":"h90","algorithm":"Room"}`.
Pass its `program_yaml` as the definition under a fresh key. Try
`{"changes":[{"at":"A","control":"Mix","value":22}]}` with `sound_adjust`.
The same preview, audition, acceptance and library decisions apply.
Use `--allow-routing` at startup to permit H90 `layout` edits to
`routing` (`series` or `parallel`). QC adjustments support registered
controls at grid and lane addresses, supported bypasses and optional
scene letters. Neither session can insert or swap blocks after creation.

### Handle conflicts and interruptions

- Inspect `sound_status` for permissions, expiry, phase and pending edits.
  To try a hand adjustment after audition, send `sound_simulate_turn`
  with `{"at":"R1C2","control":"BASS","value":6.25}`. A revision to
  another control preserves it. A different requested bass setting
  blocks audition. Review the previous, working and requested values.
  Match the working value to keep it or return the draft to the previous
  value to leave the choice pending.
- Use `sound_refresh` with `{}` to inspect the simulated state. After
  review, `{"adopt_manual":true}` includes compatible pending adjustments
  in the draft. Preview and audition again before acceptance. Adjusting,
  refreshing or closing invalidates earlier decisions.
- A changed library file stops the session before replacement. Preserve
  any wanted edits before closing and reopening. For
  `verification_incomplete`, refresh to check whether the exact reviewed
  bytes reached disk. Rigzen never retries an uncertain save. If the
  original is intact, refresh the interrupted session and review again.
  After expiry or a crash, reopen the key in a new process and check the
  file before trying another save.
- Use lowercase ASCII letters, digits, hyphens and underscores in keys.
  Start with a letter or digit and use at most 80 characters. Paths,
  reserved names, links and ambiguous extensions are rejected. New files
  use `.yaml`. Existing `.yaml` and `.json` retain their format. An
  unchanged independent file retains its exact bytes. Changed files are
  rendered from validated settings and can lose comments and formatting.
- Use a local filesystem that supports hard links and atomic rename.
  Rigzen writers reserve `.rigzen-<key>.pending` and recheck the original
  before publication. Avoid simultaneous edits in other programs during
  a save. After a crash, inspect any remaining staging file privately
  and confirm all writers have stopped before moving it aside. Keep
  staging files and session output out of Git.

Supported drafts must resolve without a live session, pinned library
examples or missing assets. For an existing connected sound, resolve
the [QC grid](#keep-an-accepted-qc-sound) or
[H90 program](h90.md#keep-an-independent-h90-program) separately first.
Use the device workflows for initial placement, device save and recall.

### Edit a library sound on one device

On Windows, attach a single existing key to a single verified working
session. Keep monitoring isolated, close other editors and leave the
selection unchanged. Use a complete independent QC or H90 definition,
such as the result of [QC resolution](#keep-an-accepted-qc-sound) or
[H90 acceptance](h90-native.md#refine-a-recalled-sound). A compact QC
draft with simulated defaults cannot stand in for an observed grid.

For the QC, first [apply the initial tone](#work-on-one-authorized-qc-grid)
and verify it, or [adopt a supported clean preset](qc-adoption.md). Return to scene A. Supply that journal and its exact
`start_id`. A [reopened catalog session](qc-reopen.md) uses its own
`start_id`. For a catalog session include the original `--catalog`,
`--qc-library` if applicable, each `--evidence` directory and the
[monitoring declarations](qc-catalog.md#edit-a-connected-catalog-tone)
that hold for this rig.

```sh
rigzen sound --library sounds --live-key warm-clean --device --muted --allow-edits --qc-session SESSION --approve START_ID
```

For the H90, use a [verified outward selection](h90-native.md#refine-a-recalled-sound),
the pinned draft that was recalled and its native reference library.
Supply any earlier journal entries as repeated `--history` arguments
in order. Use a new private directory for this session's numbered
observations and edits.

```sh
rigzen sound --library sounds --live-key room --device --muted --allow-edits --h90-source ORIGINAL.yaml --h90-library EXAMPLES --h90-selection SELECTION --out NEW_JOURNAL
```

Add `--mcp` for the same tools over stdio. The default one-hour grant can
be shortened with `--ttl-seconds`. Startup checks local evidence only.
The paths and device cannot be changed by tool arguments. The examples
leave the library read-only. Add `--allow-library-write` at startup if
you want the separate [file publication](#try-a-conversation) step.

For an independent H90 file, `sound_open` lists the editable controls
by side under `editable_controls`. A live edit also needs a matching
control on this particular selection. The editor rebuilds the full program
and checks its protected fields before proposing a working change.
A control that only has a working position can require the device-specific
editor and its original pinned library.

Open the authorized key and ask for a change. For the H90 example, open
`room` and use `{"at":"A","control":"Mix","value":22}` if the selected
program supports that control. Omit `sound_adjust` to preview the file
as it stands. Read each response before the next request.

```jsonl
{"op":"sound_open","args":{"key":"warm-clean"}}
{"op":"sound_adjust","args":{"changes":[{"at":"R1C2","control":"GAIN","value":4.1}]}}
{"op":"sound_live_preview","args":{}}
{"op":"sound_live_apply","args":{"preview_id":"OUTER_PREVIEW_ID"}}
{"op":"sound_live_accept","args":{"audition_id":"AUDITION_ID"}}
```

1. `sound_live_preview` reads the device. Check the exact changes,
   preserved manual settings and planned writes. The complete definition
   must be reproducible through the existing editor's supported controls.
   Changing the name, routing, models, hardware destination or controller
   assignments is outside this grant. An H90 preview journals a fresh
   observation of the selected program and all 99 saved programs.
2. Only after approval, pass the **outer** `preview_id` once to
   `sound_live_apply`. It rechecks the file, session and device, then
   verifies the working result. An unchanged repeat sends zero settings
   writes. Repeat adjustment, preview and apply to refine the same sound.
   On a delivery error, preserve the journal and working state. Stop
   and inspect both before any further action. Never resend the request.
3. A conflicting hand adjustment blocks delivery. Unrelated supported
   changes stay in place. For pending manual settings, use `sound_adjust`
   to match the observed values or restore the controls by hand. Preview
   again and check for zero writes before accepting. H90 manual protection
   remains active even when the library definition matches.
4. After reviewing the audition, use the latest `audition_id` with
   `sound_live_accept`. The QC replays the verified working journal. The
   H90 takes another full read and requires unchanged state since
   `program_review`. The returned independent YAML is checked against the
   draft. No file has been published yet.

Use `sound_save_preview` and `sound_save` separately to publish to the
private library. A hardware save and recall require the existing
[QC](#work-on-one-authorized-qc-grid) or [H90](h90-live-save.md) review.
Keep the device journal for those operations. For H90 history include
every numbered entry, including preview and acceptance observations.
No library operation plays audio or establishes a listening result.

On Windows with an H90 on 1.13.3.91, an independent Band Delay sound
opened at Mod Depth 10. Changing it to 9 took one working edit. A repeat
took none. A new session reopened the original file with the complete
history and restored the starting knob position in one edit. The next
repeat took none. Readback matched after each acceptance. The starting
program and its working snapshot matched after return, and all 99 saved
programs stayed byte-identical. The test made no program or library save.

On a QC running CorOS 4.1.0, the [adopted Gain trial](qc-adoption.md#connected-variation)
verified an unchanged opening, one working edit, acceptance and a
zero-request repeat. The separately approved variation passed recall.

## Keep an accepted QC sound

The small `rigzen.tone` file describes changes relative to an insertion
or an adopted preset. When the player accepts a revision, use the
`definition_id` from the last apply or status. Resolution reads the last
verified session state locally. It cannot see a knob moved after that
observation. Reconcile any manual changes first.

This PowerShell example uses a new folder in a private library and a
simulated QC. The simulation uses synthetic defaults.

```powershell
rigzen tone example --out draft.yaml
rigzen tone apply draft.yaml --simulate --session work
# Refine draft.yaml and repeat apply as needed.
$state = rigzen tone status --session work | ConvertFrom-Json
rigzen tone resolve --session work --definition-id $state.definition_id --out accepted.yaml
rigzen tone rehearse accepted.yaml --receiver replacement
```

For a catalog session or [adopted visit](qc-adoption.md), supply the same
`--catalog`, `--library` and repeated `--evidence` inputs used for status,
as applicable. A verified adoption can be resolved before the first edit.
An interrupted journal, an unapplied definition or unresolved manual
changes stop acceptance. The session stays available for editing under
its original permissions. Resolution never starts a save.

With MCP, call `tone_resolve` with `definition_id` after applying the
preview. When `reconstruction.status` is `portable`, keep the returned
`yaml` as the versioned definition. Pass that text as `definition` to
`tone_rehearse`, even in a new offline assistant. These tools accept no
file paths. The CLI returns the same YAML in JSON when `--out` is omitted.
With `--out`, it creates a new file outside the session only for a complete
result. Existing files are never overwritten.

### What survives

The complete file uses the existing [rig source format](#author-a-complete-rig-in-yaml).
It retains explicit final settings, including inherited values, switches,
choices, scene tables, bypass, microphone selectors, row ports, splitters
and mixers. Rigzen recompiles the YAML and compares the complete
identity-free QC encoding. Catalog-only numeric controls can travel as
protected native values when the offline receiver can reconstruct them
exactly. An unverified layout still blocks device installation. Never
put the journal, captures, original catalog or personal sounds in this
public repository.

| Result | What to do |
| --- | --- |
| `portable` | Version the complete file privately. Review deployment blockers separately. |
| `requires_reference` | A catalog draft alone has no full working grid. Resolve from the verified editing session. |
| `requires_assets` | Match the named dependency in a fresh target inventory. Local capture or IR selectors are specific to one QC. |
| `requires_session` | Keep the protected session for the listed fields, including dynamic sidechain menus. |

### Rehearse a replacement

Each rehearsal creates an empty, isolated receiver. Its binding depends
on the simulation label, CorOS profile, revision and any placement
comparison. It cannot authorize a device operation. The receiver builds
the grid, creates a simulated record and recalls it. The next application
reads that record again and must report zero configuration operations and
zero creates. A different record at the position stops the operation.

Use `--defaults placement.yaml` or the MCP `defaults` text to compare
an independent placement against the accepted values. Review missing
models, protected differences and parameters with encoders in
`defaults_comparison`. Differences can include intentional edits. They
never replace accepted values. Without a placement, the comparison is
null. The optional `--coros` or MCP `coros` profile must match the
supported release. Firmware migration requires a separate review.

## Author a complete rig in YAML

The development build accepts one block-style `rigzen.rig` version 1 document wherever you supply a standalone source. Start with the generated example, one of your private sources or an assembled preset. Each command below uses new output names. The synthetic example teaches the format and has deliberately artificial defaults.

```sh
rigzen source yaml --example --out example.yaml
rigzen source check example.yaml
rigzen source compile example.yaml --out compiled.json
rigzen source diff example.yaml compiled.json
rigzen source install rehearse example.yaml
```

You can keep the YAML alone. Compilation derives the dependency manifest and validates the protected settings. Exporting YAML automatically recompiles the emitted text, checks the typed definitions and compares every generated native file. The compiler needs no template, capture ID or cached program. A complete definition can include settings for which Rigzen has no verified device writer. Check [creation coverage](install.md#check-creation-coverage) separately.

1. Edit a copy. A QC block lives under its grid address, for example `qc.blocks.R3C3`. Use the control names and units shown there. A single value is shared. An assigned value is a table of all eight scene letters. For example, change only `controls.BRIGHT.E` to `true` to turn that switch on in E. A `bypass` value of `true` means the block is off. Keep the assignment shape intact.
2. For an H90 algorithm, use the named controls under `h90.a.algorithm.controls` or the corresponding B or manual side. Keys include a stable native key in brackets. Only eligible existing assignments expose editable endpoints or a CC number. Normalized endpoints use 0 through 1. Preserve the other controller properties and targets.
3. In a paired file `on_load` owns the one active QC Program Change. Rigzen computes its number from `first_pc + slot - 1`, including zero. The optional `manual` entry pairs a different slot with a scene for hand selection. Changing that entry sends no MIDI. In a collection the index owns these relationships. Use [slot remapping](#move-a-logical-h90-slot) to revise every linked member together.
4. Keep `preserved_sha256` unchanged. It checks for accidental changes to structure and protected fields such as native-only controls, unsupported assignments and topology. It does not authenticate a file. You can change a name, QC scene labels, supported continuous controls and switch values, eligible performance settings and paired roles. Review `source diff` and `source install readiness` before considering device use.

Use a single UTF-8 document up to 2 MiB. Duplicate keys, aliases, anchors, merge keys, additional documents and unknown fields are rejected. Use plain `true` and `false` for switches. Quote names that look like numbers or booleans. Regenerating a changed member rewrites formatting and drops comments. Store notes separately. Keep private settings and typed asset references in your own repository.

### Make a variation

`source vary` accepts a short YAML document containing only the changes you want. It checks an existing source, applies the whole set in memory, rebuilds every affected device file and produces a new standalone YAML rig. The original can be a single device, a combined definition or a collection preset selected with `--preset`. A collection produces a separate rig. Other users of its programs stay untouched.

Start with `rigzen source yaml --example --out base.yaml`. Save this synthetic example as `changes.yaml`.

```yaml
format: rigzen.variation
version: 1
qc:
  name: Late set
  scenes:
    E: Lead
  blocks:
    R1C2:
      id: 46
      controls:
        GAIN: {E: 4.5}
      bypass: {A: false}
    R3C3:
      id: 1181
      controls:
        BRIGHT: {E: true}
h90:
  a:
    algorithm: Room
    controls:
      "Decay (s) [dcay]": 2.5
  performance:
    A.dcay.hot_switch: {normalized_end: 0.5}
manual_h90:
  a:
    algorithm: Room
    controls:
      "Mix (%) [mmix]": 22.0
```

```sh
rigzen source vary base.yaml changes.yaml --preview
rigzen source vary base.yaml changes.yaml --out late.yaml
rigzen source diff base.yaml late.yaml
rigzen source capabilities late.yaml --compact
```

The preview shows the diff, changed candidate hashes and any remaining installation blockers. To pin the input, set the optional top-level `base_sha256` to the preview's value or the `definition_sha256` from `source check`. A change to that input then invalidates the variation. The new YAML has no dependency on the variation or base file. No command above opens a device.

- Use the exact grid address, numeric `id` and control key from the base YAML. `qc.scenes` changes labels. A scene map changes only its listed letters. When the original value is shared, Rigzen copies it to all eight scenes first and requires a supported assignment encoder. A scalar can only change an existing shared value. A boolean bypass of `true` turns the block off.
- A block can request `latch: H` to add a primary latching footswitch. The same request can explicitly choose latching for an existing single primary assignment whose mode was omitted. This creates a new choice and establishes nothing about the old behavior. A conflict, label, assigned expression, general MIDI, existing mode or grouped switch blocks the change.
- The two H90 roles have separate `h90` and `manual_h90` sections. Each effect bank requires the registered `algorithm` name and the exact control keys from YAML. Use performance addresses and `variation_assignment_forms` from `source capabilities`. Each listed form requires the entire object. Endpoint values are normalized. Supported A Mix CC changes use 20 or 21. A supported mapping can have protected fields.
- Unknown fields, wrong models, duplicate keys, file references, aliases, unsupported changes and variations that generate identical device files fail without writing an output. Use a single UTF-8 document of at most 128 KiB. The variation editor also protects expression-assigned controls and unsupported scene changes.

In a read-only MCP source session call `inspect_rig` with `variation_yaml` set to the inline text for the same preview. Include `rig_yaml: true` for the resulting YAML instead. The source stays fixed at startup. No path or device operation is accepted in a variation.

For one algorithm control you can also [preview the working H90 value](h90.md#preview-one-working-parameter-offline) against an existing checked archive. This path can return a no-op or conflict without generating a new source file.

### Change QC row levels

Use `qc.lanes` to adjust a row input, output or existing mixer. Look under `qc.models` in the full `source capabilities` report. Copy the address, model number and exact control key from a position with `lane_variations`. The example below uses the synthetic rig. It changes the first input in Scene C, both mixer levels and the third output.

```yaml
format: rigzen.variation
version: 1
qc:
  lanes:
    R1.input:
      id: 28000
      controls: {"INPUT GAIN (dB)": {C: 2.0}}
    R3.mixer:
      id: 11000
      controls: {"LEVEL A (dB)": -3.0, "LEVEL B (dB)": -6.0}
    R3.output:
      id: 23000
      controls: {"VOLUME (dB)": -5.0}
```

A scalar requires `shared` in the allowed forms. A scene map requires `scenes`. When assigning a shared value to scenes, the other letters retain their previous value. An existing scene assignment requires a map. An occupied grid cell still uses `qc.blocks`.

The editor leaves ports, links and firmware declarations alone. It rejects unknown layouts, missing mixers, sidechain lanes, expression-bound controls, flags and selectors. Review the [placement rehearsal](install.md#rehearse-a-whole-placement) separately. A change in dB describes the setting. Its effect on the audible level depends on the signal path.

### Extract a single QC scene

Use a QC-only definition or a rig with just an on-load program. To create a separate sound for scene C, save this as `solo.change.yaml` and give it a distinct QC name.

```yaml
format: rigzen.variation
version: 1
qc:
  name: Single scene study
  extract_scene: C
```

```sh
rigzen source vary preset.yaml solo.change.yaml --preview
rigzen source vary preset.yaml solo.change.yaml --out solo.yaml
rigzen source check solo.yaml
rigzen source capabilities solo.yaml --compact
```

The new file shares the selected parameter values and block bypass across A through H. All eight labels and colors match the selected scene. The original default scene letter, ports, global settings, stomps and any supported preset-load Program Change stay intact. An omitted switch mode remains unresolved. Protected native controls are copied at their stored values without assigning a display scale.

Use a separate variation for any further change. Extraction rejects a manual H90 pairing, additional edits, unknown model layouts, sidechains, affected expression assignments, unreviewed MIDI, variable scene tempos and changing split or merge bypass. It cannot verify routing, enable a missing control writer or establish audio equivalence. The original eight-scene source stays intact.

### Adapt a QC source to another placement

Use two independently supplied files. The first is the sound to keep. The second is a QC-only placement with the same model at every address and either a single row or two linked rows in series. A [verified placement study](qc-usb.md#test-model-placement-separately) can produce the second file. A file on its own cannot establish that its values were the device defaults.

```sh
rigzen source adapt-qc sound.yaml defaults.yaml --name "Serial study"
rigzen source adapt-qc sound.yaml defaults.yaml --name "Serial study" --out serial.yaml
rigzen source diff sound.yaml serial.yaml
rigzen source install readiness serial.yaml
```

Use `collection.json --preset KEY` in place of `sound.yaml` to start from a collection. Without `--out`, the command shows the complete preview. The new name must differ from both inputs. The result contains the requested settings, assignments, assets and program pairings. By default the ports, layout codes, recompile codes and placement firmware tags come from the second file. Review their old and new values under `placement`. Both inputs stay unchanged.

- The sound must already have current modified and minimum firmware tags. The template must also have been created on the supported version, default to Scene A and contain no MIDI, stomps or scene-assigned controls. Unexpected split points, sidechains, global flags, model substitutions or missing blocks stop the operation.
- If a model's explicit `notify` flag differs at a cell, the default rehearsal retains the source flag and reports the mismatch. Use `--use-placement-notify R1C3` only to accept that placement flag in the **new definition**. Repeat for other reviewed cells. Each must have the same model and two different explicit flags. Inspect both values under `placement.kept_placement_notify`. This option sends no flag change and makes no claim about its effect on the sound.
- `placement.settings_rehearsal` runs the working-grid settings planner against the supplied template. A match excludes the title and MIDI, which have separate operations. `placement.models` lists protected differences. `checkpoint.remaining` shows any settings left after the supported changes.
- A blocked rehearsal can still produce a standalone YAML for editing. No missing switch mode, selector, bypass assignment or control is filled with a template value just to pass. To study one static sound you can [extract a scene](#extract-a-single-qc-scene) first.

This offline derivative has different routing or placement provenance when those fields differ. It cannot establish the original signal path, authenticate a firmware migration, authorize changes to the placement study, or verify a save, recall or sound.

#### Keep the source ports on a working trial

For the [supported stored port pattern](qc-usb.md#rebuild-stored-ports-from-one-yaml), add `--keep-stored-ports` to prepare the final sound before any live build. This requires a QC-only source with no MIDI, explicit switch modes, and a matching linked serial placement. Any flag decision still needs its own `--use-placement-notify CELL`. Both inputs stay unchanged.

```sh
rigzen source adapt-qc sound.yaml defaults.yaml --name "Port trial" --keep-stored-ports
rigzen source adapt-qc sound.yaml defaults.yaml --name "Port trial" --keep-stored-ports --out trial.yaml
rigzen source diff sound.yaml trial.yaml
rigzen source capabilities trial.yaml --compact
```

This option requires a successful settings rehearsal. `checkpoint.scope` identifies the intermediate serial stage. Inspect `placement.stored_port_trial.changes` for the final three updates. Rigzen checks that the output by itself can regenerate the exact intermediate definition. Once authored, the new YAML is the only sound file needed for this [unsaved build](qc-usb.md#rebuild-stored-ports-from-one-yaml). The trial keeps the requested ports and the placement's layout metadata. It has no inferred signal path or save support.

### Vary a Room assignment

The variation editor can revise existing Diffusion expression endpoints and the A Mix mapping in a Room program. It checks the original assignment and writes a new source. Use the exact forms listed under `variation_assignment_forms` for the selected role. For example, this variation requires an existing Diffusion expression assignment and either no Mix mapping or a supported one.

```yaml
format: rigzen.variation
version: 1
h90:
  performance:
    A.diff.expression: {start: 0.75, end: 0.125}
    A.mmix.midi_cc: {cc: 21, start: 0.25, end: 0.5}
```

The endpoints are normalized, and their order matters. The Diffusion edit changes both the algorithm and the assignment record. It preserves the expression source. A full Mix object adds or updates the mapping. For an existing editable mapping, `{cc: 20}` changes only the number. Where the report lists `remove_cc`, use the current number, for example `{remove_cc: 21}`. Removal requires a position that can be restored by adding the mapping back in the same order. A different CC, including an active CC 0, stays protected. Never replace an unknown number with an inferred default.

These extra forms are specific to `source vary` and its MCP preview. The [performance proposal](#review-h90-routing-and-assignments) and the direct editing rules for a full YAML file keep their earlier limits. A successful reconstruction checks the file settings. It cannot verify a physical controller response.

### Reuse blocks from a collection

`source arrange` creates a new YAML rig from the QC definitions already in one collection. Use `source capabilities collection.json --collection --compact` to find a preset key, an address and the model ID at each end. The arrangement names keys in that index. It cannot name a file.

For example, in a collection with two compatible amp settings at the same position, save the following as `blocks.yaml`.

```yaml
format: rigzen.arrangement
version: 1
base: main
name: Evening
blocks:
  R3C3:
    replace: 1181
    copy: {preset: soft, cell: R3C3, id: 1181}
```

```sh
rigzen source arrange collection.json blocks.yaml --preview
rigzen source arrange collection.json blocks.yaml --out evening.yaml
rigzen source install readiness evening.yaml
```

- All copies read the original checked definitions. Each copy brings the complete block including bypass, all scene values and protected model settings. Scene letters stay in the same positions. The base keeps its scene labels, other cells, routing, MIDI and H90 programs. The command recalculates model and asset dependencies. The new file works without the index or contributing sources.
- Use `copy` alone to fill a vacant position. For an occupied position, specify `replace` with the model ID already there. Use `remove: 46` alone to remove that exact model. Footswitch links, expressions and sidechains on affected cells block the request. Use [a variation](#make-a-variation) for further control or primary latch changes.
- Review `placement.matching_layout_presets` and `placement.layout_blockers`. The builder needs expected DSP layout codes. Only collection members with matching model positions, routing structure, firmware and compilation fields can supply that expectation. An unrecognized grid, an untraced route or disagreement on the codes blocks export. The QC must independently produce the expected codes during actual placement. A source match cannot verify available DSP, protected defaults or audio.
- Set the optional top-level `collection_sha256` to the preview's value to reject a stale collection. Check the resulting capabilities and diff. A successfully compiled arrangement can still contain installation blockers. The arrangement command is CLI-only so read-only MCP access to one preset cannot retrieve settings from other presets.

### Combine standalone members

`source compose` joins one QC member with one or two H90 members. Each input can be YAML or JSON. The following example combines files generated locally without a device.

```sh
rigzen source example --out parts
rigzen source yaml parts/first.json --out first.yaml
rigzen source compose --qc parts/qc.json --h90 first.yaml --channel 6 --first-pc 0 --on-load-slot 1 --manual-h90 parts/second.json --manual-slot 12 --manual-scene F --out paired.yaml
rigzen source check paired.yaml
rigzen source capabilities paired.yaml --compact
```

The command checks and rebuilds each input before assembly. It rejects a combined rig in place of a single-device member. It recomputes dependencies, checks the output by recompiling it and leaves the inputs unchanged. The new YAML contains all the settings, so it can travel alone. Omit all three manual flags for a single pairing.

The default requires the existing QC message to agree with the channel and program. For a new pairing, `--set-on-load` adds a message to empty MIDI or replaces one bank-free PC at index zero in the output. Multiple messages, bank selection and general MIDI block this option. Slot 1 with first PC 0 produces an active zero message. The manual pairing adds no message. The command never contacts a device. A source can still contain settings or layouts outside the installation engine's support.

### Convert a whole collection

```sh
rigzen source yaml collection.json --preset main --out standalone.yaml
rigzen source yaml collection.json --collection --out editable
rigzen source install readiness editable/collection.json --collection
rigzen source compile editable/collection.json --collection --out rebuilt
```

Conversion keeps `collection.json` as a JSON index and changes the member file extensions. It checks every referenced and unused member, including shared program roles, reconstructed bytes and definition hashes, before creating a new directory. It refuses output name collisions, including case-only collisions. It reads the result back from disk. Neither conversion step opens a device. Keep the index and its declared sources together. No compiled copies are needed.

## Draft once

Use a raw, unframed QC BinaryPreset and saved H90 program files. The inputs stay local. Check that they represent the material you intend to keep. A working QC grid may contain unsaved edits.

```sh
rigzen source draft --qc example.pb --out preset.json
rigzen source draft --h90 example.pgm90 --out program.json
```

For a rig, provide the intended preset-load mapping explicitly. In this synthetic example the QC sends Program Change 0 on channel 6. The H90 playlist starts at PC 0, so the first program belongs at slot 1. Select the other program by hand at slot 12 when using scene F.

```sh
rigzen source draft --qc example.pb --h90 first.pgm90 --on-load-slot 1 --channel 6 --first-pc 0 --manual-h90 alternate.pgm90 --manual-slot 12 --manual-scene F --out rig.json
```

Omit all three manual options for a single pairing. Combined sources require one unambiguous unbanked preset-load PC and empty general message tables. The program number must equal `first_pc + slot - 1`. An active PC 0 remains distinct from an empty message even if a zero-valued field is omitted. The default scene comes from the QC. A manual pairing records intent and adds no scene-triggered MIDI. Rigzen cannot infer the device's channel, playlist, offset, cabling or actual recall from this declaration.

Review the JSON before adding it to private version control. It retains names, labels, settings and asset references. It excludes capture IDs, source paths, native file payloads and device identity fields. Preset text and settings can still identify a musician or a project. Keep sources, reports and outputs outside the Rigzen repository.

## Share programs across a collection

When several presets depend on one saved program, keep one source for that program. A `rigzen.collection` version 1 index covers a single QC setlist and H90 playlist. It references adjacent, single-device JSON or YAML sources. Each listed source must pass its own reconstruction checks. A combined source remains self-contained and cannot be a member of the index.

For example, save this as `collection.json` beside four independent source files. Both presets send PC 0 on channel 6. Only the first declares a second pairing.

```json
{
  "format": "rigzen.collection",
  "version": 1,
  "channel": 6,
  "first_pc": 0,
  "programs": [
    {"slot": 1, "file": "first.json"},
    {"slot": 12, "file": "alternate.json"}
  ],
  "presets": {
    "main": {"file": "preset.json", "on_load_slot": 1, "manual": {"scene": "F", "slot": 12}},
    "second": {"file": "another.json", "on_load_slot": 1}
  }
}
```

```sh
rigzen source collection collection.json
rigzen source collection collection.json --preset main --out assembled.json
rigzen source build assembled.json --out trial
rigzen source verify assembled.json --built trial
```

The first command shows every program's `users` and `shared` flag. Each use includes its preset key, scene and role. An unreferenced program has an empty list. Review all users of a shared program when changing its source. Each preset's `definition_sha256` covers the assembled definition, including both of its program dependencies. You can compare it with the result of `source check` on an earlier assembly.

The second command assembles a complete source for one preset after checking the entire index. Without `--out` it prints the source. It never writes back into the input files. Keep changes you want to share in the individual sources and reassemble affected presets. Edits to a separate assembly stay local to that assembly.

- Use one slot entry per program and one file per entry. Filenames must match case exactly, use ASCII letters, digits, hyphens or underscores and end in `.json` or `.yaml`. Avoid reserved device names. Paths, symlinks and repeated filenames are rejected.
- Use a unique preset key. The key is independent of any hardware destination. Omit both pairing fields only for a preset with no MIDI messages. A preset with a load message must declare its slot even for PC 0.
- Slots run from 1 through 99. Declare a manual pairing only alongside a different on-load slot. The same pairing checks used by `source draft` apply. Slot ownership is logical. Device aliases, physical settings and external dependencies still need verification.

### Add a variation to the library

Use `source add` after [making a variation](#make-a-variation), [arranging blocks](#reuse-blocks-from-a-collection) or [combining members](#combine-standalone-members). Supply the standalone YAML or JSON and a new key. Omit `--out` to preview. This example adds the earlier `late.yaml` variation to the synthetic library with two new logical program numbers.

```sh
rigzen source example --out sample
rigzen source add sample/collection.json late.yaml --key evening --on-load-slot 2 --manual-slot 3
rigzen source add sample/collection.json late.yaml --key evening --on-load-slot 2 --manual-slot 3 --out enlarged
rigzen source add sample/collection.json late.yaml --key evening --on-load-slot 2 --manual-slot 3 --verify enlarged
rigzen source capabilities enlarged/collection.json --collection --summary
```

- For a QC-only change, leave the slot options out. An identical program at the same logical slot is shared. The report lists each program's action and all its users.
- A changed H90 program cannot take an existing slot. Use `--on-load-slot` or `--manual-slot` to give the changed role a separate number. Only an on-load move changes the new QC preset's PC. Its MIDI index and channel stay fixed, including when moving from PC 0. The channel and first PC must agree with the collection. Neither option changes another preset.
- To add one H90 program on its own, use `rigzen source add collection.json program.yaml --slot 15 --out expanded`. A standalone QC preset with empty MIDI only needs `--key`. Compose a rig first if the QC member has an active on-load message.
- A new directory contains `collection.json`, the earlier members byte for byte and a separate YAML file for each new definition. Rigzen compares earlier settings and reassembles the new rig before writing. Add `--review-id` with the preview's ID to require the exact reviewed result. Use `--verify` with the same inputs and options to check an earlier export.
- Check `added_members`, `pairings` and the [collection summary](install.md#find-missing-support-across-a-collection). These are logical references. No hardware slot is checked or reserved, and no verification of the physical destination follows from a source check.

### Review edits across a collection

You can point the recipe, plan, apply and MCP commands at the index with `--preset`. The key selects one QC preset and its program dependencies. The output of a collection apply is a **new directory**. Keep the original collection intact for comparison.

```sh
rigzen source recipe collection.json --preset main --block A --out change.yaml
```

Edit the desired `value` in the recipe. Run the plan and inspect `source.collection` and `collection_revision` before using the plan ID.

```sh
rigzen source plan collection.json --preset main change.yaml
rigzen source apply collection.json --preset main change.yaml --plan-id REVIEWED_ID --out revised-set
rigzen source diff --collection collection.json revised-set/collection.json
rigzen source collection revised-set/collection.json --build review-revised
rigzen source collection revised-set/collection.json --verify review-revised
```

- `source.collection` identifies both roles and every use of each linked program. In this example, changing the primary program affects both `main` and `second`. A QC-only edit affects just the selected preset. Review `affected_presets`, `affected_program_slots` and `changed_files` under `collection_revision`. This section appears only for an applicable change.
- Include `--manual` throughout to address the manual program. The [scene](#change-an-assigned-qc-switch-or-bypass) and [performance](#review-h90-routing-and-assignments) proposals work here too. To review the same set in an AI client, generate configuration with `rigzen source mcp-config collection.json --preset main`.
- The plan binds the index, the exact bytes of every listed file, the selected preset, the role and the proposal. A change to any member requires fresh review. Reopen an MCP session to see changes on disk.
- The new folder contains only the index and its declared members. Rigzen verifies the assembled revision, reads back each file and keeps untouched members byte for byte. Exports, notes, earlier assembled files and the recipe are excluded. Treat a folder as incomplete if the command fails.
- Use a portable JSON filename for the index. Collection editing and MCP keep a local snapshot of up to 64 MiB including the index, with the usual 4 MiB limit per input.

### Move a logical H90 slot

A collection can use a different program numbering scheme without changing the sounds. To move the primary program for `main` to slot 15, draft a separate `rigzen.slot-remap` version 1 proposal.

```sh
rigzen source recipe collection.json --preset main --remap-slot 15 --out move.json
rigzen source plan collection.json --preset main move.json
rigzen source apply collection.json --preset main move.json --plan-id REVIEWED_ID --out moved
rigzen source collection moved/collection.json --build review-moved
```

Check every `differences` entry before applying. The move includes **all** uses of this program, even if one preset selects it manually and another selects it on load. Each on-load reference updates its existing unbanked PC at the same MIDI index and channel. The example changes PC 0 to PC 14 in both presets. A manual reference changes only in the index. To start from the manual program include `--manual` on recipe, plan and apply. H90 source files and member filenames stay the same. Use the index as the authority for slot numbers.

The new slot must be 1 through 99 and absent from this index. Every resulting PC must be 0 through 127. The request binds the original collection, preset, role and current slot. Re-run the recipe for a different move. In collection MCP sessions use `draft_recipe` with `{"remap_slot":15}` alone, then `plan_changes`.

**No physical slot is checked or reserved.** An undeclared number may be occupied on a device. This proposal writes only a new offline collection when explicitly applied in the CLI.

### Isolate a single preset

For a smaller source-only collection, export one preset and exactly the programs its pairings name. This keeps the existing names, logical slots, bank and channel settings and manual scene. Use [a detached trial](install.md#prepare-a-detached-trial) separately to change destinations.

```sh
rigzen source isolate collection.json --preset lead
rigzen source isolate collection.json --preset lead --out portable
rigzen source isolate collection.json --preset lead --verify portable
```

The preview checks all original members, then rebuilds the selected sound a second time with access only to the reduced index and its referenced sources. It checks both the assembled definition and the reconstructed outputs. The report lists dependencies, blockers and file digests. The original index filename and preset key stay the same. A shared H90 program becomes a standalone member in the new collection. Future edits to it have no effect on the original library.

The new folder contains just the index and one QC definition and up to two H90 definitions. No native files, receipts or device observations are included. Verification compares each file byte for byte with the expected subset. Extra files fail the check. A `.git` directory is ignored without opening it. Git history, device licenses and the physical MIDI path remain separate checks.

In a collection MCP session, `inspect_rig` with `isolate_source: true` returns the same in-memory preview under `source.isolation`. Only the CLI can write or compare a directory.

### Rebuild the entire collection

```sh
rigzen source collection collection.json --build review-all
rigzen source collection collection.json --verify review-all
```

The first command checks every definition before creating a new directory. It writes one local QC file per preset and one local H90 file per declared slot, including unreferenced programs. Shared programs appear once. The output also contains `report.json`. The second command reconstructs everything from the index and its members and checks every byte, filename and mapping. Use a fresh directory for a new build.

Read each entry's `candidate` for its output filename, digest, dependencies and unresolved fields. QC filenames use a sequence assigned in sorted preset-key order. The sequence has no meaning on the device. H90 filenames use the declared playlist slot. Only the logical mapping is checked. The `collection_sha256` covers the normalized collection report before the digest and file-verification flag are added. It changes if a manual pairing changes, even when all native candidates are unchanged. A successful verification applies only to this local folder.

## Build from a clean checkout

Only `rig.json` needs to be present in the collection for this example. A build creates a new output directory. Existing outputs are never overwritten.

```sh
rigzen source check rig.json
rigzen source build rig.json --out review
rigzen source verify rig.json --built review
```

- `check` validates the definition, rebuilds it in memory and re-decodes the result. Inspect `dependencies`, `pairings`, `blockers` and each device's `coverage`. A successful check establishes internal consistency. Actual firmware, licensed models, assets and MIDI settings still need independent confirmation.
- `build` writes only the applicable files from `qc-offline.pb`, `h90-offline.pgm90`, `manual-h90-offline.pgm90` and `report.json`. It reads back every file. If a command fails, treat the directory as incomplete and use a new one.
- `verify` rebuilds from the source and compares every byte, including the report, against the named directory. Missing, substituted and extra files fail. `file_readback_verified` refers only to local files. `hardware_ready` remains false.

Use the [inspection commands](../README.md#work-with-exports) on the generated files to review the result. Do not send the candidates to hardware or import them in an editor.

## Review tone changes

Start from a source file when the original exports are unavailable. In this example we want to try a different H90 setting on the manual program only.

```sh
rigzen source recipe rig.json --manual --block A --out trial.yaml
```

Change only the requested `value` entries. Review the result before creating another source.

```sh
rigzen source plan rig.json trial.yaml --manual
rigzen source apply rig.json trial.yaml --manual --plan-id REVIEWED_ID --out trial.json
rigzen source check trial.json
```

Replace `REVIEWED_ID` with the full `plan_id` from the preceding `source plan`. The plan covers the complete source, the selected program and the parsed recipe. A different source, changed recipe or different program selection requires a new review. Only rows marked `change` are applied. An empty change set or any conflict blocks output. Manual changes and already applied rows are retained. Rigzen reconstructs the result in memory, checks the recipe again and writes a new file exclusively. Use an output name ending in `.yaml` for a standalone YAML revision. Other output names produce JSON.

For the primary program, omit `--manual` from every command. Use `--block A` or `--block B` for an H90 side. Use a QC address such as `--block R1C1` to focus on one grid block. Add `--scene D` to select just that scene's assigned controls. Choosing `--manual` changes which H90 program the recipe addresses. It never switches a QC scene.

### Change an assigned QC switch or bypass

Use a separate JSON proposal for existing scene assignments. For example, focus on scene D of a grid block that already uses scene bypass.

```sh
rigzen source recipe rig.json --scene-states --block R2C3 --scene D --out states.json
```

Edit only the boolean `value` in the rows you want to change. For BYPASS, `true` means bypassed. For BRIGHT and FAT, `true` means on. Keep the source digest, address, model, control, scene and `base` unchanged. Use a JSON boolean without quotes. An integer is invalid.

```sh
rigzen source plan rig.json states.json
rigzen source apply rig.json states.json --plan-id REVIEWED_ID --out revised.json
rigzen source check revised.json
```

- This `rigzen.scene-states` version 1 proposal supports assigned grid bypass, BRIGHT on models 1181 and 1183, and FAT on 1028. Omit either filter to include more rows. A selection with no eligible rows fails. `source check` lists eligible addresses under `qc.coverage.scene_state_proposals`. They remain protected from direct edits. A source MCP session includes the same list in the coverage section of `draft_qc_patch`.
- A scene proposal cannot add assignments, change shared states, edit expression assignments, or set arbitrary controls to 0 or 1. Input duplication, an altered base or another source fails the review. The plan binds the exact proposal, source and program selection. Only a verified revision refreshes the protection checksum for these edits.
- Use `source plan` and `source apply` for these proposals. Schema 1, file staging and live editing do not accept them. In a source MCP session use `draft_recipe` with `{"scene_states":true}` and pass its `recipe` string to `plan_changes`. The server can only preview changes.

### Change a shared QC switch or bypass

Use `--shared-states` for a setting that applies across A–H. For instance, if a supported stereo cabinet is at R2C3, draft its shared states and edit just the boolean `value` for the desired microphone.

```sh
rigzen source recipe rig.json --shared-states --block R2C3 --out shared.json
rigzen source plan rig.json shared.json
rigzen source apply rig.json shared.json --plan-id REVIEWED_ID --out revised.json
```

- A `rigzen.shared-states` version 1 row has `"scene": null`. Keep that field and the original `base`. The plan lists one change per shared control. The output keeps the shared assignment and encodes all eight native values. This proposal accepts no scene filter.
- Inspect `qc.coverage.shared_state_proposals` for the exact eligible addresses. Shared grid bypass requires a known layout without a stomp or expression bypass assignment. Eligible switches exclude expression controls. In source MCP sessions use `draft_recipe` with `{"shared_states":true}` and an optional `block`.
- On supported mono and stereo cabinets, MIC BYPASS at indices 0 and 8 is true when that mic is bypassed. POLARITY at 6 and 14 uses the stored on/off state. The first index in each pair addresses mic 1. The proposal preserves both selectors, levels, position, distance and pan or balance. A polarity flag cannot establish acoustic alignment.
- The other supported switches are BOOST on 45, FAT, C45, VOICE and SAT on 1028, BRIGHT on 1181 and 1183, MID on 1183, HIGH CUT on 5011 and PHASE INVERT on 16005. Timing, grid modes, trails and other unlisted switches remain protected. Review every change before applying.

### Move an existing QC stomp group

Use the zero-based `stomp_index` reported by `draft_qc_patch` or in the QC definition. This example moves every assignment on index 2 to the unused index 5. The index refers to the preset's stored mapping. Check your physical layout separately.

```sh
rigzen source recipe rig.json --move-stomp 2 5 --out stomp.json
rigzen source plan rig.json stomp.json
rigzen source apply rig.json stomp.json --plan-id REVIEWED_ID --out revised.json
```

The `rigzen.move-stomp` version 1 proposal shows each target, model, primary or secondary role and bypass table. It carries both label fields and the momentary setting. Null means absent. An explicit false stays false. Review the group as a whole. To change the destination, draft another move. A conflicting destination, missing group or general MIDI entry blocks the move.

Rigzen reconstructs the QC grid from the new source and checks the moved group after decoding. It then reverses the move in memory and requires the original reconstructed bytes, including every scene and MIDI entry. A collection revision changes just the selected QC member. Use `draft_recipe` with `{"move_stomp":[2,5]}` in a source MCP session and preview with `plan_changes`. This proposal cannot add assignments or change any bypass values, labels, momentary settings or H90 programs. For a new grid the [working builder](qc-usb.md#build-an-unsaved-qc-grid) supports an ungrouped primary with an explicit latch. It cannot relocate a group on hardware.

### Review H90 routing and assignments

Choose the intended program first. This example reviews the manual pairing. Omit `--manual` throughout for the primary program or a standalone H90 source.

```sh
rigzen source recipe rig.json --manual --h90-performance --out performance.json
```

In the resulting `rigzen.h90-performance` version 1 proposal, edit only `value` under the desired keys in `controls`. Keep the digest, program role and `base` unchanged. For example, where the draft contains an existing Room Mix mapping, change `{"cc":20}` to `{"cc":21}`. Review the effective settings before applying.

```sh
rigzen source plan rig.json performance.json --manual
rigzen source apply rig.json performance.json --manual --plan-id REVIEWED_ID --out next.json
rigzen source check next.json
```

| Supported setting | Proposal value | Preservation rule |
| --- | --- | --- |
| Room program routing | `"series"` or `"parallel"` | Leaves physical routing, insert settings and global configuration alone. |
| Existing HS2 on Room Decay or Spring Tremolo Intensity | `{"normalized_end":0.625}` | Retains the target, switch and starting endpoint. |
| Assigned Spring Tremolo Speed and Rotary rotor and horn speeds | `{"start":0.75,"end":0.125}` | Each range is independent. Either direction is allowed. |
| Existing Room A Mix CC 20 or 21 | `{"cc":20}` or `{"cc":21}` | Updates both CC fields and preserves the endpoints. |
| Spring or Rotary A Mix | `{"cc":20,"start":0.1,"end":0.5}` | Requires all three fields. Use CC 20 or 21. A null base indicates an absent mapping that can be added. |

HS2 and expression values are normalized from 0 to 1. Do not enter seconds, MIDI input numbers or knob display values as endpoints. Compare the requested `value` with `reconstructed` in the plan for float32 rounding. Rigzen rebuilds the selected saved program and checks the binary records against any corresponding algorithm fields. It preserves unchanged endpoints at their original precision. This proposal keeps the physical expression source, Room Diffusion endpoints and mapping presence protected on Room. Use a [Room variation](#vary-a-room-assignment) for the additional forms. CC 0 remains distinct from no CC.

In `source check`, see `coverage.performance_proposals` under each H90 program. This list is separate from schema 1 editability and the [observation report](h90.md#saved-routing-and-assignments). For a source MCP session, use `draft_recipe` with `{"h90_performance":true}`, then `plan_changes`. The same list appears in `draft_h90_patch` under `coverage`. The optional `--block A` or `--block B` filter restricts a draft to one effect and omits program routing. QC scene filters cannot be combined with H90 performance.

### Read-only AI session

```sh
rigzen source mcp-config rig.json --manual --format toml
rigzen source mcp rig.json --manual
```

Use the first command to generate client configuration. Omit `--format toml` for JSON. The second runs the local server over stdio. For source and installation coverage, call `inspect_rig` with `{"capabilities":true,"compact":true}`. Use `inspect_rig` with `{"rig_yaml":true}` for the complete standalone YAML in a source session. This includes both programs when present. Use `inspect_links` with `{}` to see the declared pairing, `draft_recipe` to get YAML and `plan_changes` to review it. Source plans are identical in the CLI and MCP. The assistant sees the startup definition and, for a collection, the declared sharing context. Restart the server to change sources or program selection. No MCP tool can accept a file path for saving, write files or access hardware.

## Compare two source revisions

Inspect a change before accepting it into your private library. No native exports or generated candidates are required. Both sides have to validate and rebuild in memory.

```sh
rigzen source diff rig.json revised.json
rigzen source diff --collection collection.json revised-set/collection.json
```

For collections, pass `--collection` explicitly. The command reads every declared adjacent member once, with a 64 MiB input limit per revision. It matches members by filename and presets by key. A renamed member appears as a removal and an addition. The program array can be reordered without affecting the result.

| In a `rigzen.source-diff` version 1 report | What a match means |
| --- | --- |
| `definition_match` | The normalized source fields and mappings agree. Whitespace, key order and equivalent omitted defaults such as PC 0 are ignored. An absent MIDI event is different. |
| `mapping_match` | A standalone pair has the same primary and manual declarations. For collections this also checks the channel, first PC, preset keys, program slots and file references. |
| `candidate_contents_match` | Both revisions reconstruct the same file contents for each device, counting duplicates and ignoring their destinations. |
| `candidates_by_target_match` | The reconstructed bytes agree at each role, or at each logical preset key and program slot in a collection. |

A manual scene change can leave both candidate checks true. A manual-only slot move preserves the contents and changes the destinations. An on-load move changes the QC MIDI as well. Check all four fields, even if only one file is under review.

The `differences` list shows up to 256 JSON Pointer paths with `before` and `after` values. In collection mode `/index` describes the resolved references and `/members` contains the declared definitions. A member addition or removal is summarized by name. See `collection_changes` for member lists, affected preset definitions and changed program slots. This counts a shared H90 edit once while identifying each dependent preset. Check the blockers on both sides. A successful command can report differences.

## Compare independent observations

Use loose files to compare all declared sections after compiling the definition.

```sh
rigzen source compare rig.json --qc later.pb --h90 first.pgm90 --manual-h90 alternate.pgm90
```

Alternatively, pass verified capture folders. In a paired source, the H90 folder must be a complete playlist. Rigzen checks both saved programs in that one playlist, even when the current program is different.

```sh
rigzen source compare rig.json --qc on-load-qc --h90 on-load-playlist
rigzen source compare rig.json --qc second-qc --h90 second-playlist --manual
```

For a standalone source, supply only its device. With an H90-only source, use `--slot` to override the captured selection. Each command reads existing files only.

- `settings_match` compares decoded QC working settings and saved H90 settings, excluding the same personal metadata and identities omitted from the source. It includes protected native settings and every declared program. Check `difference_count` and `differences` for changes at JSON Pointer paths. Lists show up to 256 changes. Invalid or incomplete observations fail the command.
- `observation.selection_match` compares the stored active scene and working slot with the declared selection. Review `observation.issues` independently, including possible unsaved edits and shared program identities. `working_controls` compares only the supported working controls with the corresponding saved H90 file.
- A successful command can report differences. Check the JSON booleans in scripts. Nothing here proves that one event caused the next, that an archive is fresh or that a QC preset was saved. A match cannot authorize a write.

### Review unrelated material

Supply the earlier capture folders as well to compare all other positions. Identify the later QC position explicitly with a zero-based number. This command has no device mode.

```sh
rigzen source compare rig.json --qc later-qc --before-qc earlier-qc --position 10 --h90 later-list --before-h90 earlier-list
```

- `preservation.qc` checks the other 255 directory records, including raw record fingerprints. If either capture lacks evidence, observation order or identity checks fail, or the snapshots are indistinguishable, `other_records_match` is null. Even identical directory records cannot prove the saved bytes of unrelated QC files.
- `preservation.h90` compares each unrelated playlist row and its saved program bytes. It reports changes at the declared targets separately. An alias outside the target slots is still checked. Review any shared targets before planning changes. Identical manifests are flagged because the captures cannot establish independent observations or their order.

Neither an earlier blank record nor a preservation report establishes a safe destination now. No comparison grants permission to write.

## Source contract

Compiled JSON uses `format` equal to `rigzen.source` and `version` equal to `1`. The top-level sections are `qc`, `h90`, `manual_h90`, `pairings`, `dependencies` and `protected_sha256`. An unused device section is null. Rigzen rejects duplicate keys, unknown fields and inconsistent mappings. The dependency list is derived from the settings and checked on every build.

| Section | What survives reconstruction |
| --- | --- |
| QC | Four positional rows, including empty cells, ports, split and mix data, models, controls, all eight scene labels and colors, default scene, switch and bypass states, expression metadata, stomp assignments, tempo, global levels and three MIDI tables. |
| H90 | Supported v3 Room, Spring and Rotary + Spring programs. Series or parallel routing, side labels, algorithm settings, global and per-side properties, target tables, supported HotSwitch, expression and MIDI CC mappings. Unrecognized layouts or inconsistent assignment evidence block drafting. |
| Dependencies | QC firmware observations, model IDs, tempo model, mic selectors and H90 product versions. A combined source also declares logical playlist slots and the preset-load mapping. |
| Identity | QC author, date, description and other identity metadata are omitted. H90 references are reproducible local placeholders. Device-assigned identities must be handled separately. |

QC parameter indices are zero-based within each model. A control has one `values.shared` or a `values.scenes` table keyed A–H. The `scene` in a recipe refers to the same letter. Empty slots retain their position. Mic selectors and uncalibrated levels are distinct. Native values with unresolved display conversions keep their types. Check `qc.coverage.protected_controls` for reasons. A preserved value can still lack an approved edit conversion.

In compiled JSON, only catalog-backed continuous QC parameters and recognized H90 algorithm `controls` may be edited directly in a copy of the source. Keep the checksum in place. Re-run `check` to validate ranges and inspect `qc.rounding` for differences caused by native float precision. The requested and reconstructed values must encode to the same QC value. For eligible switches and bypass, use the corresponding [scene](#change-an-assigned-qc-switch-or-bypass) or [shared](#change-a-shared-qc-switch-or-bypass) proposal. Some [H90 routing and assignment changes](#review-h90-routing-and-assignments) and [moves of existing stomp groups](#move-an-existing-qc-stomp-group) also support reviewed proposals. Other protected fields require a fresh supported draft. The checksum catches accidental changes. It is neither a signature nor authorization to write devices.

The [complete rebuild acceptance test](roadmap.md#acceptance-test-for-rebuilding-a-complete-rig) also requires installation on authorized targets, save, recall, fresh device readback, verification of both pairings and preservation of unrelated material. Offline verification covers only the file portion.
