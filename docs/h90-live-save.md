# Keep an accepted H90 working edit

Use `h90-live-save` after [refining a recalled program](h90-native.md#refine-a-recalled-sound). It creates one new program at an inactive INIT position. It leaves the original save and the marked working edit in place. Recalling the new program and returning to the starting selection each need a separate review.

Keep the definition, library and journals private. Use the same pedal, library, verified outward selection and ordered live history throughout. Replace `N` with an independently confirmed free position from 1 through 99 and choose a new, unused name. An INIT title alone cannot establish availability. Check reservations and external MIDI dependencies before approving any position.

## Check which adjustments can be kept

Run `rigzen h90-live pair.yaml --library LIBRARY --selection SELECT` or call `h90_controls` before editing. Include any existing `--history` folders in order. Each editable row includes a `save_probe` for the listed probe value on that particular recalled example.

| Result | Interpretation |
| --- | --- |
| `native_roundtrip` | The library writer encoded this probe and reversing the change reproduced the original saved program in full. |
| `no_native_field` | The working knob lacks an independently writable saved field on this example. |
| `native_check_failed` | The writer could not reproduce this exact proposal and its reversal. |
| `no_probe` | There was no eligible test value. |

Use the live control name in requests even when the corresponding `draft_control` label differs. The `save_coverage` totals distinguish effect knobs from gain and bypass settings. They describe independent probes against the starting program. A passing probe establishes one value, without testing the pedal or confirming other values.

The controls report includes `save_projection.status` for the current sound. Preview adjustments with `--changes`, `--revision`, `--audition` or `h90_preview` to see the same check for the complete set of edits that would remain afterward, including earlier changes.

| Status | Next step |
| --- | --- |
| `native_roundtrip` | The combined draft passed the offline checks. Audition and verify it before saving. |
| `working_only` | Restore the listed `blocked_changes` or revise the combination if `combination_only` is true. |
| `manual_change` | Restore the protected controls by hand and refresh. |
| `restoration_required` | Review a separate restoration. Tone export is suspended until it succeeds. |
| `unchanged` | There are no net edits to keep. |

### Prepare a repeatable save trial

Immediately after recall, `save_coverage.test_revision` can supply a combined trial for eligible knobs. Check `save_coverage.test_sides` for each effect's contribution. A side without a qualifying knob may receive a small input gain reduction. With `no_automatic_change`, that side is absent from the trial. Review its editable controls individually. Automatic proposals never change bypass. A null proposal means no combined trial was prepared. Inspect every suggested change and isolate monitoring before any physical test.

Preview the proposal with `rigzen h90-live pair.yaml --library LIBRARY --selection SELECT --save-trial` or call `h90_preview` with `{"save_trial":true}`. To test a subset instead, provide its changes directly. Use [the ordinary edit review](h90-native.md#refine-a-recalled-sound) to audition the trial. After independent verification, keep the accepted definition as below or review a [full restoration](h90-native.md#exercise-and-restore-controls). Repeat with a separate selection for each program. The proposal grants no edit, save or recall permission.

## Check the accepted sound offline

Store the `tone.yaml` field from `h90-live` or `h90_controls` in your private definition. Use one `--history` per revision or refresh in order. For an attached MCP session these are the numbered revision folders. The examples use one revision named `EDIT`.

```sh
rigzen h90-live sound.yaml --library LIBRARY --selection SELECT --history EDIT --audition
rigzen h90-live-save sound.yaml --library LIBRARY --selection SELECT --history EDIT --name "Evening" --slot N --simulate
```

The audition must show zero edits. Simulation checks the exact live definition against the last verified working observation. It compiles a pinned library draft, checks the changed values at their saved addresses and reverses those fields and the new name on a private copy. The original file must then match in full. The simulated import uses a separate in-memory playlist and sends nothing.

In a live MCP session, call `h90_save_preview` with `tone_yaml`, `name` and `slot` for the same rehearsal. This cancels any pending edit approval. MCP cannot stage, save or select a program.

A save requires a completed revision, at least one net change and the expected marker. Each changed control must be supported by both the working editor and the pinned library writer. A working adjustment can be unavailable for saving. Restore or revise unsupported changes and review the new definition. Return protected manual controls to their exact approved values by hand and refresh before saving. An unresolved exercise first requires its own reviewed restoration.

## Review one persistent save

Create a new private review folder. Check `working_slot`, `slot`, `name`, `aliases_before`, `live.changes` and `saved_tone`. Keep this folder unchanged. The approval covers a single import to that position.

```sh
rigzen h90-live-save sound.yaml --library LIBRARY --selection SELECT --history EDIT --name "Evening" --slot N --stage REVIEW
```

Only `--execute` opens the H90 on Windows. Close other clients, isolate monitoring and keep the pedal idle. Confirm the exact inactive INIT and use this review's `save_id`.

```sh
rigzen h90-live-save sound.yaml --library LIBRARY --selection SELECT --history EDIT --name "Evening" --slot N --stage REVIEW --execute --approve SAVE_ID --muted --confirm-init --out SAVE
rigzen h90-live-save sound.yaml --library LIBRARY --selection SELECT --history EDIT --name "Evening" --slot N --stage REVIEW --verify SAVE
```

Rigzen checks the working edit and all 99 programs twice before sending, with a durable attempt record between the reads. It verifies the slot notification and a separate full read, including the newly saved file, the 98 other programs and the original marked working bytes. The save receipt has `recall_verified: false`.

## Recall the verified save

First review the selection offline. Confirm that only the isolated H90 receives channel 1 and that PC 0 selects position 1 with a linear map. Leaving the marked working program replaces that working state. Use `--leave-saved-edit` only after checking the save and confirming no other edits are pending. The new `selection_id` covers one Program Change.

```sh
rigzen h90-live-save sound.yaml --library LIBRARY --selection SELECT --history EDIT --name "Evening" --slot N --stage REVIEW --recall SAVE
rigzen h90-live-save sound.yaml --library LIBRARY --selection SELECT --history EDIT --name "Evening" --slot N --stage REVIEW --recall SAVE --execute --approve SELECTION_ID --muted --leave-saved-edit --confirm-pc-map --out RECALLED
rigzen h90-live-save sound.yaml --library LIBRARY --selection SELECT --history EDIT --name "Evening" --slot N --stage REVIEW --recall SAVE --verify RECALLED
```

The recall review requires the original import journal and the exact post-save state. Rigzen checks both notifications, a separate clean read of the new identity, the name, effect labels, routing, assignments, control values, positions and displays against the audition, and preservation of all 99 saved programs. The changed controls must also agree with their new saved fields. Look for `recall_verified: true` and `auditioned_controls_match: true`. Listening remains a separate check.

## Return to the original selection

After successful recall, review the return to the position that was selected **before** `SELECT`. Keep that position distinct from the edited source and the new save. Check the returned slot and use the new `selection_id`.

```sh
rigzen h90-live-save sound.yaml --library LIBRARY --selection SELECT --history EDIT --name "Evening" --slot N --stage REVIEW --recall SAVE --return-from RECALLED
rigzen h90-live-save sound.yaml --library LIBRARY --selection SELECT --history EDIT --name "Evening" --slot N --stage REVIEW --recall SAVE --return-from RECALLED --execute --approve RETURN_ID --muted --confirm-clean --confirm-pc-map --out HOME
rigzen h90-live-save sound.yaml --library LIBRARY --selection SELECT --history EDIT --name "Evening" --slot N --stage REVIEW --recall SAVE --return-from RECALLED --verify HOME
```

After the reviews, keep `saved_tone.yaml` from the save result as the library definition for the new program. This is a pinned draft with the new title and accepted settings. Use it with [ordinary library recall](h90-native.md#recall-and-return) from a compatible clean starting position. Keep the original inputs and evidence private for journal replay.

## Windows verification

On H90 firmware 1.13.3.91, a recalled Hall and Thru program accepted changes to the input gain and Hall Mod Level. Four further trials changed knobs on both effects.

| Effects | Routing | Adjustments |
| --- | --- | ---: |
| Wormhole and SP2016 Reverb | Series | 4 |
| Quadravox+ and Aggravate | Parallel | 4 |
| PolySynth and Undulator | Parallel | 4 |
| Sticky Tape and MicroPitch | Series | 12 |

For each of the five programs, auditioning the accepted YAML again required zero edits. A single save to a distinct inactive INIT slot preserved the working edits, the source program and all 97 other slots. A separate recall verified the adjustments, the new saved identity, working controls and controller records. A final selection restored the original working data. Only the new saved file changed. These trials establish the tested combinations only. They did not assess the sound.

### Broader live-save trials

Including the four two-effect programs above, 38 additional saves covered the other 74 algorithms. Each of the 37 remaining pairs used at least one change on each side. One pair had a second trial with a different definition. The tests changed 137 effect-specific knobs and 27 gain or bypass settings across those saves. An assigned control stayed protected even when that left only a gain reduction or bypass available for one effect.

The accepted YAML for each of the 38 saves requested zero further edits. Every new program occupied a separate verified INIT position. Save readback preserved each source and all 97 other positions. All 38 returns matched the original working program. The tests used no Looper transport actions.

- **36 of 38** matched the complete audition on the first recall. The other two passed the separate selection, identity and playlist checks. The strict comparison reported the following differences.
- **VocalShift and Bouquet Delay** matched all four requested changes. An unrelated Delay C subdivision differed with sync off. An independent selection from the saved YAML after a clean return matched all auditioned controls, including that subdivision.
- **Prism Shift and Flanger** recalled a Speed Mod value one single-precision step above the requested 55. The display and position matched. The difference persisted on an independent selection. A different trial changing Arp Order and Depth Mod while leaving Speed Mod alone passed exact recall.

These checks compare the accepted working controls with the returned program. The separate saved-knob report can still show inherited discrepancies on controls that were never edited. A later match does not replace a failed comparison. See [how to inspect a difference](#inspect-differences-after-a-recall).

## If an operation stops

Keep all folders and adjacent attempt records together. Do not retry an uncertain operation, change programs or discard a marker. Inspect the pedal before taking any further action. Use the matching offline `--verify` command. A missing final receipt can be recomputed from the complete original intent, notifications and independent archives. A contradictory receipt or missing notification blocks verification. A snapshot alone cannot verify a save. Offline replay establishes agreement of the recorded observations only.

### Inspect differences after a recall

If the new program was selected but its settings differed from the audition, keep the original journals. Do not repeat the save or recall. Inspect the failed comparison offline.

```sh
rigzen h90-live-save sound.yaml --library LIBRARY --selection SELECT --history EDIT --name "Evening" --slot N --stage REVIEW --recall SAVE --verify RECALLED --inspect-differences
```

Inspection still requires the verified save, matching notifications, a clean independent read of the selected program and all 99 saved files unchanged during recall. Review every entry in `recall_differences`. Even when `edited_targets_match` is true, a difference elsewhere leaves both `recall_verified` and `auditioned_controls_match` false. Keep this result separate from a successful tone recall.

If the pedal remains on that exact clean selection and the differences are understood, review the return to the starting position. Check the destination and `library_save.recall_differences` in the preview. Use its new `selection_id` only for this return, with monitoring and MIDI still isolated.

```sh
rigzen h90-live-save sound.yaml --library LIBRARY --selection SELECT --history EDIT --name "Evening" --slot N --stage REVIEW --recall SAVE --return-from RECALLED --inspect-differences
rigzen h90-live-save sound.yaml --library LIBRARY --selection SELECT --history EDIT --name "Evening" --slot N --stage REVIEW --recall SAVE --return-from RECALLED --inspect-differences --execute --approve RETURN_ID --muted --confirm-clean --confirm-pc-map --out HOME
rigzen h90-live-save sound.yaml --library LIBRARY --selection SELECT --history EDIT --name "Evening" --slot N --stage REVIEW --recall SAVE --return-from RECALLED --inspect-differences --verify HOME
```

A verified return reports `returned_home: true` and `returned_after_differences: true`. The recall comparison remains failed. The inspection flag cannot authorize a save or an outward recall.

In a Windows trial with VocalShift and Bouquet Delay, four edited controls agreed with the recalled program. An untouched Delay C had a different inactive subdivision. Both saved files held the same 28 ms value and neither stored a subdivision for this knob. The active value, control position and display matched. The inspection reported the difference, and a separately approved return restored the original working program. Only the new program changed on disk. The exact recall remained unverified.

### Restore an interrupted first edit

For a first ordinary change after recall with no final receipt, preserve the original review, delivery marker and every notification and observation. Only if the same pedal and selection remain isolated and untouched, collect a missing full `EDIT/after` read as described in [exercise and restore controls](h90-native.md#exercise-and-restore-controls). Collect one further independent read in a new folder with `rigzen read h90 --playlist --target --out EDIT/recheck`. Never replace existing evidence.

Run `rigzen h90-live pair.yaml --library LIBRARY --selection SELECT --verify EDIT` offline. The contiguous confirmed steps, both full reads, edit marker and all 99 saved entries must agree. The first full read can fill a missing final step snapshot only when that step's notification survived. Missing or conflicting evidence blocks recovery. Look for `rechecked_change`, `interrupted_after` and `restoration_required`. Use `--history EDIT --restore` to preview a separate return to the original working state. An interrupted batch cannot be resumed or saved, even if the confirmed steps covered the entire request.
