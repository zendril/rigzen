# Keep an accepted H90 working edit

Use `h90-live-save` after [refining a recalled program](h90-native.md#refine-a-recalled-sound). It creates one new program at an inactive INIT position. It leaves the original save and the marked working edit in place. Recalling the new program and returning to the starting selection each need a separate review.

Keep the definition, library and journals private. Use the same pedal, library, verified outward selection and ordered live history throughout. Replace `N` with an independently confirmed free position from 1 through 99 and choose a new, unused name. An INIT title alone cannot establish availability. Check reservations and external MIDI dependencies before approving any position.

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

On H90 firmware 1.13.3.91, a recalled Hall and Thru program accepted changes to the input gain and Hall Mod Level. Auditioning the accepted YAML again required zero edits. A single save to a distinct inactive INIT slot preserved the working edits, the source program and all 97 other slots. A separate recall verified both adjustments, the new saved identity, working controls and controller records. A final selection restored the original working data. Only the new saved file changed. This trial did not assess the sound or other algorithm layouts.

## If an operation stops

Keep all folders and adjacent attempt records together. Do not retry an uncertain operation, change programs or discard a marker. Inspect the pedal before taking any further action. Use the matching offline `--verify` command. A missing final receipt can be recomputed from the complete original intent, notifications and independent archives. A contradictory receipt or missing notification blocks verification. A snapshot alone cannot verify a save. Offline replay establishes agreement of the recorded observations only.
