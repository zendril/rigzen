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

**Hardware access** requires an explicit request. After closing other clients, `rigzen qc-catalog capture --out private/fresh.json` opens a single full-size QC on the supported CorOS 4.1.0 profile, uses the identity and compatibility handshake, requests ModelRepo and rechecks identity before disconnecting. It never requests a preset or directory, edits a control or saves a sound. A standalone read on Windows matched the declarations in two archived targets.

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

The command prints the revised YAML and leaves the input file untouched. Keep the accepted changes in the same definition and repeat the preview and simulated apply with the same catalog and session. A changed fingerprint or stale approval stops the revision. See [editing a chain](qc-chain.md) and [adding a linked row or split](qc-routing.md) for structural changes. Omitted settings remain inherited with unknown values. Setting a control back to inherited appears as a change to `null`. A matching definition adds no checkpoint, including when `15` becomes `15.0`. A separate `tone save` with the same simulation options checks a YAML round trip and closes the draft.

| Scope | What the assistant can put in a definition |
| --- | --- |
| `reviewed` | Registered settings with their existing scopes. Shared factory microphone choices require [verified menus](#verify-a-cabinet-menu). Drafts omit latch bindings. |
| `catalog` | Shared display numbers, booleans, exact choice labels and shared block bypass. Use the entire key including a unit or duplicate index. |
| `requires_asset` | The same settings plus an `assets` list on the block. Supply the number of private names in `required_assets.count`, such as `assets: [Left, Right]` for a dual IR. Paths and direct edits of hidden selectors are rejected. |
| `placement_only` | The block at its inherited settings with optional shared bypass. |
| `lane` | A reviewed input, output or mixer under `lanes`. |
| `excluded` | Search and inspect the reason. Keep the item out of the grid. |

Automatic rules apply to the full-size 4.1.0 profile. Rigzen resolves clones, checks explicit units and finite bounds, validates integer displays and checks exact choice counts. It supports linear and positive skew curves and strictly increasing point tables. Float step counts describe display positions. The planner preserves the requested value without rounding it to a guessed interval. Drafts include required switches automatically. When several named modes qualify, choose one explicitly. Contradictory modes fail together. Hidden, dynamic, linked, ambiguous, symbolic and unsupported controls stay protected. A registered model with conflicting declarations cannot fall back to automatic rules.

See [linked QC settings](qc-coupled.md) for Multivoicer groups, dual delay times, named mode choices and Looper X configuration. Check `draft_only` and `working_edit_blocked` before proposing a connected change.

**The draft simulator stays offline.** `change_count` counts changed settings and `insertions` counts added blocks. `request_count` is always zero. The draft simulator cannot verify DSP headroom, external routing, asset availability, licenses, insertion defaults or sound. Use a [connected catalog session](#edit-a-connected-catalog-tone) for separately approved work with measured models or the [registered tone workflow](source.md#create-and-iterate-on-a-qc-tone) for native simulation.

### Move a fully reviewed draft into a normal tone session

When all blocks use registered controls, ask for an independent check of the whole draft.

```sh
rigzen tone check sound.yaml --catalog catalog.json --reviewed
```

The result contains standalone `yaml` and the source and reviewed definition IDs. Add `--yaml` for just the definition. In the offline catalog assistant, pass the draft as `definition` and set `reviewed` to `true` in `tone_check`. The source file, pending revision and catalog session stay unchanged.

Rigzen first validates the draft against the supplied catalog. It then checks every model, setting, routing choice and scene through the regular tone compiler. A generated block, named asset requirement, unsupported control or simulation-only mic level blocks the whole request. Only the catalog fingerprint may be removed. No partial result is returned.

Keep the returned YAML when ready to use the [regular tone workflow](source.md#create-and-iterate-on-a-qc-tone). Preview it without `--catalog`. Approvals and session state never transfer. The check grants no device permissions and cannot verify the target, licenses or sound.

## Check the full catalog offline

Pass the expected grid count so a missing model or newly incompatible declaration fails the check. Use a private catalog from the target QC and include a matching file inventory for loaders. The first command tests drafting. The second also requires a verified change for **every** grid model. Repeat `--evidence` once per model trial folder until all models are covered. A single-tone journal cannot replace a model trial.

```sh
rigzen qc-catalog regression --catalog private/catalog.json --library private/files.json --expect-models 599
rigzen qc-catalog regression --catalog private/catalog.json --library private/files.json --expect-models 599 --evidence private/trial-a --evidence private/trial-b
```

Rigzen exercises single blocks and mixed serial grids. It checks generated control keys, invalid values, stale approvals, a sparse revision, a repeated definition, and a YAML round trip. With evidence, it also encodes working changes on synthetic grids, checks for unintended route changes and requires a zero-request repeat. The output contains counts only. These commands never open a device, reserve a slot, or prove that a particular combination fits the QC.

On the full-size 4.1.0 observation, this checked 599 individual drafts and 75 mixed grids. The measured run rehearsed one representative revision per model, including 592 numeric changes and seven bypass changes. A separate pass encoded all 4,079 advertised shared numeric settings on synthetic grids. `rehearsed_numeric_controls` counts offline checks. For [isolated hardware coverage](#coverage-on-coros-410), supply the private journals and check `numeric_coverage.adjusted_and_reversed` separately.

## Edit a connected catalog tone

Use this workflow on a full-size QC running CorOS 4.1.0 with the Windows CLI. It starts on an **already selected, clean vacant position**, then uses a **second vacant position** in the same setlist for the tone. Keep the original available throughout. Start on Scene A with no MIDI assignments, working edits or other clients. The H90 is outside this session.

1. Use `rigzen qc-catalog preflight` to inspect the current position, vacancy and output state without making changes. Keep linked outputs 3/4 muted and either mute outputs 1/2 or physically disconnect both XLR cables. Make sure headphones cannot play. If needed, add `--xlr-disconnected` or `--headphones-off` only when that physical condition is true, including for save and discard reviews. `--muted` confirms isolated monitoring. Rigzen does not change output settings.
2. Discover supported edits with `rigzen tone models ID --catalog private/catalog.json --evidence private/trials`. Inspect `catalog_session`, especially `numeric_keys`, `shared_bypass`, and any trial or library requirements. A `session_candidate` is an example adjustment from a verified isolated trial. Use the same catalog, model evidence folders and, for loaders, `--library private/files.json` on every call. Keep all of these files private.
3. Prepare one `rigzen.tone` definition with a unique title. Use R1C1 through R1C8 for a single row or [add a link or parallel branches](qc-routing.md). Omitted controls inherit the fresh insertion values. Supply file names in channel order. Keep the title and any existing row link and splits. You can [revise split and merge columns](qc-routing.md#split-before-and-after-the-row-link) while keeping both branches active. Leave a gap to [insert or move a block](qc-chain.md). Use [scene names, per-scene controls and bypass](qc-scenes.md) on the listed addresses. Shared switches and named choices require [additional trial evidence](#test-switches-and-dependent-controls). Footswitches and looper transport remain outside this workflow.

Replace the example position and IDs below with the zero-based vacant position authorized by the player and the IDs returned by the reviews. Use a new directory for the initial preview. Review the exact tone, slot, routing, plugin requirements and request bounds before approving the selection, placement and initial settings.

```sh
rigzen tone preview private/tone.yaml --catalog private/catalog.json --evidence private/trials --session private/session --device --position POSITION
rigzen tone apply private/tone.yaml --catalog private/catalog.json --evidence private/trials --session private/session --device --muted --approve START_ID
```

For a revision, update the same definition and omit `--position`. The live preview reads the current grid and compares it with the last accepted definition and proposed values. Review the changes, then use its exact `preview_id`. Overlapping manual edits block the revision. Unrelated supported edits survive and must be reconciled before saving. Review any `manual_revision` proposal and preview the accepted YAML again. Matching settings require zero device writes.

```sh
rigzen tone preview private/tone.yaml --catalog private/catalog.json --evidence private/trials --session private/session --device
rigzen tone apply private/tone.yaml --catalog private/catalog.json --evidence private/trials --session private/session --device --muted --approve PREVIEW_ID
rigzen tone status --catalog private/catalog.json --evidence private/trials --session private/session
```

Status replays private records offline. The assistant can also attach for up to one hour after the initial apply. Use `tone_status` to read the accepted YAML, `tone_adjust` or `tone_preview` to propose a change, then `tone_apply` once with the reviewed preview ID. Keep the latest accepted YAML in the private library. Include `--allow-inserts` at launch to permit new blocks in empty cells. A separate `--allow-structure` grant requires [operation-specific evidence](qc-structure.md) for moves, removals and replacements. `tone_chain` itself only proposes a definition. The assistant cannot select a preset, discard or save.

```sh
rigzen tone mcp --catalog private/catalog.json --evidence private/trials --session private/session --device --muted --approve START_ID
```

### Complete a missing final read

If the final independent read of the first revision or a subsequent settings change failed, stop and inspect `tone status`. Preserve the session and the exact definition you applied. When every write already has a readback and each completed phase has its receipt, use a fresh read to confirm the result. This includes a first revision that kept every insertion default.

```sh
rigzen tone confirm private/tone.yaml --catalog private/catalog.json --evidence private/trials --session private/session --device
```

Include the same library and monitoring declarations as before. This command sends no edits, selections or saves. It records the missing observation only after the entire sequence replays and the fresh QC grid agrees exactly. A missing write receipt, changed grid, save attempt or discard attempt blocks confirmation. Never reapply an uncertain change.

### Save and verify a recall

Close the assistant and make sure the file matches the accepted definition. The first command below reviews the save offline. Check the name and destination, the separate empty position under `round_trip_via` and the isolation declarations. Only run the second command for an explicitly approved save.

```sh
rigzen tone save private/tone.yaml --catalog private/catalog.json --evidence private/trials --session private/session
rigzen tone save private/tone.yaml --catalog private/catalog.json --evidence private/trials --session private/session --device --muted --approve SAVE_ID
rigzen tone status --catalog private/catalog.json --evidence private/trials --session private/session
```

The CLI checks the working grid again, creates the preset once in its still-vacant slot, selects the original vacant position and returns to the new preset. Look for `persistence.persisted_across_recall`, the recalled title and settings checks, and unchanged unrelated records. A working snapshot alone provides no save evidence. Recall does not extract the independently stored preset file or assess the sound.

For a temporary trial, use `tone discard` in place of `tone save` for both the review and execution. Review its own `discard_id`. This leaves the exact verified unsaved tone and checks the return to the original blank. It cannot delete a saved preset. After an interruption or uncertain delivery, keep the session directory intact, inspect status and read the device before deciding how to recover. Never repeat a possible write automatically.

## Collect observed factory microphones

The registered tone editor can use a private [microphone menu](source.md#select-a-factory-microphone). To collect choices already present in trusted native grids, use the catalog from the same QC.

```sh
rigzen qc-catalog microphones --catalog private/catalog.json --out private/mics.json private/first/working.pb private/second/working.pb
rigzen tone models 12079 --mic-map private/mics.json
```

Rigzen groups observations by exact cabinet and channel. Each menu needs the declared default observed on that channel. It excludes assignments, nonuniform values, dynamic menus and other speaker groups. A channel observed with only its original key has zero alternatives. Review the private menu before using it. A grid observation alone cannot verify a microphone write, a saved preset or the complete set of available microphones.

### Verify a cabinet's two declared microphones

A matching factory cabinet can offer a second choice on each channel without a separate menu file. Preview up to 16 distinct cabinet IDs at a time. Start with one ID and follow the [isolated test procedure](#verify-individual-settings) using your own two vacant positions.

```sh
rigzen qc-catalog verify --capture private/blank --spare 8 --mic-exchange --id 12002
```

The v18 preview lists the two literal keys declared on **each cabinet's own speaker** and checks all request encodings offline. The connected trial must read both declared defaults on a fresh insertion before changing either one. It tests the second key on selector 1, restores the whole grid, then tests the first key on selector 9 and restores the grid again. Each cabinet starts on a clean blank. A different insertion key, any unrelated change or an incomplete return blocks the entire batch.

Keep the completed trial with the other model evidence. A selector with `declared_pair_only: true` has two verified keys. Other microphones, cabinet variants and scene assignments need separate evidence. If a cabinet already has a verified private menu, keep using that menu and exclude that model from the pair trial.

### Verify a measured microphone pair

Cabinet 12001 can insert a second microphone that differs from its declaration. This exception requires two matching private insertion records on distinct captures of this QC. Supply the complete version 9 block bypass trial and version 11 cabinet trial. Both must show the first declared key and the same different second key on all eight scenes, on the same speaker. Preview a newer clean blank separately.

```sh
rigzen qc-catalog verify --capture private/blank --spare 8 --measured-mic-exchange --id 12001 --evidence private/bypass --evidence private/cabinet
```

Review the two prior plan IDs, `declared_defaults` and the measured channel keys in the version 21 plan. Use the [isolated procedure](#verify-individual-settings). The fresh insertion must reproduce both observed keys before either channel can change. The trial checks both exchanges and reversals and requires a clean return. The differing declared alternative is never sent.

Include all three evidence folders in order when editing. A selector with `measured_pair_only` accepts only those two shared keys. Compare `catalog_default` with `selector.default_key` for the declaration and the measured insertion respectively. The ordinary version 18 trial still requires both exact declarations.

On a full-size QC running CorOS 4.1.0, 171 cabinets passed the declared-pair trial and one passed the measured-pair trial. Both channels on each accepted one alternative and returned to the original value. The 344 changes and 344 reversals left the directory unchanged. Including the two earlier full-menu trials gives a choice on both channels of all 174 tested cabinets. Only the two full-menu trials authorize more than one alternative per channel.

### Verify a cabinet menu

Choose one reviewed factory cabinet. Use a trusted private menu for **that model and each channel**. Both lists must contain the declared default and at least one alternative, all in the same speaker group as that selector's default. Exclude other cabinet variants, file paths, custom IRs and guessed keys. Keep the menu and trial folder private.

Use the [isolated test setup](#verify-individual-settings) with monitoring isolated and two verified vacant positions. The first command below is offline. Check the start, spare, model, both menus, number of changes and isolation declarations. Use the corresponding plan ID only for that exact test. Substitute the correct spare and include the same monitoring flags on both calls.

```sh
rigzen qc-catalog verify --capture private/blank --spare 8 --id 12079 --mic-map private/mics.json
rigzen qc-catalog verify --capture private/blank --spare 8 --id 12079 --mic-map private/mics.json --execute --muted --approve PLAN_ID --out private/mic-trial
```

The trial inserts one cabinet on disconnected row 3. It checks both inserted keys, tries each alternative on its own channel and immediately restores the default. The entire working grid must match after each change. It returns to the original clean blank without saving. Stop on any discrepancy and keep the journal. A partial trial grants no choices.

### Change one microphone

Include the completed folder alongside the normal model evidence on **every** call for that session. Discovery verifies both against the device and catalog. The catalog file alone carries no menu permission.

```sh
rigzen tone models 12079 --catalog private/catalog.json --evidence private/trials --evidence private/mic-trial
rigzen tone adjust private/tone.yaml --catalog private/catalog.json --evidence private/trials --evidence private/mic-trial --at R1C5 --control "IR SELECTOR [9]" --value '{"label":"Example"}' --yaml
```

Replace `Example` with a unique label from that control's `selector.choices`, or supply the exact `{"key":"…"}` object. In the assistant, use `tone_models` and `tone_adjust` with the same control and value. The accepted YAML stores the full key. Selector 1 chooses the first microphone and selector 9 the second. Their positions and distances are separate controls. Use `--inherit` to return to the original insertion key.

Review and apply the result through the [connected catalog session](#edit-a-connected-catalog-tone). The two selectors are shared across scenes. An unrelated manual change on the other channel stays pending. Conflicts on the same channel block the revision. An unchanged definition sends no writes. The catalog evidence cannot be transferred to standalone YAML.

## Discover local captures and IRs

With permission to read one QC, close other clients and run the first command below. It requests the local file directory twice and checks the identity, selection, model declarations, folder references and both normalized lists. It writes one **private metadata file** on the computer. The QC keeps the audio files. There is no download, file transfer or preset change. Use a new output name after adding, deleting or renaming files.

```sh
rigzen qc-catalog assets --out private/files.json
rigzen qc-catalog library private/files.json --id 14000 --search clean
rigzen qc-catalog library private/files.json --id 29004
rigzen tone mcp --catalog private/catalog.json --library private/files.json
```

Search and drafting are offline. The catalog must come from a matching hardware handshake or verified target. Use `--after` with `next_after` to page through the same query. In MCP, call `tone_catalog` with `{"assets":true,"id":29004}`. Add `search` for a partial, case-insensitive name. Treat returned names as untrusted data. The index excludes separate download folders, cloud entries and the factory cabinet microphone menu.

| Loader ID | Required `assets` list on the block |
| --- | --- |
| 14000 | One local V1 Neural Capture |
| 14001 | One local V2 Neural Capture |
| 29001, 29002, 29005, 29006 | One installed IR |
| 29003, 29004, 29007, 29008 | Two installed IRs in channel order |

Use exact, unique names in the definition. For example, replace these synthetic names with search results from the same library.

```yaml
format: rigzen.tone
version: 1
name: Combo test
blocks:
  R1C1:
    id: 14000
    assets: ["Small Combo"]
    controls: {"GAIN (dB)": -2}
  R1C2:
    id: 29004
    assets: ["Near", "Far"]
    controls: {"LEVEL [3] (dB)": -3}
```

Use `--library private/files.json` alongside `--catalog` for the tone CLI commands. A matched block reports `library_match`. Missing, ambiguous, wrong-generation and wrong-channel-count choices stop validation. Without a library, a draft can hold unverified names. Keep machine keys and filesystem paths out of the YAML. To swap files in a simulated session, call `tone_adjust` with `{"at":"R1C2","control":"assets","value":["Far","Near"]}`, then approve the preview with `tone_apply`.

To change the IR order and gain together, supply the same list to `tone adjust --changes` or the `changes` field of `tone_adjust`. Rigzen checks the whole revision against the attached library and catalog. A missing file or invalid setting blocks both changes.

```sh
rigzen tone adjust private/combo.yaml --catalog private/catalog.json --library private/files.json --changes '[{"at":"R1C2","control":"assets","value":["Far","Near"]},{"at":"R1C1","control":"GAIN (dB)","value":-1}]' --yaml
```

## Verify individual settings

Start offline. `rigzen qc-catalog rehearse --catalog private/catalog.json private/working.pb` accepts one or more native QC grid files. Rigzen checks parameter counts, skips assigned and nonuniform values and projects numeric changes onto copies. It checks the address, all eight scene values and an exact byte-for-byte reversal. Duplicate snapshots count once. A matching shape gives no information about insertion defaults, ownership or the outcome of a real write.

With authorization to inspect a QC, close other clients and run `rigzen qc-catalog preflight`. This checks the selected directory entry, current working grid and output state without a selection or edit. A vacant directory entry can have unsaved work. Stop if the working grid is dirty. A private archive cannot guarantee restoration.

For example, if position 7 is selected, clean and vacant on scene A, and position 8 is also vacant in that setlist, make a private target archive. Positions are zero-based.

```sh
rigzen read qc --target --vacant-position 7 --out private/blank
rigzen qc-catalog verify --capture private/blank --spare 8 --id 1041 --per-model 1
```

The second command is an offline preview. A single model includes the candidate keys, units, display values and normalized floats. Use a comma-separated list for a batch. Omitting `--id` keeps the original 579-model scope. Request loaders, send, return, FX loop or Looper X models explicitly by ID. A loader model trial leaves file selectors empty. Omitting `--per-model` includes every eligible shared numeric setting. A preview rehearses the real message encoders on synthetic grids. The plan ID pins the source archive, model list, settings, alternate position and isolation declarations.

**Live trials are experimental on Windows.** Start with one model and one control. Require explicit permission to change the working grid and switch between two vacant positions. Isolate monitoring, mute linked outputs 3/4, mute outputs 1/2 and disconnect headphones. Use `--xlr-disconnected` only for physically disconnected XLR cables and `--headphones-off` only when headphones cannot play. Include any such declarations in both preview and execution. Keep hands and other software off the rig throughout the run. The runner never changes mutes.

Append `--execute --muted --approve PLAN_ID --out private/new-run` to the same preview command only after approval. Use a new private folder. A dirty starting grid requires separate explicit authorization to permanently lose its unsaved edits and `--discard-existing` in both commands. The initial position change discards the buffer. Returning to that position leaves it empty.

Rigzen checks the exact backup, identity, catalog, selected position, grid and output state. It inserts one block at R3C1 on a disconnected row. For each eligible control it requires an unassigned uniform float table and a matching declared default. It sends one small change, reads back the full grid, restores the original value and requires the original bytes. Switching to the other verified blank clears the temporary insertion. A successful run ends on the initial clean position. It never saves a preset or plays audio.

Keep `plan.json`, the before archive, grids, `events.jsonl` and `result.json` private. A changed grid, wrong address or uncertain delivery stops the run. Inspect the journal and current state before taking further action. Never repeat a possible delivery or automatically clear an unexpected grid. Results list actual tested control keys and skipped candidates separately. A successful trial establishes only the recorded working-buffer behavior. Plugin activation, display calibration, scene edits, asset selection, DSP headroom and sound need separate evidence. The trial cannot grant general device access to catalog drafts.

If a test stops, independently read the selected vacant position again. Compare the grid and directory with the journal before taking any action. If the only edits belong to the interrupted test and discarding them is authorized, preview `qc-catalog verify --capture private/fresh-read --spare 8 --discard-existing --clear-only` with the correct alternate. This separate plan selects the alternate blank once and finishes there. It never retries a previous edit.

### Target missing numeric tests

In the [full regression](#check-the-full-catalog-offline), `numeric_coverage` separates measured insertion values, shared changes with verified reversals and separate scene trials. Check `unverified_keys` on each model. An observed default does not establish a successful adjustment. Counts refer only to the supplied model journals. Earlier standalone tone tests are separate.

```sh
rigzen qc-catalog verify --capture private/blank --spare 8 --id 1041,1139 --unverified --evidence private/previous
```

This offline preview removes already tested shared keys and drops models with nothing left to test. Repeat `--evidence` for each relevant folder from this QC. Without evidence, all eligible numeric controls on the specified models are pending. Check `numeric_keys`, the exact model list and the write limit before approving a live run as above. A run with no eligible keys stops before device access. The journal contains an independent grid after each change and reversal. It can be replayed without the earlier journals. Include the earlier trials as well when calculating cumulative coverage.

If a prior insertion disagreed with the declared value, the plan pins the measured positions in `measured_start_bits`. It computes a small adjustment from the measured value using the catalog scale and validates the requested display value again. A new insertion must reproduce every pinned value on that model exactly before the first setting change. The reversal restores the measured starting value. A changed insertion stops the trial.

### Adjust a parametric EQ band

On full-size CorOS 4.1.0, Parametric-8 (4000) and Parametric-3 (4001) accept band gains from −12 to +12 dB in 0.1 dB steps. Use the exact numbered key. This example cuts a low midrange band by half a decibel.

```yaml
format: rigzen.tone
version: 1
name: Mid trim
blocks:
  R1C1:
    id: 4000
    controls:
      2 FREQ (Hz): 310
      2 Q: 1.3
      2 GAIN (dB): -0.5
```

The scale applies to the matching band declarations only. It leaves global output EQ protected. Check `tone models 4000` with the same catalog and evidence used for the session. A previous insertion or adjustment of another control on the block cannot verify a band gain. Supply the [shared trial](#target-missing-numeric-tests) for the band and a [separate scene trial](#verify-several-scene-controls-together) for scene edits. Check `catalog_session.numeric_keys` and `scene_numeric_keys` before requesting changes.

The following previews use a private target and two vacant positions. Replace the example alternate with your own. Earlier numeric journals still replay with their original control lists.

```sh
rigzen qc-catalog verify --capture private/blank --spare 8 --id 4000,4001 --unverified --evidence private/previous
rigzen qc-catalog verify --capture private/blank --spare 8 --id 4000,4001 --scene-batch numeric
```

### Verify cabinet levels and room controls

Preview up to 16 cabinet or visible IR loader IDs. Use the [isolated procedure](#verify-individual-settings) for execution. The plan lists each independent index. Microphone level, microphone bypass and room settings depend on the exact model and insertion defaults. An empty loader exposes only a verified independent room parameter. The trial cannot choose a file or change the speaker or microphone menu.

```sh
rigzen qc-catalog verify --capture private/blank --spare 8 --cabinet --id 12025
rigzen qc-catalog verify --capture private/blank --spare 8 --scene-batch shared --id 12025 --evidence private/cabinet
```

Check `cabinet_scope` on the scene preview. Supply a completed cabinet journal for every requested model. Keep the shared and scene journals for later catalog sessions. Indexed keys such as `LEVEL [2] (dB)` and `LEVEL [10] (dB)` distinguish the two channels. An unrelated parameter with the same display name does not inherit permission.

On CorOS 4.1.0, 15 isolated trials checked 800 shared settings. Of the 174 cabinets, 124 exposed four microphone controls each and 50 exposed two additional room switches. Four empty IR loaders supplied one size control each. Every trial returned to a clean blank with the directory unchanged. The tests made no asset selections, saves or audio comparisons.

Comparing the same inventory before and after these trials added 704 shared keys. The others already had working evidence. Replaying previously checked factory menus on two cabinets added four selector addresses separately. A microphone level or bypass trial cannot establish a menu choice on another cabinet.

The separate scene pass verified **796 distinct settings** in 53 complete trials. These covered both microphone levels and both bypasses on all 174 cabinets, left and right room switches on 48 cabinets and four IR size controls. The two other cabinets expose a different room layout. Their four room switches remain shared. Each trial changed A, preserved B through H, reversed the change and returned to a clean blank.

Seven interrupted trials were excluded. Independent reads accounted for the temporary state before each return. Only complete trials with fresh approvals on clean grids supplied evidence. The starting working grid and all 256 directory records matched after the pass.

### Verify hidden room settings

Some plugin cabinets and Lite IR loaders declare five hidden controls. A v17 trial checks their shared settings on one unit. A successful reversal says nothing about an audible effect or whether the QC editor exposes the control.

```sh
rigzen qc-catalog verify --capture private/blank --spare 8 --hidden-room --id 12050
```

Preview 1–16 distinct IDs. Use the [isolated procedure](#verify-individual-settings) only after reviewing the plugin dependencies and the five changes on each block. A trial requires all five exact insertion values and either the reviewed plugin mode or an empty loader. Every edit and reversal must match a full grid readback. No files or plugin modes are changed.

Include the complete journal alongside other evidence in `tone models`, `tone adjust` and the connected session, or pass the same evidence to MCP. Look for `hidden_room.measured_values_only`. Use one of the two values in each control's `domain.choices`. The numeric keys are `ROOM MIX (%)`, `PRE DELAY (ms)`, `REV HI PASS (Hz)` and `REV LOW PASS (Hz)`. The size key is `SIZE` or `ROOM SIZE` depending on the model. This trial enables shared settings only. A [separate scene trial](#verify-hidden-settings-by-scene) can qualify those same values on A through H. Authoring an IR loader still requires its private asset library.

In 12 isolated trials on CorOS 4.1.0, 52 models accepted all five shared settings. All 260 changes returned to their original values and each trial restored the blank with all 256 directory records intact. The result covers the two measured choices per control. Plugin activation, room response and audio remain unverified.

### Verify block and microphone bypass

Use `--bypass-only` for ordinary numeric blocks. A registered block without a scene address needs a reviewed insertion and an overlapping numeric readback. The planner excludes external I/O, asset loaders and Looper X. Use the [inventory queue](inventory.md) to identify active insertions. If a fresh insertion is bypassed, the trial stops before sending the first bypass command. Review that grid before leaving it. An initial mask does not establish plugin ownership.

The shared trial changes all eight bypass flags, checks the complete readback and restores them. It grants no numeric trial credit. For one reviewed two-mic factory cabinet, `--mic-bypass` tests each microphone switch independently. It leaves the block active and the microphone choices unchanged.

```sh
rigzen qc-catalog verify --capture private/blank --spare 8 --id 5007 --bypass-only
rigzen qc-catalog verify --capture private/blank --spare 8 --id 12033 --mic-bypass
```

Start clean. Review each plan separately before using the [isolated trial procedure](#verify-individual-settings). Both modes require a full journal through the return to the original blank. Include the resulting folders alongside prior evidence. Look for `shared_bypass` on the block, or for `MIC BYPASS [0]` and `MIC BYPASS [8]` in the cabinet's `extended_keys`. A value of `true` bypasses that microphone. These checks authorize shared edits only.

### Verify bypass by scene

For an eligible generated model with a completed shared trial, preview a separate trial using the same QC, catalog and isolation checks. Supply up to 16 distinct IDs. A registered model without an independently reviewed scene address remains shared-only.

```sh
rigzen qc-catalog verify --capture private/blank --spare 8 --scene-batch bypass --id 5007,4000,4001
```

The [isolated procedure](#verify-individual-settings) uses the disconnected row. The trial assigns the bypass address to scenes, changes A, checks that B through H remain untouched and reverses A. The clean blank removes the temporary assignment. Include both complete evidence folders with `tone models`, the editor and the inventory. Check `catalog_session.scene_bypass` before offering a map of scene letters. A missing reversal, mismatched address, unexpected output state or incomplete return cannot establish this scope.

On the 4.1.0 full-size QC, 529 generated models initially passed a separate bypass assignment, change on A, preservation of B through H, reversal and clean return. The next 18 brought the generated total to 547. Alongside ten models with registered scene addresses, **557 of 599** qualify for scene bypass. Send 1, Send 2 and Send 1/2 have shared bypass only. These trials leave physical signal flow and saved recall for each model unverified.

Two incomplete batches were excluded. A missing output-state response stopped one before a selection. A truncated readback stopped the other during a reversal. In both cases two independent readings matched the expected temporary state. A separate discard recovered the clean blank. Fresh smaller trials from verified blanks provided the complete evidence. The original preset and all 256 directory records matched after the sweep.

### Verify bypass starting from a bypassed insertion

Use `--inserted-bypass` only for a supported plugin that actually starts bypassed on all eight scenes. Rigzen checks the original masks before enabling and restoring the block. An eligible shared-only model can also use `--scene-batch shared-bypass` with its completed shared proof. Check the returned menu address and initial masks separately.

On CorOS 4.1.0, two more batches established scene bypass for 18 blocks with shared evidence. Two separate plugin tests began with bypass active. The first enable request in each family produced no observable change. Neither was resent. Independent reads and a reviewed discard confirmed the clean return. These attempts establish no new bypass capability or license information for the 22 bypassed insertions.

```sh
rigzen qc-catalog verify --capture private/blank --spare 8 --inserted-bypass --id 1188
rigzen qc-catalog verify --capture private/blank --spare 8 --scene-batch shared-bypass --id 1188 --evidence private/shared
```

### Verify a numeric setting by scene

A shared numeric trial alone cannot establish that assigning the control to scenes is safe. For a generated block, select one exact key from the shared controls and preview its separate trial on a disconnected row.

```sh
rigzen qc-catalog verify --capture private/blank --spare 8 --id 1 --scene-key GAIN
rigzen tone models 1 --catalog private/catalog.json --evidence private/shared --evidence private/scene-gain
```

For a live trial, use the same isolation declarations and approval process as above, with a new output folder. Rigzen assigns the setting to scenes, changes A, then restores A. It checks the complete grid, including B through H, before discarding the temporary assignment via the spare blank and returning to the starting blank. Supply both completed trials from the same unit to discovery and editing. Only the tested key gains scene support. See [QC scenes](qc-scenes.md) for the YAML.

A full-size QC on CorOS 4.1.0 passed this trial for Myth Drive gain. A separate connected test changed that gain independently on two scenes of a [dual parallel tone](qc-routing.md). Reapplying the accepted definition took zero requests.

### Verify several scene controls together

For ordinary generated blocks, review a batch on two clean vacant positions. Choose `numeric`, `switches` or `all` for independent settings. The example uses two drive models. Check each proposed setting and the total request count before approving the plan.

```sh
rigzen qc-catalog verify --capture private/blank --spare 8 --id 35,38 --scene-batch all
rigzen qc-catalog verify --capture private/blank --spare 8 --id 35,38 --scene-batch all --execute --muted --approve PLAN_ID --out private/drive-scenes
rigzen tone models 35 --catalog private/catalog.json --evidence private/shared --evidence private/switches --evidence private/drive-scenes
```

Use the same isolation declarations on both verification commands. Each batch accepts up to 16 distinct models and 192 controls. Rigzen inserts one block at a time on a disconnected row, assigns each setting to scenes, changes A, then reverses that value. Every step checks the whole working grid. Changing to the alternate blank clears the temporary assignments. Only a complete replay with clean return qualifies. A scene receipt alone cannot authorize a control without the corresponding shared trial.

On CorOS 4.1.0, both drives passed three numeric controls each plus the BRIGHT and HI PEAK switches respectively. In a check without the shared switch journal, neither switch was available in the editor. Replaying the matching journal enabled both. A [parallel tone with a stereo loop](qc-routing.md#plan-external-loops-and-sidechains) subsequently passed a save and recall with both switches revised by scene. For choices under a shared parent and cabinets with measured defaults, use the [dependent and measured trials](qc-dependent-scenes.md).

#### Switch between a fixed rate and a note by scene

For a supported delay or modulation block, `--scene-batch sync` verifies the `SYNC` switch itself. Supply the completed shared trial from this QC that verified Off and On, the time or rate and the note division. The switch must have exactly two independent settings, one active in each mode. For example, preview the test for model 6001 offline.

```sh
rigzen qc-catalog verify --capture private/blank --spare 8 --id 6001 --scene-batch sync --evidence private/parents
```

Check that the version 16 plan names only `SYNC` under `controls`. The two entries in `preserve_shared` must match the insertion readback. Use the [isolated test procedure](#verify-individual-settings) and approve this plan separately. Each test assigns the switch, inverts it on A and restores A. Check for `shared_dependencies_preserved` equal to two.

For authoring, include the parent trial and completed scene trial together. Inspect `scene_sync.keep_shared_at_insertion`. Leave those two controls out of the definition. An existing override or a manual change to either setting must be resolved before the switch can be assigned to scenes. To edit the setting with a fixed mode instead, use a [dependent scene control](qc-dependent-scenes.md).

Five connected batches verified 44 switches on CorOS 4.1.0. All 88 shared dependent settings stayed unchanged. Seventeen other shared Sync switches lacked either the two-setting layout or a complete set of prior reversals for version 16.

#### Keep a group of timing controls shared

Use `--scene-batch sync-group` for a reviewed layout with additional channels, mode controls or read-only companions. Supply the complete version 6 trial that changed and restored the shared SYNC switch. Rigzen takes the starting value of each companion from that trial's insertion readback.

```sh
rigzen qc-catalog verify --capture private/blank --spare 8 --id 6014 --scene-batch sync-group --evidence private/parents
```

Review the version 20 plan separately with the [isolated test procedure](#verify-individual-settings). Each model needs one insertion, one switch assignment, a change on A and a reversal. Confirm `shared_child_writes` is zero and check every address in `preserve_shared`. All companions must start at the recorded shared values and stay there. A complete replay of both trials can enable the SYNC switch by scene. Omit the controls in `scene_sync.keep_shared_at_insertion` from the tone. This trial grants no edits to them.

On CorOS 4.1.0, five group trials verified the remaining 17 shared Sync switches by scene. All 59 dependent settings stayed shared and unchanged. Each trial changed and restored Scene A, preserved B through H and returned to a clean blank without changing the directory. Together with the 44 earlier switches this covers all 61 Sync switches in this set.

#### Change a switch by scene while keeping its dependent controls shared

A player can ask for mid cut only on A, leaving its level and intensity at the original settings. The `parent-switch` trial checks one reviewed two-position switch per model. It requires the complete version 6 shared reversal from this QC. The plan also checks every control that switch exposes or hides. Preview one model first.

```sh
rigzen qc-catalog verify --capture private/blank --spare 8 --id 1136 --scene-batch parent-switch --evidence private/shared
```

Review the version 23 plan under the [isolated test procedure](#verify-individual-settings). Check `shared_v6_plan`, every index and initial value in `preserve_shared`, and zero `shared_child_writes`. Each model takes one insertion, one scene assignment and two requests to change and restore A. Every readback must preserve B through H, all dependent fields and all other grid bytes. The trial clears assignments through the alternate blank and checks the original blank and directory. Stop on any drift or uncertain delivery. An incomplete trial grants no scene access.

After a successful trial, supply the shared journal before the scene journal in both CLI and MCP. Check `catalog_session.scene_parent_switch` in `tone models`. Omit every key listed under `keep_shared_at_insertion` when the parent varies by scene. A previous edit to one of these controls needs a separate revision restoring it before assigning the switch. For example, with the matching evidence for 1136 at `R1C1`, this requests the switch alone.

```sh
rigzen tone adjust sound.yaml --catalog private/catalog.json --evidence private/shared --evidence private/parent-scenes --at R1C1 --control MIDCUT --scene A --value true
```

The reviewed layouts also include PING PONG with hidden stereo width, and selected two-position input, channel, wah and pitch switches. Assignment of a parent never establishes permission for any child, a different model, a plugin license, saved recall or an audible change.

#### Vary switches under one fixed mode

To turn off a Minivoicer voice in one scene, keep MIDI shared and Off. Supply its complete version 6 shared proof and the version 24 scene proof for model 18007. Look for `QUANTIZE`, `V1 ACTIVE` and `V2 ACTIVE` under `catalog_session.scene_dependent_keys`. Request a boolean value. A revision that also changes MIDI must fail.

To preview the isolated test, use `--scene-batch fixed-parents --id 18007` with the shared proof. Expect `fixed_shared_parents` to be 1 and `shared_parent_writes` to be 0. Each child requires its own assignment, change and reversal. Keep this group separate from two-parent batches.

#### Vary settings under two fixed switches

For model 7025, a player can ask for different mix and rate settings on two scenes while SYNC stays off and OUT MODE stays mono. For model 6030 the eligible controls are the left note division and cross feed. For model 7046 they are pedal position and the heel and toe rates. These layouts have two independent switches. Each setting depends on just one of them.

```sh
rigzen qc-catalog verify --capture private/blank --spare 8 --id 7025 --scene-batch fixed-parents --evidence private/shared
```

Check version 24, both switches in the listed controls' `gate` fields and zero `shared_parent_writes` before using the [isolated procedure](#verify-individual-settings). Both switches and each listed setting must have passed one complete version 6 trial on the same QC. All must match the active shared values at insertion. The trial uses one insertion and three requests per setting to assign it, change A and restore A. Every other byte, including both shared switches and scenes B through H, must stay unchanged. A failed request or incomplete return through the other blank grants no new access.

After a complete trial, provide the shared journal followed by the version 24 journal to CLI or MCP. Leave the switches at their required shared values. If a switch has separate evidence for scene assignment, choose either that assignment or the dependent setting on this grid. For example, with 7025 at `R1C1` and the matching evidence, adjust one scene.

```sh
rigzen tone adjust sound.yaml --catalog private/catalog.json --evidence private/shared --evidence private/fixed-parents --at R1C1 --control "RATE (%)" --scene C --value 53
```

#### Reverse microphone polarity by scene on the short plugin cabinets

For 12078 and 32089, the two polarity switches have their own trial. The 28-setting layout includes two room levels whose dependency lists are empty. The trial leaves the entire room section untouched. It requires completed version 6 switch and version 11 cabinet trials on this QC. Both must show byte-identical inserted blocks and bypass masks, including the original microphone choices and hidden plugin mode.

```sh
rigzen qc-catalog verify --capture private/newer-blank --spare 8 --id 12078 --scene-batch cabinet-phi --evidence private/shared --evidence private/cabinet
```

Check the version 25 preview against both prior plan IDs. Each cabinet requires one insertion, six requests for the two switches and two blank selections when tested alone. Follow the [isolated test procedure](#verify-individual-settings). If the new insertion differs from either earlier observation, stop before assigning any switch. Each assignment must change only its own scope. Each edit and its reversal must preserve scenes B through H and every unrelated byte. The trial must return to the original clean blank and preserve the directory.

After full replay, CLI and MCP accept a boolean for each tested polarity switch by scene. For example, invert just the second channel on scene B.

```sh
rigzen tone adjust sound.yaml --catalog private/catalog.json --evidence private/shared --evidence private/cabinet --evidence private/polarity --at R1C1 --control "phi [14]" --scene B --value true
```

The trial cannot change a microphone choice, authorize a room setting by scene, verify plugin activation or establish an audible result.

#### Connected scene coverage on CorOS 4.1.0

On a full-size QC, 77 completed batches verified 4,512 distinct model and control pairs across 553 models. Each test assigned the control to scenes, changed scene A, checked that B through H stayed unchanged and reversed the value. Every batch restored the original blank and preserved the entire preset directory.

| Control type | Controls | Models |
| --- | ---: | ---: |
| Independent numeric settings | 3,817 | 551 |
| Switches | 629 | 304 |
| Settings with a fixed parent | 66 | 60 |

A model can appear in several rows. The last row includes 33 numeric settings and 33 choices. One interrupted assignment was excluded. Two fresh reads matched the expected assignment exactly. After a separate reviewed return to a clean blank, a new batch verified that group in full.

The offline assistant exposed every verified control by name. These checks cover working edits on a disconnected row. They do not establish audio behavior or save and recall for every control.

A subsequent pass on the same QC took the catalog from 4,680 to 5,042 working scene settings before the cabinet batches. The 362 additions included 227 previously shared settings, 85 controls in the required operating mode, six delay controls with two prerequisites and 44 Sync switches. For the six delay controls, each shared reversal preceded its separate scene test. The three models were 6025, 6026 and 6030. All groups restored their blank starting state and preserved the directory.

The [cabinet and IR tests](#verify-cabinet-levels-and-room-controls) added 706 distinct scene settings. The other 90 already had scene evidence. At that point, 5,748 of the 5,840 shared control keys supported scene changes. Four factory microphone selectors brought the total to 5,844 editable addresses.

The earlier Sync, cabinet and effects pass verified 5,765 of 6,273 shared control keys by scene. At that point 508 remained shared only. The 348 microphone selectors are counted separately. In total, 6,621 of the 8,339 declared parameter addresses permit a working change. The 777 additions are limited to measured values. They comprise 344 microphone pairs, 260 room controls and 173 effects controls. Use each control’s offered choices when revising a sound.

A further 32 batches on the same firmware verified 465 additional scene settings across 93 models. These comprised 173 hidden effect controls, 260 hidden room settings, 21 switches with dependent controls held fixed, seven settings with two shared parents and four cabinet polarity switches. Each address had earlier shared evidence. The tests changed and restored A, checked B through H and verified a clean return to a vacant position with an unchanged directory. They did not save the presets or measure audio.

Four more trials verified six settings on the same firmware. Glitch SYNC SOURCE, Dual Delay SYNC L and Misha Laser MODE changed while their dependent controls stayed shared. Minivoicer QUANTIZE, V1 ACTIVE and V2 ACTIVE changed individually with MIDI fixed at Off. Each trial restored A, preserved B through H and returned to the original vacant grid with an unchanged directory. None of these trials saved a preset or measured audio.

Six more trials on the disconnected row verified **6,246 of 6,273 shared control keys** for scenes. Each used a complete shared reversal on the same QC. Use `--scene-batch alternate-parent` and supply its v6 journal with `--evidence`. The v26 preview lists every dependent that must stay at its observed shared value. Rigzen assigns one control to scene A, changes and restores it and checks all eight scenes. After checking the nine controls below, Rigzen returned to the original clean vacant grid with an unchanged directory. These trials made no preset saves.

| Control | Scope |
| --- | --- |
| Dual Delay SYNC R | The left and right sync controls require separate evidence. |
| Cory Wong Delay-y-y, Crystal Delay and Rabea Atlas Delay MODE | Shared SYNC and all dependent values must remain fixed. |
| Micro Processor (ST) MOD SOURCE, Phase Doctor phase adjustment, Gojira WOW MODE, Pitch Correction MODE and Glitch MODE | Only the two observed choices qualify for scenes. Use `scene_choices` for these edits. The full shared menu remains available. |

For the tenth control, Phase Doctor STEREO LINK, use a separate `--scene-batch parent-switch` plan. This v23 test pinned all four right-channel settings, including the nested phase selector and its two dependents. The link reversed exactly with the other seven scenes unchanged. This grants no scene edits on the right-channel selector.

Of the other 27 shared keys, 11 operate Looper X and five involve external routing. Eight room settings have ambiguous dependencies. The other three involve a nested switch, linked delay times or MIDI-dependent controls. Count the 348 microphone selectors separately. Their current evidence covers shared string values only.

### Test switches and dependent controls

Some named choices change several settings at once. In separate CorOS 4.1.0 trials, changing `VOICING` or `MIDI CH` on Multivoicer (18012) also changed four other parameters. Both times, Rigzen stopped at the first unexpected readback. Independent observations confirmed the exact unsaved test state and separate discards left the directory unchanged. Both selectors stay blocked as individual scalar edits. Later [Multivoicer group trials](qc-coupled.md) verified the complete changes and reversals for Big Unison and MIDI channel 1. Replaying the required evidence enables these two groups on a connected block.

With the same clean starting archive and vacant alternate, preview `--extended` separately. For a particular model inspect `catalog_session.extended_trials` in `tone models`. A candidate is eligible for a test. Only `extended_keys` lists additional shared controls available in a working session with the supplied evidence.

```sh
rigzen qc-catalog verify --capture private/blank --spare 8 --id 6001 --extended
rigzen qc-catalog verify --capture private/blank --spare 8 --id 6001 --extended --execute --muted --approve PLAN_ID --out private/switches
rigzen tone models 6001 --catalog private/catalog.json --evidence private/numbers --evidence private/switches
```

Use the same isolation declarations on both commands. Supply a model ID to limit scope. Omitting it includes **every eligible model**. A trial inserts one model on a disconnected row, checks all eight shared values, applies the proposed change, reads it back and reverses it exactly. Version 6 verifies the parent switch first. When needed it activates that mode, tests and restores the dependent value and restores the original switch. A missing or mismatched switch blocks the dependent test. Older trials check storage without requiring an active mode.

Use exact labels such as `"1/8D"` for a synced delay subdivision, booleans for switches and display units for shared numbers. The normalized definition includes the required switch. Mutually exclusive settings in one revision fail validation. If a manual switch change conflicts with a requested dependent edit, inspect the manual change before continuing. An identical revision sends zero requests. The regression report separates `extended_candidates` from `rehearsed_extended_controls`.

### Test hidden delay and reverb settings

Some effects declare extra controls for dynamics, modulation, filters or timing. Use the release profile to select reviewed declarations. For example, preview the seven hidden controls on delay 6001.

```sh
rigzen qc-catalog verify --capture private/blank --spare 8 --id 6001 --hidden-effects
```

Check each address, setting, plugin requirement and predicted insertion value in the version 19 plan. Use a separate approval and the [isolated test procedure](#verify-individual-settings) with up to 16 IDs. Rigzen checks the initial shared values, changes and reverses each setting independently and reads the grid after each change. A complete replay through the return to the clean blank is required.

Supply the completed trial as another `--evidence` folder. Inspect `tone models` for the two allowed values under each hidden control's `domain.choices`. Use those exact shared values, including any mode label. To assign a setting to scenes, qualify it separately. A reversal verifies stored values only. It cannot establish an audible effect, plugin activation or the calibration of other positions.

On CorOS 4.1.0, seven isolated groups verified 173 shared controls across 25 models. The checks included dynamic mode, depth, attack, release, knee and threshold on 14 models, modulation depth on 14 and high-pass filter settings on 11. Both observed values on each control passed independent readback. Every trial restored its starting blank and preserved the directory.

### Verify hidden settings by scene

A player can ask for more room in one scene or a different delay dynamics mode in another. First supply the complete shared trial from this QC. Use version 17 for a reviewed cabinet or Lite IR loader and version 19 for an eligible delay or reverb. Preview the matching version 22 trial offline against a clean blank and a distinct vacant alternate.

```sh
rigzen qc-catalog verify --capture private/blank --spare 8 --id 12050 --scene-batch hidden-room --evidence private/room-shared
rigzen qc-catalog verify --capture private/blank --spare 8 --id 6001 --scene-batch hidden-effects --evidence private/effects-shared
```

Review each model's `shared_plan` and `controls`. Choose 1–16 distinct models of the same kind with at most 192 settings total. Each model takes one insertion and three grid requests per setting. Follow the [isolated procedure](#verify-individual-settings) only with separate approval for the exact preview. The trial checks all starting values before assignment, including the plugin mode or empty loader when applicable. It assigns each listed setting, changes A and restores its exact value. Each readback must preserve B through H and every unrelated byte. Selection through the other blank clears the assignments. A missing read, drift or uncertain delivery stops the trial. Preserve the journal and inspect the state before any further action.

Supply the shared journal **before** the scene journal to the CLI or MCP. For example, after the delay trial qualifies, inspect the allowed labels and adjust a draft with model 6001 at `R1C1`. The MCP tool `tone_adjust` accepts the same change.

```sh
rigzen tone models 6001 --catalog private/catalog.json --evidence private/effects-shared --evidence private/effects-scenes
rigzen tone adjust private/delay.yaml --catalog private/catalog.json --evidence private/effects-shared --evidence private/effects-scenes --changes '[{"at":"R1C1","control":"DYN MODE","scene":"B","value":"Duck"}]' --yaml
rigzen tone mcp --catalog private/catalog.json --evidence private/effects-shared --evidence private/effects-scenes
```

Look for `scenes: true` and `domain.choices` on the exact control. A qualified delay can use `DYN MODE: {A: "Off", B: "Duck"}` in its block's `controls`. Omitted scenes inherit the insertion value. Use only the two tested settings even when the declaration lists additional choices or a continuous range. A matching revision sends zero requests. The trial verifies working changes only. Saving, recalling and checking the sound by ear are separate.

### Verify controls with more than one prerequisite

For a single prerequisite, use `--scene-batch activated` with the complete shared trial. For a supported delay field with two required switches, first supply the trial that verified both switches and recorded the shared insertion. Test one child key per approval. A separate scene test requires that exact shared reversal on the same device.

```sh
rigzen qc-catalog verify --capture private/blank --spare 8 --id 6025 --two-switch-shared "DELAY TIME R (ms)" --evidence private/parents
rigzen qc-catalog verify --capture private/blank --spare 8 --id 6025 --two-switch-scene "DELAY TIME R (ms)" --evidence private/parents --evidence private/shared
```

Rigzen checks both switches before each dependent write and restores the parents in reverse order. A changed parent, mismatched initial value or incomplete journal keeps the dependent operation blocked. The note and millisecond fields need separate checks.

### Check a tone and its revisions

Use an archive of a clean blank and a `rigzen.tone` file. Use the catalog from that target archive or supply the original `--catalog` if a separate hardware handshake pinned the draft. The declarations must match. This command previews the changes for an isolated test.

```sh
rigzen qc-catalog verify --capture private/blank --spare 8 --tone private/clean.yaml --revision private/brighter.yaml --revision private/brighter.yaml
```

Use serial row 1 blocks with shared numeric settings. The blocks listed under `bypass_only_ids` in a full preview support a shared boolean `bypass` test instead. For a numeric block, include its completed shared bypass trial before requesting `bypass`. Supply each revision as a complete document with the same columns, models and control keys. Keep lane controls, scene assignments, latches, Looper X and external routes out of a tone test. The ordinary approval and isolation rules above apply to execution. A dirty start is never allowed for this mode.

For a capture or IR tone, add `--library private/files.json` to both preview and execution. The approval pins the library and device. Execution repeats both directory reads before inserting anything. Each requested capture selects a key and name together. Each IR key also makes the QC fill its channel's display name. Rigzen checks the exact result across eight scenes and all unrelated bytes. Revisions may swap files. A repeat skips unchanged selectors. Numeric controls return to their insertion values, then blank selection removes the temporary blocks and file references together. The result reports selector writes separately. This tests working state only. It does not establish audio output, preset persistence or general live editing support.

Rigzen maps the columns to disconnected row 3 and inserts the chain once. It checks the defaults of every requested setting before editing. After each definition, it checks that there are zero remaining changes. The second identical revision should need zero parameter writes. It restores the original insertion values and returns to the starting blank. This tests placement, combination and iteration on one QC buffer. Listening and saving are separate.

Some models load different values from their declared defaults. For example, the 412 CA Stand OS S V30 90s (M) insertion differed at both microphone positions and distances. Add `--evidence private/new-run` to the tone test preview and execution to pin observed values from a previous model trial on this unit. The plan shows `measured_start` for each such value. Before editing, a fresh insertion must match the measured bits exactly. Each edit is reversed to its actual starting value.

### Show the assistant what worked

Supply one or more private **model** trial folders. Tone tests report the results for their complete chain separately.

```sh
rigzen qc-catalog show private/catalog.json --evidence private/new-run
rigzen tone models 1041 --catalog private/catalog.json --evidence private/new-run
rigzen tone mcp --catalog private/catalog.json --evidence private/new-run
```

Repeat `--evidence` for additional trials. Rigzen checks the target archive, re-creates the plan and checks the ordered journal, insertion files, expected changes and restored grid hashes offline. Only trials followed by a confirmed blank count toward coverage. The source must be a target archive or hardware catalog with matching declarations.

- `isolated_tests` gives totals across distinct models and controls.
- `isolated_test.insertion_defaults` gives the actual normalized value for each readable numeric candidate, even if the trial tested a different control. The comparison with the declaration uses an absolute tolerance of 0.000002 in the normalized domain.
- `isolated_test.settings` on an individual model lists settings with a successful change and exact reversal. Each entry includes the tested display value, unit, normalized value and insertion value.
- `shared_bypass_verified` tracks bypass separately. Its check requires all eight unassigned flags to change together and the complete original grid to return.

These local records cannot authenticate a device, grant write access, confirm a license or establish accuracy across a control's entire range. Evidence remains separate from the catalog document and its fingerprint.

### Coverage on CorOS 4.1.0

On a full-size 4.1.0 QC, all **599 draft blocks** inserted on the disconnected row and passed a reversible change. Together the model trial journals verify **4,079 of 4,079 eligible shared numeric controls** on 592 blocks and shared bypass on the remaining seven. Each numeric control passed an adjustment and an exact reversal. Four microphone settings differed from the declared insertion defaults. The targeted trials required each fresh insertion to reproduce the previously measured value before testing the control.

All eleven Parametric-8 and Parametric-3 band gains passed both shared and scene tests. An isolated EQ block accepted six settings, then a two-gain revision, with zero edits on an identical repeat. The tests restored the original values. Opto Comp (M) passed shared block bypass and one two-mic cabinet passed both microphone switches. These results verify the working grid. They do not measure acoustic response.

A later shared bypass sweep added 542 model reversals on the disconnected row. Together with prior coverage, **560 of 599** draft blocks now qualify for shared bypass. The inventory separates 550 with dedicated shared reversal journals from ten supported through the existing registry. Each completed trial checked the full bypass change, exact reversal and return to the clean blank. Of the 39 remaining models, 22 were observed bypassed at insertion. The other 17 require separate handling for assets, external I/O or Looper X. A fresh bypassed insertion stops the current trial before the first bypass request. An incomplete journal grants no additional capability.

Two blank selections stopped without a confirmed reply. Two independent reads each time established which position was active and confirmed the directory. One case needed a separate reviewed discard of the temporary test block. The other had already reached the clean blank. Only completed model records contributed to coverage. The two incomplete models passed separate trials from a verified clean start. No selection was automatically retried.

| Group | Models | Verified on the working grid |
| --- | ---: | --- |
| Default batch | 579 | 575 with numeric changes and four with bypass. Includes 176 with plugin dependencies. |
| Capture loaders | 2 | Both generations, ten numeric controls and selection of installed captures. |
| IR loaders | 8 | 78 numeric controls. Single and dual selections on mono, stereo and Lite variants. |
| Sends, returns and FX loops | 9 | Mix on six blocks and bypass on three sends. External connections and signal flow remain untested. |
| Looper X | 1 | Playback level, overdub level, threshold and [eight configuration menus](qc-coupled.md#configure-looper-x-without-starting-it). Bypass produced no observed change and is excluded from new plans. No transport commands were sent. |

The amp, cab and plate chain accepted three single-setting revisions. In a second chain with a capture and dual IR, changing gain, replacing just the second IR and replacing the capture each required one update. Repeating the last definition in each trial required zero edits. The clean grid and directory matched the starting records. There were no preset saves or listening checks. These measurements do not establish license status, support for every setting or general working-grid editing permissions.

The completed [extended trials](#test-switches-and-dependent-controls) verified **1,041 additional shared controls across 404 models**. Of those, 162 required a particular mode. The tests switched modes 86 times to reach the settings and restored the original values afterward. Two Multivoicer selectors require separate group evidence. Only completed trials count. With two separately verified microphone switches and eight Looper X menus, the offline regression exercised 1,051 extended controls, 599 individual model plans and 75 mixed grids. The microphone switches appear in `extended_candidates` after the completed trial. Looper menus count separately.

Separate [microphone trials](#verify-a-cabinet-menu) covered cabinets 12079 and 12081. Each channel accepted ten alternatives to its insertion choice. All 40 changes and 40 reversals passed full-grid readback. Both trials finished on the original clean blank with the directory unchanged.

Successful insertion of a plugin-dependent model does not prove activation or audible processing.

### Connected coverage on CorOS 4.1.0

On a full-size QC running 4.1.0, the Windows catalog editor placed and adjusted all **599 grid models** on the serial path from Input 1 to Multi Out. The 221 temporary tones used one to three blocks each. Each trial began on a clean vacant position, selected a second vacant position and checked each placement and adjustment against the working grid.

- 592 models took one numeric adjustment each. Seven took a bypass change. The ten loaders also accepted named files from the installed library.
- Reapplying each final definition sent zero writes. Every trial returned to the original blank with all 256 directory entries unchanged.
- Two final USB reads failed after all individual writes had been verified. A fresh read through [`tone confirm`](#complete-a-missing-final-read) matched the full recorded grid in each case. Neither trial repeated a write.

A separate trial combined a capture, dual IR and plate reverb. Changes to gain, the second IR, the capture, treble and plate mix each required one setting request and no preset switch. An identical repeat required zero writes. After a separate save review, Rigzen created the preset once in the verified vacant slot, switched to the original blank and returned. The directory had the requested name immediately. The working title refreshed on recall. The final title, settings and named file selections matched the private YAML. All 255 unrelated records stayed unchanged. An offline replay of the complete journal verified the sequence again.

Monitoring was isolated. The trials did not measure audio, external signal flow, plugin activation or DSP capacity for arbitrary combinations. The connected Looper X trial changed only its threshold. The separate menu trials used a disconnected row. Scene changes, recording and playback were outside these Looper X tests. Recall verified the working grid after the switch. Independent extraction of the saved file remains open.

Another connected trial started with drive and bypass settings in scenes A and B. A revision changed distortion on B and returned to A. Copying B to H with a new name required two visits and two settings. Adding a delay to an empty cell took one insertion and two settings, preserving the drive and scene edits. The next subdivision change took one write. An identical repeat sent zero requests. A separate single creation and recall verified the final name and settings against the accepted definition, with all 255 unrelated directory records preserved. The title refreshed on recall. This was a device readback test without audio.

One unsaved session combined eight named scenes, different amp gain values, per-scene switches and a synced delay. The delay changed to 330 ms and back to a dotted eighth. Moving a drive, adjusting it, replacing it and then removing it preserved the other blocks. Cabinet 12025 accepted both microphone distances and positions, then separate changes to the second position and polarity. After removing that cabinet, inserting another scene-assigned block preserved the original scenes.

In the same session, cabinet 12079 accepted a named first microphone and a position. Changing the second microphone and restoring just the first choice each took one request. After 15 revisions, reapplying the final tone sent zero requests and the attached assistant also proposed zero. Discard returned to the original blank and preserved all 256 directory records. This test verified working settings only.

### Offline checks on earlier grid snapshots

Across 108 distinct private grid snapshots, the resolved parameter counts matched all observations for 121 of 122 models. MX Vibe has an unresolved layout. Rigzen projected and reversed 5,630 changes on copies, covering 735 distinct model and control pairs across 113 models. Of these models, 95 were outside the reviewed registry. These checks did not write to the QC.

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

On the same observation, the draft planner accepted **599 grid blocks**. These comprised 25 reviewed blocks, 560 automatically editable blocks, ten editable loaders requiring named assets and four placement-only blocks. The remaining entries were three lanes, two routing helpers, 26 hidden or internal entries, one unrecognized looper layout and two unresolved layouts. Of the grid blocks, 176 declared a direct or inherited plugin dependency. The offline check exercised 4,967 generated control keys, including [coupled and mode-dependent settings](qc-coupled.md). Across 38 simulated grids, each block took a revision, then the complete definitions reapplied without changes and round-tripped through YAML. Recompute the counts with `qc-catalog show` under `coverage.offline_authoring`.

Use Neural DSP's [device list](https://neuraldsp.com/device-list) for public model names, release introductions and plugin requirements. [Plugin activation](https://neuraldsp.com/getting-started/activating-plugins-on-quad-cortex) is a separate device and account check. Installed IRs, user captures, ownership, current settings and DSP availability need separate evidence. The repository [QC catalog skill](https://github.com/zendril/rigzen/blob/main/.agents/skills/qc-catalog/SKILL.md) covers follow-up investigation.
