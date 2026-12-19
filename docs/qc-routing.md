# Parallel QC tones in a catalog session

Use the same `rigzen.tone` file to start with one amp, add a second amp and adjust their balance. The full-size CorOS 4.1.0 profile supports three signal paths.

| Path | Signal flow |
| --- | --- |
| `single_row` | Input 1 through row 1 to Multi Out |
| `linked_serial` | Row 1 feeds row 3, which feeds Multi Out |
| `linked_parallel` | The same link with a centered split on row 3, a second branch on row 4 and a mixer returning both branches to row 3 |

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

Columns are one-based and inclusive. Choose `2 <= split < merge <= 8`. Row 3 inside this span is branch A. Row 4 can hold blocks only inside the same span and forms branch B. Each branch needs an active block in every scene. Row 1 and any earlier row 3 cells feed both branches. Later row 3 cells process the combined sound. Leave row 2 empty.

```sh
rigzen tone models 11000 --catalog private/catalog.json --evidence private/trials
rigzen tone check private/tone.yaml --catalog private/catalog.json --evidence private/trials
rigzen tone adjust private/tone.yaml --catalog private/catalog.json --evidence private/trials --at R3.mixer --control "LEVEL B (dB)" --value=-7 --yaml
```

Check `routing` in the model report for matching route declarations. Inspect each model's `catalog_session` for working controls. The check lists `common_input`, `branch_a`, `branch_b` and `common_output`. The adjustment prints a revised definition and leaves the original file untouched.

The connected mixer supports shared `LEVEL A (dB)`, `LEVEL B (dB)` and `MIXER LEVEL (dB)` from -40 to +12 dB. Shared `PAN A` and `PAN B` use a 0–10 knob scale. Only the two branch levels support scene assignments, such as `"LEVEL B (dB)": {A: -8, B: -5}`. Keep assigned controls in scene scope. Omitted settings inherit the verified defaults observed at insertion or when adding the split.

## Audition and revise

A connected CorOS 4.1.0 test started with a drive, linked the first amp, cabinet and effect, then added a second amp and cabinet in parallel. Changing gain on branch B, its level and its pan each took one request. Assigning the level of branch A across scenes returned to A. Repeating both the pan and the scene revision sent zero requests. Discarding this unsaved tone and returning to the original preset restored the initial grid and setlist byte for byte.

Follow the [connected catalog workflow](qc-catalog.md#edit-a-connected-catalog-tone) for preflight, isolated monitoring, the two vacant positions and the exact start approval. A first definition may use any of the three paths. Later revisions use the same title, position and session. Keep all existing blocks in place.

- Add a row 3 block to a single row to extend it in series.
- Add `parallel` and blocks for both branches to a single row, or add the lower branch alongside existing row 3 blocks. Use a complete revised definition so both paths are valid together.
- Once split, keep the same split and merge. Add blocks in empty cells, adjust a single branch or change the mix.

Preview each revision with `tone preview` and the same `--device --session` options, omitting `--position`. Check the route changes, placements and request bounds. Approve the exact preview with `tone apply`. Rigzen checks the new route and placements individually before calculating the remaining settings from readback. A matching definition sends zero writes. A stale approval, changed topology or overlapping manual edit stops the update. Unrelated supported manual edits survive. Reconcile them before the separate save review.

An attached assistant needs both `--allow-inserts` and `--allow-routing` at launch to add a link or split with `tone_preview` and `tone_apply`. Adding blocks on an existing path requires only the insertion grant. Adjusting the current balance requires neither grant. For example, ask `tone_adjust` for `{"at":"R3.mixer","control":"LEVEL B (dB)","value":-7}`. Review it before applying.

Moving, replacing or removing blocks remains limited to [single-row sessions](qc-chain.md). Connected catalog sessions exclude other port pairs, input and output control edits, extra splits, alternate splitter modes and moving or removing a split. Offline checks cannot establish DSP headroom, audible levels or compatibility with a particular live grid.

## Save and recall the parallel tone

Use the [separate catalog save review](qc-catalog.md#edit-a-connected-catalog-tone) with the final definition. Check the destination, alternate blank and all manual edits before approving the save. After recall, `tone status` replays the private session offline. Check `persistence.persisted_across_recall`, `persistence.recalled_title_matches` and `persistence.working_settings_match` alongside the reported branches and mixer settings.

A Windows trial on a full-size QC running CorOS 4.1.0 placed a drive, two amp and cabinet pairs and a shared effect. It revised the second gain, mixer pan, branch levels and scene settings, returned to A and repeated the definition with zero writes. One creation, a switch to the original blank and a return verified the title, linked rows, split, merge and complete working settings. All 255 unrelated directory entries stayed intact. The original preset was then reselected and its working grid matched the starting bytes. Independent extraction of the stored preset file and listening tests remain open.
