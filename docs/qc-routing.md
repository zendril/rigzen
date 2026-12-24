# Parallel QC tones in a catalog session

Use the same `rigzen.tone` file to start with one amp, add a second amp and adjust their balance. A full-size CorOS 4.1.0 catalog session can describe six paths. The [connected results](#audition-and-revise) below cover splits on rows 1 and 3, separately and together.

| Path | Signal flow |
| --- | --- |
| `single_row` | Input 1 through row 1 to Multi Out |
| `linked_serial` | Row 1 feeds row 3, which feeds Multi Out |
| `linked_parallel` | The same link with a centered split on row 3, a second branch on row 4 and a mixer returning both branches to row 3 |
| `parallel` | Split rows 1 and 2 with `parallel_r1`, mix on row 1 and go directly to Multi Out |
| `parallel_linked` | Mix rows 1 and 2, then process the result in series on row 3 |
| `linked_dual_parallel` | Mix rows 1 and 2, feed that result to row 3, split again and mix rows 3 and 4 |

## Draft a dual amp tone

This example puts a drive before two amp and cabinet pairs and a shared plate after the mixer. Check the models and available controls against your private catalog. Use the same trial folders and file inventory throughout the session.

```yaml
format: rigzen.tone
version: 1
name: Two Amps
parallel: {split: 3, merge: 6}
blocks:
  R1C2: {id: 10}
  R3C3: {id: 1139, controls: {GAIN: 3}}
  R3C5: {id: 12025}
  R4C3: {id: 1028, controls: {GAIN: 4}}
  R4C5: {id: 12033}
  R3C8: {id: 8012}
lanes:
  R3.mixer:
    "LEVEL A (dB)": -6
    "LEVEL B (dB)": -8
    PAN A: 4
    PAN B: 6
```

Columns are one-based and inclusive. Choose `2 <= split < merge <= 8`. Row 3 inside this span is branch A. Row 4 can hold blocks only inside the same span and forms branch B. Each branch needs an active block in every scene. Row 1 and any earlier row 3 cells feed both branches. Later row 3 cells process the combined sound. Leave row 2 empty unless you declare `parallel_r1`.

```sh
rigzen tone models 11000 --catalog private/catalog.json --evidence private/trials
rigzen tone check private/tone.yaml --catalog private/catalog.json --evidence private/trials
rigzen tone adjust private/tone.yaml --catalog private/catalog.json --evidence private/trials --at R3.mixer --control "LEVEL B (dB)" --value=-7 --yaml
```

Check `routing` in the model report for matching route declarations. Inspect each model's `catalog_session` for working controls. The check lists `common_input`, `branch_a`, `branch_b` and `common_output`. The adjustment prints a revised definition and leaves the original file untouched.

The connected mixer supports shared `LEVEL A (dB)`, `LEVEL B (dB)` and `MIXER LEVEL (dB)` from -40 to +12 dB. Shared `PAN A` and `PAN B` use a 0–10 knob scale. Only the two branch levels support scene assignments, such as `"LEVEL B (dB)": {A: -8, B: -5}`. Keep assigned controls in scene scope. Omitted settings inherit the verified defaults observed at insertion or when adding the split.

## Split before and after the row link

For two stages, declare both spans in a catalog draft. In this example the two drives feed both amps. The block at R1C6 processes both drives together. Each mixer has its own address, settings and scene assignments.

```yaml
format: rigzen.tone
version: 1
name: Two Stages
parallel_r1: {split: 2, merge: 5}
parallel: {split: 3, merge: 6}
blocks:
  R1C2: {id: 10}
  R2C3: {id: 10}
  R1C6: {id: 16005}
  R3C3: {id: 1139}
  R4C3: {id: 1028}
  R3C8: {id: 8012}
lanes:
  R1.mixer:
    "LEVEL B (dB)": -8
  R3.mixer:
    "LEVEL B (dB)": {A: -6, B: -4}
```

Inspect `stages.parallel_r1` and `stages.parallel` in the check. Each lists the common input, two branches and common output for that pair. To hear the R1C6 level block on branch A alone, extend the first merge through column 6. Keep the block and its settings in place.

```sh
rigzen tone adjust private/tone.yaml --catalog private/catalog.json --at R1.parallel --control merge --value 6 --yaml
```

For MCP, use `tone_adjust` with `{"at":"R1.parallel","control":"merge","value":6}`. Choose `R3.parallel` to revise the downstream pair. To move both endpoints together, edit the complete YAML or use two adjustments in one request. Rigzen validates the resulting spans and sends one routing request per changed pair after approval. It checks the previous and new endpoints and rejects changes to other lanes, mixer settings, cells or metadata apart from device-managed DSP layout codes. An identical revision needs no routing requests.

## Switch the row 3 stereo selector

Start the shared `STEREO` selector in a restricted, unsaved catalog session. First complete the [disconnected stereo trial](qc-structure.md#verify-a-path-change) on the same unit. Keep its entire journal. A partial readback, a different unit or a trial of another operation cannot establish eligibility.

```yaml
format: rigzen.tone
version: 1
name: Stereo Trial
parallel: {split: 2, merge: 5}
blocks:
  R3C3: {id: 10}
  R4C3: {id: 10}
lanes:
  R3.combined_splitter: {STEREO: Normal}
```

Use the exact endpoints and two active, unassigned model 10 blocks shown above on rows 3 and 4. Keep those rows otherwise empty. There can be no other split, sidechain or scene assignment on a lane control. The two blocks must remain active in every scene. Row 1 can carry ordinary supported blocks. Check any additional model evidence separately.

```sh
rigzen tone models 10004 --catalog private/catalog.json --evidence private/stereo
rigzen tone check private/tone.yaml --catalog private/catalog.json --evidence private/stereo
rigzen tone adjust private/tone.yaml --catalog private/catalog.json --evidence private/stereo --at R3.combined_splitter --control STEREO --value Split --yaml
```

The commands above run offline. Inspect `catalog_session.same_unit_trial_loaded`. The last command prints a proposal and leaves the file unchanged. For a connected trial, start with the explicit `Normal` value using the [catalog session procedure](qc-catalog.md#edit-a-connected-catalog-tone). Include the evidence on every call. Keep the existing blocks and route fixed. Change the shared value to `Split` in the same definition. Preview and approve this revision separately. An attached assistant needs `--allow-inserts --allow-routing` and may use `tone_adjust` with `{"at":"R3.combined_splitter","control":"STEREO","value":"Split"}`. In this session those flags permit the selector change while insertions and structural edits remain unavailable.

Each direction takes one selector request. The readback must match all eight values on each of the two mirrored selectors and preserve every other byte. An exact repeat sends no request. To reverse the change, preview and approve `Normal`. A matching manual change can be adopted without rewriting it. Inconsistent tables or unexpected changes stop the revision. The working approval permits no save. To keep either selector value, use the [separate save review](qc-catalog.md#save-and-verify-a-recall) and check `checked_route` for the shared value and its mirror. One CREATE in the vacant working position, departure to the original blank and recall must preserve the entire route. [Reopening](qc-reopen.md) keeps both tables fixed while supported control edits remain available. For a temporary trial use the separate discard review.

On a full-size QC running CorOS 4.1.0, the disconnected trial verified both mirrored tables. A connected session then placed both blocks, changed Normal to Split and returned to Normal. Each selector change took one grid request. All three subsequent previews requested zero changes. Discard returned to the original blank and preserved all 256 directory entries. A separate save in Normal mode verified both selectors after departure and recall. Reopening the preset and repeating the definition required zero changes. Recall in Split mode and the audio path remain unverified.

## Plan external loops and sidechains

Use `tone_models` with the private catalog to inspect a send, return or FX Loop. The `external_io` section lists the physical sends and returns on the recognized full-size models. For example, model 13008 uses both sends and both returns. A catalog block such as `R4C4: {id: 13008, controls: {"MIX (%)": 70}}` places that stereo loop on branch B if column 4 is inside the row 3 split. Only use keys supported by your evidence. Check `shared_jacks` in the draft preview for multiple blocks that reference the same jack. The editor cannot check external cables, levels, feedback, device selection or sound.

On CorOS 4.1.0 a six-block tone used FX Loop 1/2 at R4C3 on the second branch. The test used a dry A and 75% mix on B, then changed B to 65%. The same revision changed tone and two scene switches on the drive blocks. Four edits and two scene selections returned the QC to A. A matching repeat required zero requests. A separate save, departure and recall preserved the full working settings, including the loop mix and switches, and all 255 unrelated directory entries. The external audio path was untested.

For a model with `sidechain.offline_authoring`, inspect `sidechain.declared_sources` in the detailed catalog report. Set `sidechain` on the block directly, outside `controls`. For example, use `R1C3: {id: 5018, sidechain: R1C1}` after an existing R1C1 block. To change the source use `tone_adjust` with `{"at":"R1C3","control":"sidechain","value":"Follow Input"}`. A grid source must be declared by the model and feed the destination along the signal path. An empty cell, the destination itself, a later block or the opposite parallel branch fails validation.

The [connected sidechain test](qc-sidechain.md) requires exactly two blocks on row 1. After placing model 10 at R1C1 and model 5018 at R1C3, select R1C1 as the source in a separate revision. The observed 15-entry menu differs from the static catalog. Rigzen checks the source address in the live menu, all eight values and the source and sink flags. Turning the sidechain off restored the original working grid exactly. Both repeats required zero writes. All 13 declared models passed the upstream selection and reversal on a two-block layout. Four require [a separate qualification](qc-sidechain.md#qualify-a-different-selector-on-a-vacant-grid) and fixed settings. Other source types, recall of an active sidechain and the audio path remain unverified.

## Audition and revise

A connected CorOS 4.1.0 test started with a drive, linked the first amp, cabinet and effect, then added a second amp and cabinet in parallel. Changing gain on branch B, its level and its pan each took one request. Assigning the level of branch A across scenes returned to A. Repeating both the pan and the scene revision sent zero requests. Discarding this unsaved tone and returning to the original preset restored the initial grid and setlist byte for byte.

Follow the [connected catalog workflow](qc-catalog.md#edit-a-connected-catalog-tone) for preflight, isolated monitoring, the two vacant positions and the exact start approval. Check the routing declarations and all model evidence first. Later revisions use the same title, position and session. Keep all existing blocks in place.

- Add a row 3 block to a single row to extend it in series.
- Add `parallel` and blocks for both branches to a single row, or add the lower branch alongside existing row 3 blocks. Use a complete revised definition so both paths are valid together.
- Add `parallel_r1` and both branches on rows 1 and 2, with or without the downstream pair.
- Revise a split or merge while keeping every lower-row block within its span. Add blocks in empty cells, adjust a single branch or change the mix.

Preview each revision with `tone preview` and the same `--device --session` options, omitting `--position`. Check the route changes, placements and request bounds. Approve the exact preview with `tone apply`. Rigzen checks the new route and placements individually before calculating the remaining settings from readback. A matching definition sends zero writes. A stale approval, changed topology or overlapping manual edit stops the update. Unrelated supported manual edits survive. Reconcile them before the separate save review.

An attached assistant needs both `--allow-inserts` and `--allow-routing` at launch to add a link or split or change either endpoint, even with no insertions. Adding blocks on an existing path requires only the insertion grant. Adjusting the current balance requires neither grant. For example, ask `tone_adjust` for `{"at":"R3.mixer","control":"LEVEL B (dB)","value":-7}`. Review it before applying.

Moving, replacing or removing blocks requires the [matching structural trials](qc-chain.md) for that route. Connected catalog sessions exclude other port pairs, input and output control edits, more than one split per pair, splitter modes outside the [restricted stereo trial](#switch-the-row-3-stereo-selector) and unverified route changes. The standalone workflow without `--catalog` retains its original fixed row 3 split. Offline checks cannot establish DSP headroom, audible levels or compatibility with a particular live grid.

A second Windows trial started with three drive blocks across rows 1 and 2, then added another three on a linked split across rows 3 and 4. Moving both merge points one column took two requests and preserved all six blocks. Rigzen changed the first mixer on A, the second on B and one drive gain on B. Repeating the revision took zero requests. The test used an unsaved grid. Discarding that grid and selecting the original preset restored the starting grid and all 256 directory records.

## Save and recall the parallel tone

Use the [separate catalog save review](qc-catalog.md#edit-a-connected-catalog-tone) with the final definition. Check the destination, alternate blank and all manual edits before approving the save. After recall, `tone status` replays the private session offline. Check `persistence.persisted_across_recall`, `persistence.recalled_title_matches` and `persistence.working_settings_match` alongside the reported branches and mixer settings.

A Windows trial on a full-size QC running CorOS 4.1.0 placed a drive, two amp and cabinet pairs and a shared effect. It revised the second gain, mixer pan, branch levels and scene settings, returned to A and repeated the definition with zero writes. One creation, a switch to the original blank and a return verified the title, linked rows, split, merge and complete working settings. All 255 unrelated directory entries stayed intact. The original preset was then reselected and its working grid matched the starting bytes. Independent extraction of the stored preset file and listening tests remain open.

A second save test used seven blocks with separate parallel paths on rows 1 and 2 and on rows 3 and 4. Rigzen moved both merge points and changed three Scene B values, one drive gain and one level on each mixer. The QC returned to A. Repeating the definition required zero requests. One creation in a vacant position, departure and recall preserved the revised routing, title and working settings. The other 255 directory entries stayed unchanged.

To refine the saved tone, [reopen its private session](qc-reopen.md) with the accepted definition while the preset is selected on Scene A. In the connected test, changing treble, reverb decay and the second mixer's B level took five requests including two scene selections. The saved variation passed a separate recall and the original working grid matched its saved recall byte for byte.

### Reopened routing trials

Five further CorOS 4.1.0 trials on Windows each used a vacant position.
Each trial created one preset, selected the original empty grid, recalled
the preset and opened a new editing session. All 255 unrelated directory
records survived creation. All 256 records stayed unchanged during recall.

| Saved layout | What the return check covered |
| --- | --- |
| Stereo Split active | Both mirrored selectors matched in all eight scenes. |
| Transfer between branches | The block remained on the destination branch. |
| Collapsed split | The link remained with the split removed. |
| Unlinked row | The lower row remained disconnected. |
| Active sidechain | The compressor's source selector matched the upstream Gain block in all eight scenes. |

In the reopened stereo Split session, one change moved Distortion from
5 to 4. Each of the other sessions moved one Gain level to −1 dB. Both
the change and the reversal took one settings request each. Both repeat
previews requested zero writes. Every reversal restored the recalled grid
byte for byte and cleared the edit marker. These trials checked the
working settings after recall. Independent stored files, signal continuity
and listening remain separate checks.
